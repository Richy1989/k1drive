//! The refresh tokens no account owns any more, deleted from the wallet at the daemon's start,
//! then their accounts' folders given back and their directories removed
//! (`docs/design/accounts.md` §4.4): only those this configuration records having made, and
//! only while the wallet is open. The wallet is in memory; Microsoft is wiremock.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::*;
use futures_util::StreamExt;
use konedrive_dbus::accounts::AccountsProxy;
use konedrive_dbus::sign_in::FAILED;
use konedrive_dbus::testing::TestBus;
use konedrived::account::secret::{Slot, Wallet};
use konedrived::account::testing::MemoryWallet;
use konedrived::config::{AccountId, Paths};
use wiremock::MockServer;

const KEPT: &str = "0123456789ab";
const GONE: &str = "ba9876543210";
/// An account gone from `config.toml` whose token is gone already.
const EMPTIED: &str = "aaaaaaaaaaaa";
/// An account of another configuration's, which keeps its token in the same wallet.
const ELSEWHERE: &str = "c0ffee000000";

fn slot(id: &str) -> Slot {
    Slot::Account(AccountId::new(id))
}

/// `config.toml` in `dir` with the accounts `accounts`, as `(id, extra line)`.
fn write_config(dir: &Path, accounts: &[(&str, &str)]) {
    let mut text = String::from("config_version = 2\n");
    for (index, (id, extra)) in accounts.iter().enumerate() {
        text.push_str(&format!("\n[[accounts]]\nid = \"{id}\"\nlabel = \"Account {index}\"\n{extra}\n"));
    }
    std::fs::write(Paths::in_dir(dir).config_file, text).unwrap();
}

/// `accounts/<id>/` in `dir`.
fn account_dir(dir: &Path, id: &str) -> std::path::PathBuf {
    Paths::in_dir(dir).state_dir.join("accounts").join(id)
}

/// The root id the folders of these tests carry.
const ROOT_ID: &str = "0b6a1c9e-3f2d-4a8b-9c7e-5d4f3a2b1c0e";

/// A folder as the tidy step leaves it at `path`, carrying [`ROOT_ID`], a file in it: a plain
/// directory without its write bits.
fn tidied_folder(path: &Path) {
    std::fs::create_dir_all(path).unwrap();
    std::fs::write(path.join("a.txt"), "a").unwrap();
    xattr::set(path, "user.konedrive.root", ROOT_ID.as_bytes()).unwrap();
    std::fs::set_permissions(path.join("a.txt"), std::fs::Permissions::from_mode(0o444)).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o555)).unwrap();
}

/// The modes of the folder at `path` and of its file.
fn modes(path: &Path) -> (u32, u32) {
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    (mode(path), mode(&path.join("a.txt")))
}

/// Account `id`'s own record of its folder, at `folder` with [`ROOT_ID`].
fn record_folder(dir: &Path, id: &str, folder: &Path) {
    std::fs::create_dir_all(account_dir(dir, id)).unwrap();
    let record = format!("path = {:?}\nid = \"{ROOT_ID}\"\nsource = \"onedrive\"\n", folder.display().to_string());
    std::fs::write(account_dir(dir, id).join("folder.toml"), record).unwrap();
}

/// The daemon on the files a test prepared in `dir`, with `wallet`, and Microsoft as
/// wiremock: a signed-in account's first refresh rotates its token to `RT1`.
struct Started {
    daemon: konedrived::daemon::startup::Daemon,
    _server: MockServer,
    _bus: TestBus,
}

async fn start(dir: &Path, wallet: &Arc<MemoryWallet>) -> Started {
    let bus = TestBus::start();
    let server = MockServer::start().await;
    mock_microsoft(&server).await;
    let daemon = start_daemon(&bus, dir, endpoints(&server), Arc::clone(wallet), Duration::from_secs(5)).await;
    Started { daemon, _server: server, _bus: bus }
}

