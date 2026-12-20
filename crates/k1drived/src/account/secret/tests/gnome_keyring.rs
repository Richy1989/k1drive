//! The store against GNOME Keyring itself, made to register every client late: run by
//! `tests/gnome-keyring/run.sh` alone, on a session bus of its own.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use zbus::fdo::DBusProxy;

use super::super::*;

/// GNOME Keyring on the session bus, its files in a directory of the test's own, where the next
/// one started finds them.
struct Keyring(Child);

impl Keyring {
    /// Starts one, unlocked, with the library `preload` loaded before its own, and waits until it
    /// owns the Secret Service's name.
    async fn start(home: &Path, preload: Option<&Path>, bus: &DBusProxy<'_>) -> Self {
        let mut command = Command::new("gnome-keyring-daemon");
        command.args(["--foreground", "--unlock", "--components=secrets"]);
        command.env("HOME", home).env("XDG_RUNTIME_DIR", home).env("XDG_DATA_HOME", home.join("data"));
        if let Some(preload) = preload {
            command.env("LD_PRELOAD", preload);
        }
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().expect("gnome-keyring-daemon");
        child.stdin.take().unwrap().write_all(b"test").unwrap();
        wait_for_owner(bus, true).await;
        Self(child)
    }

    /// Stops it, and says whether it was still running.
    async fn stop(mut self, bus: &DBusProxy<'_>) -> bool {
        let ran = self.0.try_wait().unwrap().is_none();
        let _ = self.0.kill();
        self.0.wait().unwrap();
        wait_for_owner(bus, false).await;
        ran
    }
}

/// Waits until the Secret Service's name has an owner, or has none.
async fn wait_for_owner(bus: &DBusProxy<'_>, owned: bool) {
    for _ in 0..200 {
        if bus.name_has_owner(SECRET_SERVICE.try_into().unwrap()).await.unwrap() == owned {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("in 10 s, GNOME Keyring did not {}", if owned { "come up" } else { "go" });
}

/// `docs/design/accounts.md` §9: every operation is the first thing a keyring just started hears
/// from the store, over the connection the store had to the one before, and that keyring takes
/// the first call before it makes the store its client, every time. Each operation does its work
/// all the same, and the keyring runs on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore]
async fn every_operation_passes_a_gnome_keyring_that_registers_its_clients_late() {
    let late = std::env::var_os("K1DRIVE_TEST_LATE_REGISTRATION").map(PathBuf::from).expect("tests/gnome-keyring/run.sh runs this");
    let home = tempfile::tempdir().unwrap();
    let session_bus = zbus::Connection::session().await.unwrap();
    let bus = DBusProxy::new(&session_bus).await.unwrap();
    let store = SecretServiceStore::for_tests();
    let slot = SecretId::AccountToken(AccountId::new("0123456789ab"));

    // The fault itself is there, or what follows would show nothing.
    let keyring = Keyring::start(home.path(), Some(&late), &bus).await;
    let service = oo7::dbus::api::Service::new(&session_bus).await.unwrap();
    assert!(service.read_alias("default").await.unwrap().is_none(), "the first call is taken before its sender is a client");
    assert!(service.read_alias("default").await.unwrap().is_some(), "the next one is not");
    assert!(keyring.stop(&bus).await);

    let mut wrong = Vec::new();
    for (operation, expected, token_after) in [
        ("missing", "None", Some("RT-1")),
        ("wait_for", "()", Some("RT-1")),
        ("answers", "Ok(())", Some("RT-1")),
        ("exists", "Ok(true)", Some("RT-1")),
        ("load", "Ok(Some(\"RT-1\"))", Some("RT-1")),
        ("store", "Ok(())", Some("RT-2")),
        ("delete", "Ok(())", None),
        ("delete_while_open", "Ok(())", None),
    ] {
        let keyring = Keyring::start(home.path(), None, &bus).await;
        store.store(&slot, "K1Drive test", "RT-1").await.unwrap();
        keyring.stop(&bus).await;

        let keyring = Keyring::start(home.path(), Some(&late), &bus).await;
        let said = async {
            match operation {
                "missing" => format!("{:?}", store.missing().await),
                "wait_for" => format!("{:?}", store.wait_for(Missing::DefaultCollection).await),
                "answers" => format!("{:?}", store.answers().await),
                "exists" => format!("{:?}", store.exists(&slot).await),
                "load" => format!("{:?}", store.load(&slot).await),
                "store" => format!("{:?}", store.store(&slot, "K1Drive test", "RT-2").await),
                "delete" => format!("{:?}", store.delete(&slot).await),
                _ => format!("{:?}", store.delete_while_open(&slot).await),
            }
        };
        let said = tokio::time::timeout(Duration::from_secs(10), said).await.unwrap_or_else(|_| "no answer in 10 s".to_owned());
        let ran = keyring.stop(&bus).await;

        let keyring = Keyring::start(home.path(), None, &bus).await;
        let token = store.load(&slot).await.unwrap();
        keyring.stop(&bus).await;
        if (said.as_str(), token.as_deref(), ran) != (expected, token_after, true) {
            wrong.push(format!("{operation}: {said}; the token after it: {token:?}; the keyring still running: {ran}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");

    // Once its connection is closed, the store makes another.
    let keyring = Keyring::start(home.path(), Some(&late), &bus).await;
    store.store(&slot, "K1Drive test", "RT-1").await.unwrap();
    store.session_bus().await.unwrap().close().await.unwrap();
    assert_eq!(store.load(&slot).await.unwrap().as_deref(), Some("RT-1"));
    assert!(keyring.stop(&bus).await);
}
