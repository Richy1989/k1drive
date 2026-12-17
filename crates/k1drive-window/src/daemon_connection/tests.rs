//! The connection on a private bus, against a daemon made up for the test.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use k1drive_dbus::testing::TestBus;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedObjectPath, Value};

use super::*;

const ACCOUNT: &str = "/io/github/kartas39/K1Drive/Accounts/aaaaaaaaaaaa";

/// Just enough of `io.github.kartas39.K1Drive.Accounts`: the proxies set, in the order they were set.
struct FakeAccounts {
    list: Vec<OwnedObjectPath>,
    proxies: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "io.github.kartas39.K1Drive.Accounts")]
impl FakeAccounts {
    #[zbus(property)]
    fn list(&self) -> Vec<OwnedObjectPath> {
        self.list.clone()
    }

    fn cancel_sign_in(&self, sign_in: u32) -> bool {
        sign_in == 7
    }

    /// The first one answers slowly.
    async fn set_proxy(&self, proxy: String) {
        if proxy == "system" {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        self.proxies.lock().unwrap().push(proxy);
    }
}

/// The activity log's signal.
struct FakeLog;

#[zbus::interface(name = "io.github.kartas39.K1Drive.ActivityLog")]
impl FakeLog {
    #[zbus(signal)]
    async fn added(emitter: &SignalEmitter<'_>, at: i64, kind: &str, path: &str, detail: &str) -> zbus::Result<()>;
}

/// The ends of the transfers.
struct FakeTransfers;

#[zbus::interface(name = "io.github.kartas39.K1Drive.Transfers")]
impl FakeTransfers {
    #[zbus(signal)]
    async fn download_ended(emitter: &SignalEmitter<'_>, id: u64, path: &str, outcome: &str, reason: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn upload_ended(emitter: &SignalEmitter<'_>, id: u64, path: &str, outcome: &str, reason: &str) -> zbus::Result<()>;
}

/// What was delivered.
#[derive(Clone, Default)]
struct Delivered(Arc<Mutex<Vec<Event>>>);

impl Delivered {
    fn deliver(&self) -> Arc<dyn Fn(Event) + Send + Sync> {
        let events = self.0.clone();
        Arc::new(move |event| events.lock().unwrap().push(event))
    }