/// The start deletes the token of an account whose directory is here and which `config.toml`
/// no longer has, then the directory, and the directory of one whose token is gone already.
/// The token of an account `config.toml` has, and one this configuration has no record of,
/// are not touched.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_start_deletes_the_token_of_an_account_gone_from_config() {
    let dir = tempfile::tempdir().unwrap();
    write_config(dir.path(), &[(KEPT, "")]);
    for id in [KEPT, GONE, EMPTIED] {
        std::fs::create_dir_all(account_dir(dir.path(), id)).unwrap();
    }
    let wallet = Arc::new(MemoryWallet::default());
    for id in [KEPT, GONE, ELSEWHERE] {
        wallet.store(&slot(id), "KOneDrive refresh token", &format!("RT-{id}")).await.unwrap();
    }

    let started = start(dir.path(), &wallet).await;
    eventually("the token and the directory of the account gone from config.toml to be deleted", || {
        let gone = wallet.current(&slot(GONE)).is_none() && !account_dir(dir.path(), GONE).exists();
        async move { gone }
    })
    .await;
    // Once more, after the start's own run: it holds the same lock.
    started.daemon.manager.remove_unowned_tokens().await;

    assert!(wallet.current(&slot(KEPT)).is_some(), "the token of an account config.toml has");
    assert_eq!(wallet.current(&slot(ELSEWHERE)).as_deref(), Some("RT-c0ffee000000"), "another configuration's");
    assert!(!account_dir(dir.path(), EMPTIED).exists(), "the directory of an account whose token is gone already");
    assert!(account_dir(dir.path(), KEPT).is_dir(), "the directory of an account config.toml has");
}

/// A locked wallet is not unlocked for the clean-up: the token stays until a start finds the
/// wallet open, and the directory with it, as the record of the token.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_locked_wallet_keeps_the_token_until_a_start_finds_it_open() {
    let dir = tempfile::tempdir().unwrap();
    write_config(dir.path(), &[]);
    std::fs::create_dir_all(account_dir(dir.path(), GONE)).unwrap();
    let wallet = Arc::new(MemoryWallet::default());
    wallet.store(&slot(GONE), "KOneDrive refresh token", "RT-GONE").await.unwrap();
    wallet.set_locked(true);

    let started = start(dir.path(), &wallet).await;
    started.daemon.manager.remove_unowned_tokens().await;
    assert_eq!(wallet.current(&slot(GONE)).as_deref(), Some("RT-GONE"));
    assert!(account_dir(dir.path(), GONE).is_dir());

    wallet.set_locked(false);
    started.daemon.manager.remove_unowned_tokens().await;
    assert_eq!(wallet.current(&slot(GONE)), None);
    assert!(!account_dir(dir.path(), GONE).exists());
}

/// Nothing is touched while `config.toml` is missing or cannot be read: a configuration that
/// cannot be read names no account, and every token would look unowned.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_touched_without_a_config_that_can_be_read() {
    for unreadable in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        if unreadable {
            std::fs::write(Paths::in_dir(dir.path()).config_file, "this is not = = toml").unwrap();
        }
        std::fs::create_dir_all(account_dir(dir.path(), GONE)).unwrap();
        let wallet = Arc::new(MemoryWallet::default());
        wallet.store(&slot(GONE), "KOneDrive refresh token", "RT-GONE").await.unwrap();

        let started = start(dir.path(), &wallet).await;
        started.daemon.manager.remove_unowned_tokens().await;
        assert_eq!(wallet.current(&slot(GONE)).as_deref(), Some("RT-GONE"), "unreadable: {unreadable}");
        assert!(account_dir(dir.path(), GONE).is_dir(), "unreadable: {unreadable}");
    }
}

/// Version 1's token goes only where this configuration was migrated from version 1
/// (`config.toml.v1`) and no account waits for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn version_1s_token_goes_only_where_this_configuration_was_migrated() {
    let dir = tempfile::tempdir().unwrap();
    write_config(dir.path(), &[]);
    let wallet = Arc::new(MemoryWallet::default());
    wallet.store(&Slot::V1, "KOneDrive refresh token", "RT-OLD").await.unwrap();
    let started = start(dir.path(), &wallet).await;
    started.daemon.manager.remove_unowned_tokens().await;
    assert_eq!(wallet.current(&Slot::V1).as_deref(), Some("RT-OLD"), "never migrated here: another configuration's");

    let mut copy = Paths::in_dir(dir.path()).config_file.into_os_string();
    copy.push(".v1");
    std::fs::write(&copy, "").unwrap();
    started.daemon.manager.remove_unowned_tokens().await;
    assert_eq!(wallet.current(&Slot::V1), None, "migrated here, and no account waits for it");

    // An account whose `legacy_token` is set: the token is its own, moved into its item at its
    // first load, never deleted.
    let dir = tempfile::tempdir().unwrap();
    write_config(dir.path(), &[(KEPT, "legacy_token = true")]);
    let mut copy = Paths::in_dir(dir.path()).config_file.into_os_string();
    copy.push(".v1");
    std::fs::write(&copy, "").unwrap();
    let wallet = Arc::new(MemoryWallet::default());
    wallet.store(&Slot::V1, "KOneDrive refresh token", "RT-OLD").await.unwrap();
    let started = start(dir.path(), &wallet).await;
    started.daemon.manager.remove_unowned_tokens().await;
    assert!(wallet.current(&Slot::V1).or(wallet.current(&slot(KEPT))).is_some(), "the migrated account's token is kept");
}

