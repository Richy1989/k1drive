//! The answer limit (`k1drivectl::ANSWER_LIMIT`): a command does not wait for ever for a
//! daemon that does not answer, and the calls the daemon answers only once the work is done
//! are waited for past the limit. The daemon is a fake that owns the daemon's name.

mod common;

use std::time::Duration;

use k1drive_dbus::testing::TestBus;
use k1drivectl::text::refusals::unanswered_text;
use k1drivectl::ANSWER_LIMIT;
use zbus::zvariant::OwnedObjectPath;

/// `io.github.kartas39.K1Drive.Accounts` of a daemon that never answers what it is asked.
struct SilentAccounts;

#[zbus::interface(name = "io.github.kartas39.K1Drive.Accounts")]
impl SilentAccounts {
    #[zbus(property)]
    async fn list(&self) -> Vec<OwnedObjectPath> {
        std::future::pending().await
    }
}

/// `io.github.kartas39.K1Drive.Accounts` of a daemon with no account.
struct NoAccounts;

#[zbus::interface(name = "io.github.kartas39.K1Drive.Accounts")]
impl NoAccounts {
    #[zbus(property)]
    async fn list(&self) -> Vec<OwnedObjectPath> {
        Vec::new()
    }
}

/// `io.github.kartas39.K1Drive.Files` whose download takes longer than the answer limit.
struct SlowFiles;

#[zbus::interface(name = "io.github.kartas39.K1Drive.Files")]
impl SlowFiles {
    async fn hydrate(&self, _path: &str) {
        tokio::time::sleep(ANSWER_LIMIT + Duration::from_secs(2)).await;
    }
}

/// `io.github.kartas39.K1Drive.Accounts` of a daemon with no account whose switch of the secret store takes
/// longer than the answer limit: one waits for every account's refresh under way.
struct SlowSecretStore;

#[zbus::interface(name = "io.github.kartas39.K1Drive.Accounts")]
impl SlowSecretStore {
    #[zbus(property)]
    async fn list(&self) -> Vec<OwnedObjectPath> {
        Vec::new()
    }

    async fn set_secret_store(&self, _store: &str) -> String {
        tokio::time::sleep(ANSWER_LIMIT + Duration::from_secs(2)).await;
        "Switched.".to_owned()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_daemon_that_does_not_answer_fails_the_command_after_the_limit() {
    let bus = TestBus::start();
    let _fake = bus
        .builder()
        .serve_at(k1drive_dbus::ACCOUNTS_PATH, SilentAccounts)
        .unwrap()
        .name(k1drive_dbus::SERVICE_NAME)
        .unwrap()
        .build()
        .await
        .unwrap();

    let address = bus.address().to_owned();
    let out = tokio::task::spawn_blocking(move || common::run(&address, &["account", "list"])).await.unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(common::err_text(&out), format!("Error: {}\n", unanswered_text()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_download_is_waited_for_past_the_limit() {
    let bus = TestBus::start();
    let _fake = bus
        .builder()
        .serve_at(k1drive_dbus::ACCOUNTS_PATH, NoAccounts)
        .unwrap()
        .serve_at(k1drive_dbus::ACCOUNTS_PATH, SlowFiles)
        .unwrap()
        .name(k1drive_dbus::SERVICE_NAME)
        .unwrap()
        .build()
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("report.txt");
    std::fs::write(&file, b"").unwrap();

    let (address, path) = (bus.address().to_owned(), file.to_str().unwrap().to_owned());
    let out = tokio::task::spawn_blocking(move || common::run(&address, &["sync", "hydrate", &path])).await.unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(common::out_text(&out), format!("{}\n", k1drivectl::text::files::DOWNLOADED));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_of_the_secret_store_is_waited_for_past_the_limit() {
    let bus = TestBus::start();
    let _fake = bus
        .builder()
        .serve_at(k1drive_dbus::ACCOUNTS_PATH, SlowSecretStore)
        .unwrap()
        .name(k1drive_dbus::SERVICE_NAME)
        .unwrap()
        .build()
        .await
        .unwrap();

    let address = bus.address().to_owned();
    let out = tokio::task::spawn_blocking(move || common::run(&address, &["settings", "secret-store", "files"])).await.unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(common::out_text(&out), "Switched.\n");
}