    /// Waits for an event that `wanted` takes, and gives it.
    async fn wait(&self, wanted: impl Fn(&Event) -> bool) -> Event {
        for _ in 0..500 {
            if let Some(event) = self.0.lock().unwrap().iter().find(|event| wanted(event)) {
                return event.clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("not delivered; delivered: {:?}", self.0.lock().unwrap());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_daemon_is_seen_coming_and_read_and_its_signals_arrive() {
    let bus = TestBus::start();
    let delivered = Delivered::default();
    let connections = Connections::with(bus.builder(), bus.builder()).await.unwrap();
    let connection = DaemonConnection::start(connections, delivered.deliver()).await.unwrap();
    // No daemon yet: the first read fails.
    delivered.wait(|event| matches!(event, Event::Daemon(DaemonEvent::Fetched(Err(_))))).await;

    let account = OwnedObjectPath::try_from(ACCOUNT).unwrap();
    let proxies = Arc::new(Mutex::new(Vec::new()));
    let daemon = bus
        .builder()
        .serve_at(ACCOUNTS_PATH, FakeAccounts { list: vec![account.clone()], proxies: proxies.clone() })
        .unwrap()
        .serve_at(ACCOUNT, FakeLog)
        .unwrap()
        .serve_at(ACCOUNT, FakeTransfers)
        .unwrap()
        .name(SERVICE_NAME)
        .unwrap()
        .build()
        .await
        .unwrap();
    delivered.wait(|event| *event == Event::Daemon(DaemonEvent::OwnerChanged(true))).await;

    connection.call(Call::Daemon(DaemonCall::Fetch));
    let fetched = delivered.wait(|event| matches!(event, Event::Daemon(DaemonEvent::Fetched(Ok(_))))).await;
    let Event::Daemon(DaemonEvent::Fetched(Ok(properties))) = fetched else { unreachable!() };
    assert_eq!(crate::properties::get::<Vec<OwnedObjectPath>>(&properties, "List"), Some(vec![account.clone()]));

    connection.call(Call::Daemon(DaemonCall::CancelSignIn { number: 7 }));
    delivered.wait(|event| *event == Event::Daemon(DaemonEvent::SignInCancelled { number: 7, answer: Ok(true) })).await;

    // A setting changed twice is changed in that order, though the first change is slow.
    connection.call(Call::Daemon(DaemonCall::SetProxy("system".into())));
    connection.call(Call::Daemon(DaemonCall::SetProxy("none".into())));
    for _ in 0..500 {
        if proxies.lock().unwrap().len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(*proxies.lock().unwrap(), ["system", "none"]);

    // Another program's signal at the same path is not taken for the daemon's.
    let impostor = bus.connect().await;
    FakeLog::added(&SignalEmitter::new(&impostor, ACCOUNT).unwrap(), 4, "failed", "/home/u/OneDrive/forged.txt", "forged").await.unwrap();
    let emitter = SignalEmitter::new(&daemon, ACCOUNT).unwrap();
    FakeLog::added(&emitter, 5, "failed", "/home/u/OneDrive/a.txt", "gone").await.unwrap();
    let added = AccountEvent::ActivityAdded(ActivityEvent { at: 5, kind: "failed".into(), path: "/home/u/OneDrive/a.txt".into(), detail: "gone".into() });
    let first = delivered.wait(|event| matches!(event, Event::Account(_, AccountEvent::ActivityAdded(_)))).await;
    assert_eq!(first, Event::Account(account.clone(), added));

    // The ends of transfers, each with its list, its id, its outcome and its code; another
    // program's end at the same path ends nothing.
    FakeTransfers::download_ended(&SignalEmitter::new(&impostor, ACCOUNT).unwrap(), 9, "/home/u/OneDrive/forged.iso", "done", "").await.unwrap();
    FakeTransfers::download_ended(&emitter, 3, "/home/u/OneDrive/a.iso", "failed", "no-disk-space").await.unwrap();
    FakeTransfers::upload_ended(&emitter, 3, "/home/u/OneDrive/b.odt", "retry", "network").await.unwrap();
    let ended = |direction, outcome, reason: &str| Event::Account(account.clone(), AccountEvent::TransferEnded(TransferEnd { direction, id: 3, outcome, reason: reason.into() }));
    let (download, upload) = (ended(Direction::Download, TransferOutcome::Failed, "no-disk-space"), ended(Direction::Upload, TransferOutcome::Retry, "network"));
    delivered.wait(|event| *event == upload).await;
    let ends: Vec<Event> = delivered.0.lock().unwrap().iter().filter(|event| matches!(event, Event::Account(_, AccountEvent::TransferEnded(_)))).cloned().collect();
    assert_eq!(ends, [download, upload]);

    // The daemon's own property change, then its leaving.
    emitter_accounts_changed(&daemon).await;
    delivered.wait(|event| matches!(event, Event::Daemon(DaemonEvent::Changed { .. }))).await;
    daemon.release_name(SERVICE_NAME).await.unwrap();
    delivered.wait(|event| *event == Event::Daemon(DaemonEvent::OwnerChanged(false))).await;
}

/// `PropertiesChanged` of `Accounts`, as the daemon sends it.
async fn emitter_accounts_changed(daemon: &zbus::Connection) {
    let changed: std::collections::HashMap<&str, Value<'_>> = [("List", Value::from(Vec::<OwnedObjectPath>::new()))].into_iter().collect();
    let invalidated: Vec<&str> = Vec::new();
    daemon
        .emit_signal(None::<()>, ACCOUNTS_PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", &(ACCOUNTS_INTERFACE_NAME, changed, invalidated))
        .await
        .unwrap();
}