/// A bus on which a new account's objects cannot be put, and which locks the wallet first:
/// an adding that fails after its token was stored, whose delete the wallet refuses.
struct LockingExports {
    wallet: Arc<MemoryWallet>,
}

#[async_trait::async_trait]
impl konedrived::daemon::manager::Bus for LockingExports {
    async fn serve(&self, connection: &zbus::Connection, manager: &Arc<konedrived::daemon::manager::AccountManager>) -> zbus::Result<()> {
        konedrived::dbus::export::OnBus.serve(connection, manager).await
    }

    async fn export(
        &self,
        _connection: &zbus::Connection,
        _path: &zbus::zvariant::ObjectPath<'_>,
        _account: Arc<konedrived::account::AccountService>,
        _sync: Arc<konedrived::account_folder::SyncService>,
    ) -> zbus::Result<Vec<tokio::task::JoinHandle<()>>> {
        self.wallet.set_locked(true);
        Err(zbus::Error::Failure("no account on this bus".into()))
    }

    async fn unexport(&self, connection: &zbus::Connection, path: &zbus::zvariant::ObjectPath<'_>, partly: bool) -> zbus::Result<()> {
        konedrived::dbus::export::OnBus.unexport(connection, path, partly).await
    }

    async fn sign_in_finished(&self, connection: &zbus::Connection, sign_in: u32, outcome: &str, message: &str, account: &zbus::zvariant::ObjectPath<'_>, listed: bool) -> zbus::Result<()> {
        konedrived::dbus::export::OnBus.sign_in_finished(connection, sign_in, outcome, message, account, listed).await
    }
}

/// An adding that fails after its token was stored, with a wallet that refuses the delete:
/// the account leaves `config.toml`, its directory stays as the record of the token, and the
/// next start that finds the wallet open deletes the token, then the directory.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_adding_whose_token_stays_leaves_it_for_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let bus = TestBus::start();
    let server = MockServer::start().await;
    mock_microsoft(&server).await;
    let wallet = Arc::new(MemoryWallet::default());
    let options = konedrived::daemon::manager::Options {
        endpoints: endpoints(&server),
        wallet: wallet.clone(),
        sign_in_timeout: Duration::from_secs(10),
        baloo: konedrived::desktop::baloo::Baloo::disabled,
        thumbnails: None,
        drive: konedrived::daemon::manager::no_drive(),
        bus: Arc::new(LockingExports { wallet: wallet.clone() }),
        proxy_environment: Default::default(),
        latest_release: None,
    };
    let daemon = start_daemon_with(&bus, dir.path(), options).await;
    let client = bus.connect().await;
    let manager = AccountsProxy::builder(&client).cache_properties(zbus::proxy::CacheProperties::No).build().await.unwrap();
    let mut finished = manager.receive_sign_in_finished().await.unwrap();

    let (_, url) = manager.sign_in("", "", "read-only").await.unwrap();
    simulate_browser(&url, "code=good-code").await;
    let signal = tokio::time::timeout(Duration::from_secs(20), finished.next()).await.unwrap().unwrap();
    assert_eq!(signal.args().unwrap().outcome, FAILED);

    assert!(daemon.manager.config().snapshot().accounts.is_empty(), "the account is not in config.toml");
    assert_eq!(wallet.count(), 1, "its token stays: the wallet refused the delete");
    let accounts = Paths::in_dir(dir.path()).state_dir.join("accounts");
    let directories = || std::fs::read_dir(&accounts).unwrap().flatten().count();
    assert_eq!(directories(), 1, "its directory stays as the record of the token");

    wallet.set_locked(false);
    daemon.manager.remove_unowned_tokens().await;
    assert_eq!(wallet.count(), 0, "a start that finds the wallet open deletes it");
    assert_eq!(directories(), 0, "and the directory after it");
}

