//! An account's calls on a private bus, against an account made up for the test: the answer,
//! the refusal by its name, and the change the account then tells.

use std::time::Duration;

use k1drive_dbus::testing::TestBus;
use zbus::object_server::SignalEmitter;

use super::*;
use crate::daemon_connection::{Connections, DaemonConnection, Event};

const ACCOUNT: &str = "/io/github/kartas39/K1Drive/Accounts/aaaaaaaaaaaa";

/// The daemon's refusal of a mode switch that would leave changes unsent.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "io.github.kartas39.K1Drive.Error")]
enum Refused {
    #[zbus(error)]
    ZBus(zbus::Error),
    NotUploaded(String),
}

/// Just enough of `io.github.kartas39.K1Drive.Account`.
struct FakeAccount {
    label: String,
}

#[zbus::interface(name = "io.github.kartas39.K1Drive.Account")]
impl FakeAccount {
    #[zbus(property)]
    fn label(&self) -> String {
        self.label.clone()
    }

    async fn set_label(&mut self, label: String, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> zbus::fdo::Result<()> {
        if label.is_empty() {
            return Err(zbus::fdo::Error::InvalidArgs("A name is needed.".into()));
        }
        self.label = label;
        self.label_changed(&emitter).await?;
        Ok(())
    }

    fn set_mode(&self, mode: String, force: bool) -> Result<String, Refused> {
        if force {
            Ok(format!("https://login.example/{mode}"))
        } else {
            Err(Refused::NotUploaded("3 changes are not uploaded yet.".into()))
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_is_answered_or_refused_and_the_change_comes_after() {
    let bus = TestBus::start();
    let _daemon = bus
        .builder()
        .serve_at(ACCOUNT, FakeAccount { label: "Personal".into() })
        .unwrap()
        .name(k1drive_dbus::SERVICE_NAME)
        .unwrap()
        .build()
        .await
        .unwrap();
    let connections = Connections::with(bus.builder(), bus.builder()).await.unwrap();
    let path = OwnedObjectPath::try_from(ACCOUNT).unwrap();
    let changes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let deliver = {
        let changes = changes.clone();
        std::sync::Arc::new(move |event: Event| changes.lock().unwrap().push(event))
    };
    let _listening = DaemonConnection::start(connections.clone(), deliver).await.unwrap();

    let fetched = AccountCall::FetchAccount { then_mode_call: None }.run(&connections, &path).await;
    let AccountEvent::AccountFetched { properties: Ok(properties), .. } = fetched else { panic!("{fetched:?}") };
    assert_eq!(crate::properties::get::<String>(&properties, "Label").as_deref(), Some("Personal"));

    assert_eq!(AccountCall::SetLabel(String::new()).run(&connections, &path).await, AccountEvent::AccountCallDone(Err("A name is needed.".into())));
    assert_eq!(AccountCall::SetLabel("Home".into()).run(&connections, &path).await, AccountEvent::AccountCallDone(Ok(())));
    let mut changed = false;
    for _ in 0..500 {
        changed = changes.lock().unwrap().iter().any(|event| {
            matches!(event, Event::Account(at, AccountEvent::Changed { interface, properties, .. })
                if *at == path && interface == k1drive_dbus::ACCOUNT_INTERFACE_NAME
                    && crate::properties::get::<String>(properties, "Label").as_deref() == Some("Home"))
        });
        if changed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(changed, "the new label was not told");

    let refused = AccountCall::SetMode { mode: "read-write".into(), force: false, call: 4 }.run(&connections, &path).await;
    assert_eq!(
        refused,
        AccountEvent::ModeSet {
            call: 4,
            mode: "read-write".into(),
            answer: Err(CallError { name: "io.github.kartas39.K1Drive.Error.NotUploaded".into(), message: "3 changes are not uploaded yet.".into(), values: Default::default() })
        }
    );
    let forced = AccountCall::SetMode { mode: "read-write".into(), force: true, call: 5 }.run(&connections, &path).await;
    assert_eq!(forced, AccountEvent::ModeSet { call: 5, mode: "read-write".into(), answer: Ok("https://login.example/read-write".into()) });

    // An object the daemon does not have: the call fails, it does not wait.
    let other = OwnedObjectPath::try_from("/io/github/kartas39/K1Drive/Accounts/bbbbbbbbbbbb").unwrap();
    assert!(matches!(AccountCall::SignOut.run(&connections, &other).await, AccountEvent::AccountCallDone(Err(_))));
}