/// The folder of an account gone from `config.toml` is given back as a Forget leaves it, then
/// its directory goes. A folder another account in `config.toml` has now is not touched,
/// however its path is spelled, nor is another directory made where the folder was; one no
/// longer there has nothing to give back. An account `config.toml` has gets its own record of its folder at the start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_folder_of_an_account_gone_from_config_is_given_back() {
    const TAKEN: &str = "bbbbbbbbbbbb";
    const VANISHED: &str = "cccccccccccc";
    const REPLACED: &str = "dddddddddddd";
    let dir = tempfile::tempdir().unwrap();
    let kept = dir.path().join("Kept");
    let given_back = dir.path().join("Gone");
    tidied_folder(&kept);
    tidied_folder(&given_back);
    // A private directory made where a folder was moved away from: not the folder.
    let replacement = dir.path().join("Replaced");
    std::fs::create_dir(&replacement).unwrap();
    std::fs::write(replacement.join("a.txt"), "private").unwrap();
    std::fs::set_permissions(replacement.join("a.txt"), std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::set_permissions(&replacement, std::fs::Permissions::from_mode(0o700)).unwrap();
    record_folder(dir.path(), REPLACED, &replacement);
    // A folder of another kind than the cloud's: never brought up. Recorded by another way to
    // it, which is the same folder.
    std::fs::create_dir(dir.path().join("aux")).unwrap();
    let spelled = dir.path().join("aux/../Kept");
    write_config(dir.path(), &[(KEPT, &format!("root = {{ path = {:?}, source = \"local\" }}", spelled.display().to_string()))]);
    record_folder(dir.path(), GONE, &given_back);
    record_folder(dir.path(), TAKEN, &kept);
    record_folder(dir.path(), VANISHED, &dir.path().join("Vanished"));
    let wallet = Arc::new(MemoryWallet::default());
    wallet.store(&slot(GONE), "KOneDrive refresh token", "RT-GONE").await.unwrap();

    let _started = start(dir.path(), &wallet).await;
    eventually("the directories of the accounts gone from config.toml to be removed", || {
        let gone = [GONE, TAKEN, VANISHED, REPLACED].iter().all(|id| !account_dir(dir.path(), id).exists());
        async move { gone }
    })
    .await;
    assert_eq!(wallet.current(&slot(GONE)), None);
    assert_eq!(modes(&given_back), (0o755, 0o644), "given back with its write bits");
    assert_eq!(modes(&kept), (0o555, 0o444), "another account's folder is not touched");
    assert_eq!(modes(&replacement), (0o700, 0o600), "another directory where the folder was is not touched");
    let record = std::fs::read_to_string(account_dir(dir.path(), KEPT).join("folder.toml")).unwrap();
    assert!(record.contains(&spelled.display().to_string()), "{record}");
    std::fs::set_permissions(&kept, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A folder that cannot be reached, or whose record cannot be read, keeps its account's
/// directory, as the record by which the next start tries again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_not_all_given_back_keeps_the_directory_until_it_is() {
    if is_root() {
        return;
    }
    const UNREAD: &str = "eeeeeeeeeeee";
    let dir = tempfile::tempdir().unwrap();
    write_config(dir.path(), &[]);
    let closed = dir.path().join("Closed");
    let folder = closed.join("Gone");
    tidied_folder(&folder);
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
    record_folder(dir.path(), GONE, &folder);
    std::fs::create_dir_all(account_dir(dir.path(), UNREAD)).unwrap();
    std::fs::write(account_dir(dir.path(), UNREAD).join("folder.toml"), "path = [not a record").unwrap();
    let wallet = Arc::new(MemoryWallet::default());

    let started = start(dir.path(), &wallet).await;
    started.daemon.manager.remove_unowned_tokens().await;
    assert!(account_dir(dir.path(), GONE).is_dir(), "its directory stays while its folder cannot be reached");
    assert!(account_dir(dir.path(), UNREAD).is_dir(), "and while its record cannot be read");

    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o755)).unwrap();
    started.daemon.manager.remove_unowned_tokens().await;
    assert_eq!(modes(&folder), (0o755, 0o644));
    assert!(!account_dir(dir.path(), GONE).exists());
}

/// An account the daemon runs, taken out of `config.toml` by hand before it moved version 1's
/// item into its own, still may: the item is not deleted from under it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn version_1s_token_stays_while_an_account_that_runs_may_move_it() {
    let dir = tempfile::tempdir().unwrap();
    write_config(dir.path(), &[(KEPT, "legacy_token = true")]);
    let mut copy = Paths::in_dir(dir.path()).config_file.into_os_string();
    copy.push(".v1");
    std::fs::write(&copy, "").unwrap();
    let wallet = Arc::new(MemoryWallet::default());
    wallet.store(&Slot::V1, "KOneDrive refresh token", "RT-OLD").await.unwrap();
    // Locked: the account cannot move the item at its load.
    wallet.set_locked(true);
    let started = start(dir.path(), &wallet).await;

    write_config(dir.path(), &[]);
    wallet.set_locked(false);
    started.daemon.manager.remove_unowned_tokens().await;
    assert!(wallet.current(&Slot::V1).or(wallet.current(&slot(KEPT))).is_some(), "the running account's token is kept");
}
