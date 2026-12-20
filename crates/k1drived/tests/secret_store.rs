//! Where the secrets are kept (`docs/design/accounts.md` §9), over a private test bus: the
//! switch of `Accounts.SetSecretStore`, the start's clean-up of the store not in use, and the
//! manual proxy's password across a switch. Both stores are in memory.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use k1drive_dbus::accounts::{AccountProxy, AccountsProxy, FolderProxy};
use k1drive_dbus::overall::Reason;
use k1drive_dbus::error_name;
use k1drive_dbus::testing::TestBus;
use k1drived::cloud_service::ServiceEndpoints;
use k1drive_proxy::proxy_setting::{ProxyAddress, ProxyLogin, ProxyServer, ProxySetting};
use k1drived::account::secret::{Missing, SecretError, SecretId, SecretStore, SecretStores};
use k1drived::account::state::SignInState;
use k1drived::account::testing::SecretMemoryStore;
use k1drived::config::AccountId;

const PROXY: &str = "http://proxy.example:3128";

/// The id of the account in [`WITH_ACCOUNT`].
const ACCOUNT: &str = "3f9a1c0e5b7d";

/// `config.toml` with a manual proxy that asks for a login.
const WITH_PROXY: &str =
    "proxy = \"manual\"\nproxy_address = \"http://proxy.example:3128\"\nproxy_user_name = \"ann\"\n";

/// `config.toml` with one account, its secrets in files.
const WITH_ACCOUNT: &str = "secret_store = \"files\"\n[[accounts]]\nid = \"3f9a1c0e5b7d\"\nlabel = \"Personal\"\nmode = \"read-only\"\nservice = \"onedrive\"\n";

/// The manual proxy's password, as the stores keep it.
fn proxy_password() -> SecretId {
    SecretId::ProxyPassword { address: PROXY.into(), user: "ann".into() }
}

/// The manual proxy with the login `ann` and `password`.
fn through_proxy(password: &str) -> ProxySetting {
    ProxySetting::Manual(ProxyServer { address: ProxyAddress::parse(PROXY).unwrap(), login: Some(ProxyLogin::new("ann", password)) })
}

/// The daemon on `config` (the text of its `config.toml`, if any), its Secret Service
/// `secret_service` and its files `files`, and a client of it.
struct Daemon {
    daemon: k1drived::daemon::startup::Daemon,
    manager: AccountsProxy<'static>,
    _client: zbus::Connection,
    dir: tempfile::TempDir,
    _bus: TestBus,
}

impl Daemon {
    async fn start(config: Option<&str>, secret_service: Arc<dyn SecretStore>, files: Arc<dyn SecretStore>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        if let Some(config) = config {
            std::fs::write(dir.path().join("config.toml"), config).unwrap();
        }
        Self::start_in(dir, ServiceEndpoints::real(), secret_service, files).await
    }

    /// The daemon on the files a test prepared in `dir`, its services at `endpoints`.
    async fn start_in(dir: tempfile::TempDir, endpoints: ServiceEndpoints, secret_service: Arc<dyn SecretStore>, files: Arc<dyn SecretStore>) -> Self {
        let bus = TestBus::start();
        let options = k1drived::daemon::manager::Options {
            endpoints,
            secret_stores: SecretStores { secret_service, files },
            sign_in_timeout: Duration::from_secs(5),
            baloo: k1drived::desktop::baloo::Baloo::disabled,
            thumbnails: None,
            drive: k1drived::daemon::manager::no_drive(),
            bus: Arc::new(k1drived::dbus::export::OnBus),
            proxy_environment: Default::default(),
            latest_release: None,
        };
        let daemon = start_daemon_with(&bus, dir.path(), options).await;
        let client = bus.connect().await;
        let manager = AccountsProxy::builder(&client).cache_properties(zbus::proxy::CacheProperties::No).build().await.unwrap();
        Self { daemon, manager, _client: client, dir, _bus: bus }
    }

    fn config(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("config.toml")).unwrap()
    }
}

/// The sentence a call is refused with while the accounts wait for the Secret Service.
const WAITING: &str = "waiting for the system's wallet, where the sign-ins are kept: open the wallet, or keep the secrets in \
     files (k1drivectl settings secret-store files)";

/// `docs/design/accounts.md` §9.1: a Secret Service that is not there at the start is asked
/// nothing until it is. The account waits, and says so (`Account.State`, `Folder.Overall`); a
/// sign-in, a sign-out, a switch of the mode, a removal and a new account's sign-in are refused
/// with [`WAITING`]; the proxy goes without its password, and the files, not in use, are not
/// cleared. When the store comes, with no restart, the account is signed in with the token kept
/// there, the proxy takes its password, and the start's clean-up runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_absent_store_holds_the_accounts_until_it_is_there() {
    let (service, files) = (Arc::new(SecretMemoryStore::default()), Arc::new(SecretMemoryStore::default()));
    service.set_missing(Some(Missing::Store));
    let token = SecretId::AccountToken(AccountId::new(ACCOUNT));
    service.store(&token, "label", "RT1").await.unwrap();
    service.store(&proxy_password(), "label", "secret").await.unwrap();
    files.store(&token, "label", "RT-LEFT").await.unwrap();
    let config = format!("{WITH_PROXY}[[accounts]]\nid = \"{ACCOUNT}\"\nlabel = \"Personal\"\nmode = \"read-only\"\nservice = \"onedrive\"\n");

    let d = Daemon::start(Some(&config), service.clone(), files.clone()).await;

    let path = d.manager.list().await.unwrap().remove(0);
    let account = d.daemon.manager.account(&path.as_ref()).unwrap();
    let on_bus = AccountProxy::builder(&d._client).path(path.clone()).cache_properties(zbus::proxy::CacheProperties::No).build().await.unwrap();
    let folder = FolderProxy::builder(&d._client).path(path.clone()).cache_properties(zbus::proxy::CacheProperties::No).build().await.unwrap();
    assert_eq!(on_bus.state().await.unwrap(), "waiting-for-secret-service");
    assert_eq!(folder.overall().await.unwrap(), Reason::WaitingForSecretService.into());
    let refusals = [
        on_bus.begin_sign_in().await.map(drop).unwrap_err(),
        on_bus.sign_out().await.unwrap_err(),
        on_bus.set_mode("read-write", false).await.map(drop).unwrap_err(),
        d.manager.remove(&path.as_ref()).await.unwrap_err(),
        d.manager.sign_in("", "", "read-only").await.map(drop).unwrap_err(),
    ];
    for refused in refusals {
        assert!(refused.to_string().contains(WAITING), "{refused}");
    }
    assert!(d.config().contains(ACCOUNT), "not removed");
    assert_eq!(d.daemon.manager.proxy().setting(), through_proxy(""), "the proxy without its password");
    assert_eq!(files.current(&token).as_deref(), Some("RT-LEFT"), "no clean-up while the store is awaited");

    service.set_missing(None);

    wait_for(account.account.state(), |s| s.state == SignInState::SignedIn).await;
    let resolver = d.daemon.manager.proxy();
    let taken = through_proxy("secret");
    tokio::time::timeout(Duration::from_secs(5), resolver.changes().wait_for(|setting| *setting == taken)).await.unwrap().unwrap();
    let cleared = &files;
    eventually("the start's clean-up", || async move { cleared.count() == 0 }).await;
    assert_eq!(on_bus.state().await.unwrap(), "signed-in");
    assert_ne!(folder.overall().await.unwrap(), Reason::WaitingForSecretService.into());
}

/// An account with a folder waits the same way: the folder is brought up, nothing syncs,
/// and `Folder.Overall` says the wait; the account's name, email and quota are what its
/// cache kept. When the store comes, the account is signed in over that folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_account_with_a_folder_waits_and_shows_what_its_cache_kept() {
    use std::os::unix::fs::PermissionsExt;
    const ROOT_ID: &str = "0b6a1c9e-3f2d-4a8b-9c7e-5d4f3a2b1c0e";
    let (service, files) = (Arc::new(SecretMemoryStore::default()), Arc::new(SecretMemoryStore::default()));
    service.set_missing(Some(Missing::Store));
    service.store(&SecretId::AccountToken(AccountId::new(ACCOUNT)), "label", "RT1").await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    // The folder as a stop leaves it: a plain directory without its write bits.
    let folder = dir.path().join("OneDrive");
    std::fs::create_dir(&folder).unwrap();
    xattr::set(&folder, "user.k1drive.root", ROOT_ID.as_bytes()).unwrap();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).unwrap();
    let config = format!(
        "[[accounts]]\nid = \"{ACCOUNT}\"\nlabel = \"Personal\"\nmode = \"read-only\"\nservice = \"onedrive\"\n[accounts.root]\npath = {:?}\nid = \"{ROOT_ID}\"\nsource = \"onedrive\"\nbaloo_excluded = false\n",
        folder.display().to_string()
    );
    std::fs::write(dir.path().join("config.toml"), config).unwrap();
    let info = k1drived::account::cache::AccountInfo {
        display_name: "Ann".into(),
        email: "ann@outlook.com".into(),
        quota: k1drived::account::quota::QuotaFigures { used: 1, total: 2, remaining: 1, state: "normal".into(), read_at: 100, ..Default::default() },
        ..Default::default()
    };
    let cache = k1drived::config::Paths::in_dir(dir.path()).account(&AccountId::new(ACCOUNT)).unwrap().account_cache;
    k1drived::account::cache::save(&cache, &info).unwrap();

    let d = Daemon::start_in(dir, ServiceEndpoints::real(), service.clone(), files).await;

    let path = d.manager.list().await.unwrap().remove(0);
    let account = d.daemon.manager.account(&path.as_ref()).unwrap();
    let on_bus = AccountProxy::builder(&d._client).path(path.clone()).cache_properties(zbus::proxy::CacheProperties::No).build().await.unwrap();
    let on_folder = FolderProxy::builder(&d._client).path(path.clone()).cache_properties(zbus::proxy::CacheProperties::No).build().await.unwrap();
    assert_eq!(on_bus.state().await.unwrap(), "waiting-for-secret-service");
    assert_eq!((on_bus.display_name().await.unwrap(), on_bus.email().await.unwrap()), ("Ann".to_owned(), "ann@outlook.com".to_owned()));
    assert_eq!((on_bus.quota_used().await.unwrap(), on_bus.quota_total().await.unwrap()), (1, 2));
    assert_eq!(on_folder.path().await.unwrap(), folder.display().to_string());
    assert_eq!(on_folder.overall().await.unwrap(), Reason::WaitingForSecretService.into());

    service.set_missing(None);

    wait_for(account.account.state(), |s| s.state == SignInState::SignedIn).await;
    assert_eq!(on_bus.email().await.unwrap(), "ann@outlook.com");
    assert_ne!(on_folder.overall().await.unwrap(), Reason::WaitingForSecretService.into());
}

/// `config.toml` with the account [`ACCOUNT`], signed in to the drive `D1` before, and the
/// account `Work`, never signed in.
const SIGNED_IN_AND_NEVER: &str = "[[accounts]]\nid = \"3f9a1c0e5b7d\"\nlabel = \"Personal\"\nmode = \"read-only\"\nservice = \"onedrive\"\n\
     drive_id = \"D1\"\n\n[[accounts]]\nid = \"5c2e8b1a7f30\"\nlabel = \"Work\"\nmode = \"read-only\"\nservice = \"onedrive\"\n";

/// A directory with [`SIGNED_IN_AND_NEVER`], and the cache [`ACCOUNT`]'s sign-in left.
fn signed_in_and_never() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("config.toml"), SIGNED_IN_AND_NEVER).unwrap();
    let info = k1drived::account::cache::AccountInfo { display_name: "Ann".into(), email: "ann@outlook.com".into(), ..Default::default() };
    let cache = k1drived::config::Paths::in_dir(dir.path()).account(&AccountId::new(ACCOUNT)).unwrap().account_cache;
    k1drived::account::cache::save(&cache, &info).unwrap();
    dir
}

/// `docs/design/accounts.md` §9.1: a Secret Service with no default collection yet, as KWallet's
/// before a wallet is made, defers only the restore of an account that was signed in: it is
/// shown signed out meanwhile, as on any start that finds no sign-in kept, and one never signed
/// in is signed out as at any start. Once a collection is the default one, with no restart, the
/// account is signed in with the token kept there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_store_with_no_default_collection_defers_the_restore_of_the_accounts_signed_in() {
    let (service, files) = (Arc::new(SecretMemoryStore::default()), Arc::new(SecretMemoryStore::default()));
    // The token is kept where no default collection leads yet, as in a wallet not loaded yet.
    service.store(&SecretId::AccountToken(AccountId::new(ACCOUNT)), "label", "RT1").await.unwrap();
    service.set_missing(Some(Missing::DefaultCollection));

    let d = Daemon::start_in(signed_in_and_never(), ServiceEndpoints::real(), service.clone(), files).await;

    let paths = d.manager.list().await.unwrap();
    let on_bus = AccountProxy::builder(&d._client).path(paths[0].clone()).cache_properties(zbus::proxy::CacheProperties::No).build().await.unwrap();
    let (signed_in, never) = (d.daemon.manager.account(&paths[0].as_ref()).unwrap(), d.daemon.manager.account(&paths[1].as_ref()).unwrap());
    assert_eq!(on_bus.state().await.unwrap(), "signed-out");
    assert_eq!(on_bus.email().await.unwrap(), "", "nothing of the cache is shown");
    assert_eq!(never.account.state().get().state, SignInState::SignedOut);

    service.set_missing(None);

    wait_for(signed_in.account.state(), |s| s.state == SignInState::SignedIn).await;
    assert_eq!(on_bus.email().await.unwrap(), "ann@outlook.com");
    assert_eq!(never.account.state().get().state, SignInState::SignedOut, "nothing to restore");
}

/// `docs/design/accounts.md` §9.1: with no default collection in the Secret Service, a sign-in
/// is not refused: a new account's begins, and that of an account whose restore waits signs it
/// in, its token stored as in any store, which makes the collection.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_store_with_no_default_collection_lets_a_sign_in_make_it() {
    let server = wiremock::MockServer::start().await;
    mock_microsoft(&server).await;
    let (service, files) = (Arc::new(SecretMemoryStore::default()), Arc::new(SecretMemoryStore::default()));
    service.set_missing(Some(Missing::DefaultCollection));

    let d = Daemon::start_in(signed_in_and_never(), endpoints(&server), service.clone(), files).await;

    let paths = d.manager.list().await.unwrap();
    let on_bus = AccountProxy::builder(&d._client).path(paths[0].clone()).cache_properties(zbus::proxy::CacheProperties::No).build().await.unwrap();
    let signed_in = d.daemon.manager.account(&paths[0].as_ref()).unwrap();
    let (number, _url) = d.manager.sign_in("", "", "read-only").await.unwrap();
    assert!(d.manager.cancel_sign_in(number).await.unwrap());
    let url = on_bus.begin_sign_in().await.unwrap();
    assert_eq!(simulate_browser(&url, "code=good-code").await.status(), 200);

    wait_for(signed_in.account.state(), |s| s.state == SignInState::SignedIn).await;
    assert_eq!(service.current(&SecretId::AccountToken(AccountId::new(ACCOUNT))).as_deref(), Some("RT1"));
    assert_eq!(service.missing().await, None, "the token stored made the collection");
}

/// A switch to the files while the accounts wait for the Secret Service is not refused: it
/// signs them out, which ends their wait, and the Secret Service that comes later changes
/// nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_to_files_while_waiting_signs_the_accounts_out_and_the_store_later_changes_nothing() {
    let (service, files) = (Arc::new(SecretMemoryStore::default()), Arc::new(SecretMemoryStore::default()));
    service.set_missing(Some(Missing::Store));
    let config = format!("[[accounts]]\nid = \"{ACCOUNT}\"\nlabel = \"Personal\"\nmode = \"read-only\"\nservice = \"onedrive\"\n");
    let d = Daemon::start(Some(&config), service.clone(), files).await;
    let path = d.manager.list().await.unwrap().remove(0);
    let account = d.daemon.manager.account(&path.as_ref()).unwrap();
    assert_eq!(account.account.state().get().state, SignInState::WaitingForSecretService);

    d.manager.set_secret_store("files").await.unwrap();

    assert_eq!(account.account.state().get().state, SignInState::SignedOut);
    service.store(&SecretId::AccountToken(AccountId::new(ACCOUNT)), "label", "RT1").await.unwrap();
    service.set_missing(None);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(account.account.state().get().state, SignInState::SignedOut, "the token in the Secret Service is not read");
}

/// Files are always there: a start on them waits for nothing, whether a Secret Service is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_on_files_waits_for_no_secret_service() {
    let (service, files) = (Arc::new(SecretMemoryStore::default()), Arc::new(SecretMemoryStore::default()));
    service.set_missing(Some(Missing::Store));
    files.store(&SecretId::AccountToken(AccountId::new(ACCOUNT)), "label", "RT1").await.unwrap();

    let d = Daemon::start(Some(WITH_ACCOUNT), service, files).await;

    let path = d.manager.list().await.unwrap().remove(0);
    assert_eq!(d.daemon.manager.account(&path.as_ref()).unwrap().account.state().get().state, SignInState::SignedIn);
}

/// A switch of the secret store moves no secret. The store it goes to is cleared first: a locked
/// one refuses the switch, and nothing changes. This configuration's secrets go from the store
/// left, its account's token and its proxy's password; another configuration's token stays.
/// Every account is signed out. The manual proxy is gone through without its password. `SecretStore` and `config.toml` say the
/// new store, and the reply what to do now. The same store again changes nothing; another word
/// is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_of_the_secret_store_moves_no_secret() {
    let (service, files) = (Arc::new(SecretMemoryStore::default()), Arc::new(SecretMemoryStore::default()));
    service.store(&proxy_password(), "label", "secret").await.unwrap();
    let elsewhere = SecretId::AccountToken(AccountId::new("c0ffee000000"));
    service.store(&elsewhere, "label", "RT-ELSEWHERE").await.unwrap();
    let d = Daemon::start(Some(WITH_PROXY), service.clone(), files.clone()).await;
    let resolver = d.daemon.manager.proxy();
    let taken = through_proxy("secret");
    tokio::time::timeout(Duration::from_secs(5), resolver.changes().wait_for(|setting| *setting == taken)).await.unwrap().unwrap();
    let path = d.daemon.manager.add("Personal", &d.daemon.connection).await.unwrap().path.clone();
    let account = d.daemon.manager.account(&path.as_ref()).unwrap();
    service.store(&SecretId::AccountToken(account.id.clone()), "label", "RT1").await.unwrap();
    account.account.state().update(|s| s.state = SignInState::SignedIn);
    assert_eq!(d.manager.secret_store().await.unwrap(), "secret-service");
    files.set_locked(true);
    // The store it goes to is cleared first, and a locked one refuses the switch: unlocked once
    // that is seen.
    let refused = d.manager.set_secret_store("files").await.unwrap_err();
    assert!(refused.to_string().contains("nothing changed"), "{refused}");
    assert_eq!(account.account.state().get().state, SignInState::SignedIn, "{refused}");
    files.set_locked(false);

    let said = d.manager.set_secret_store("files").await.unwrap();

    assert!(said.starts_with("K1Drive's secrets are kept in files only you can read from now on. The account is signed out"), "{said}");
    assert!(said.contains("--user=ann") && !said.contains("not all deleted"), "{said}");
    assert_eq!(d.manager.secret_store().await.unwrap(), "files");
    assert!(d.config().contains("secret_store = \"files\""), "{}", d.config());
    assert_eq!((service.count(), files.count()), (1, 0), "nothing moved");
    assert_eq!(service.current(&elsewhere).as_deref(), Some("RT-ELSEWHERE"), "another configuration's");
    assert_eq!(account.account.state().get().state, SignInState::SignedOut);
    assert_eq!(resolver.setting(), through_proxy(""), "the proxy without its password");

    let said = d.manager.set_secret_store("files").await.unwrap();
    assert_eq!(said, "K1Drive's secrets are kept in files only you can read already.");
    let refused = d.manager.set_secret_store("keyring").await.unwrap_err();
    assert_eq!(error_name(&refused).as_deref(), Some("org.freedesktop.DBus.Error.InvalidArgs"), "{refused}");
}

/// A sign-out that asks no store signs an account out though the new store refuses every call
/// but the clean-up's: the switch goes on, and the account signs in again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_account_is_signed_out_whatever_the_new_store_answers() {
    let (service, files) = (Arc::new(SecretMemoryStore::default()), Arc::new(Refusing));
    let d = Daemon::start(None, service.clone(), files).await;
    let path = d.daemon.manager.add("Personal", &d.daemon.connection).await.unwrap().path.clone();
    let account = d.daemon.manager.account(&path.as_ref()).unwrap();
    service.store(&SecretId::AccountToken(account.id.clone()), "label", "RT1").await.unwrap();
    account.account.state().update(|s| s.state = SignInState::SignedIn);

    let said = d.manager.set_secret_store("files").await.unwrap();

    assert!(said.contains("The account is signed out"), "{said}");
    assert_eq!(account.account.state().get().state, SignInState::SignedOut);
    assert_eq!(service.count(), 0, "its token deleted from the store left");
}

/// A switch with nothing to delete asks the store left nothing: on a machine with no Secret
/// Service, the first step, to files, says no more than that.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_with_nothing_to_delete_asks_the_store_left_nothing() {
    let d = Daemon::start(None, Arc::new(Unavailable), Arc::new(SecretMemoryStore::default())).await;
    let said = d.manager.set_secret_store("files").await.unwrap();
    assert_eq!(said, "K1Drive's secrets are kept in files only you can read from now on.");
}

/// The store a switch goes to is cleared of this configuration's secrets first: a proxy
/// password an earlier switch left there is not taken for the one to give again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_clears_the_store_it_goes_to_first() {
    let (service, files) = (Arc::new(SecretMemoryStore::default()), Arc::new(SecretMemoryStore::default()));
    // The start clears the Secret Service, not in use, of the account's token: then it is done.
    service.store(&SecretId::AccountToken(AccountId::new(ACCOUNT)), "label", "RT-OLD").await.unwrap();
    let d = Daemon::start(Some(WITH_ACCOUNT), service.clone(), files.clone()).await;
    let cleared = &service;
    eventually("the start's clean-up", || async move { cleared.count() == 0 }).await;
    d.manager.set_manual_proxy(PROXY, "ann", "n3w").await.unwrap();
    // Left by an earlier switch, which could not delete it.
    service.store(&proxy_password(), "label", "0ld").await.unwrap();

    let said = d.manager.set_secret_store("secret-service").await.unwrap();

    assert!(!said.contains("not all deleted"), "{said}");
    assert_eq!((service.count(), files.count()), (0, 0), "neither store keeps a password");
    assert_eq!(d.daemon.manager.proxy().setting(), through_proxy(""), "the proxy without its password");
}

/// A switch to a Secret Service that does not answer is refused, whatever there is to delete:
/// an earlier switch may have left secrets in it, which would be taken once it answers again.
/// So is one from a value this version does not know: the accounts could not sign in with it.
/// Nothing changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_to_a_secret_service_that_does_not_answer_is_refused() {
    for (config, store) in [("secret_store = \"files\"\n", "files"), (WITH_ACCOUNT, "files"), ("secret_store = \"file\"\n", "file")] {
        let d = Daemon::start(Some(config), Arc::new(Unavailable), Arc::new(SecretMemoryStore::default())).await;

        let refused = d.manager.set_secret_store("secret-service").await.unwrap_err();

        assert!(refused.to_string().contains("no Secret Service answers on the session bus; nothing changed"), "{refused}");
        assert_eq!(d.manager.secret_store().await.unwrap(), store);
        assert_eq!(d.config(), config);
    }
}

/// Every start deletes this configuration's account tokens from the Secret Service when it is
/// not in use, by name. A proxy password there stays, though its login is this
/// configuration's: another configuration may keep the same one there, and only a switch, which
/// knows it was this one's, deletes it. Another configuration's token stays; the store in use
/// keeps its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_clears_the_secret_service_not_in_use_of_the_tokens() {
    let (service, files) = (Arc::new(SecretMemoryStore::default()), Arc::new(SecretMemoryStore::default()));
    let config = format!("{WITH_PROXY}secret_store = \"files\"\n[[accounts]]\nid = \"{ACCOUNT}\"\nlabel = \"Personal\"\nmode = \"read-only\"\nservice = \"onedrive\"\n");
    let own = SecretId::AccountToken(AccountId::new(ACCOUNT));
    let elsewhere = SecretId::AccountToken(AccountId::new("c0ffee000000"));
    for (secret, value) in [(&own, "RT-OLD"), (&proxy_password(), "theirs"), (&elsewhere, "RT-ELSEWHERE")] {
        service.store(secret, "label", value).await.unwrap();
    }
    files.store(&proxy_password(), "label", "n3w").await.unwrap();

    let d = Daemon::start(Some(&config), service.clone(), files.clone()).await;

    let (cleared, own) = (&service, &own);
    eventually("the start's clean-up", || async move { cleared.current(own).is_none() }).await;
    assert_eq!(service.current(&elsewhere).as_deref(), Some("RT-ELSEWHERE"));
    assert_eq!(service.current(&proxy_password()).as_deref(), Some("theirs"));
    let resolver = d.daemon.manager.proxy();
    let taken = through_proxy("n3w");
    tokio::time::timeout(Duration::from_secs(5), resolver.changes().wait_for(|setting| *setting == taken)).await.unwrap().unwrap();
    assert_eq!(files.current(&proxy_password()).as_deref(), Some("n3w"));
}

/// Every start deletes everything from the files when they are not in use: they are this
/// configuration's alone. The account's token goes, and every proxy password, of the login
/// kept and of one before it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_clears_the_files_not_in_use_of_everything() {
    let (service, files) = (Arc::new(SecretMemoryStore::default()), Arc::new(SecretMemoryStore::default()));
    let config = format!("{WITH_PROXY}[[accounts]]\nid = \"{ACCOUNT}\"\nlabel = \"Personal\"\nmode = \"read-only\"\nservice = \"onedrive\"\n");
    let before = SecretId::ProxyPassword { address: PROXY.into(), user: "bob".into() };
    for (secret, value) in [(&SecretId::AccountToken(AccountId::new(ACCOUNT)), "RT-OLD"), (&proxy_password(), "0ld"), (&before, "bob's")] {
        files.store(secret, "label", value).await.unwrap();
    }

    let _d = Daemon::start(Some(&config), service, files.clone()).await;

    let cleared = &files;
    eventually("the start's clean-up", || async move { cleared.count() == 0 }).await;
}

/// A `secret_store` this version does not know, as a hand edit leaves it, reads no secret and
/// deletes none, in either store: the account stays signed out and the proxy goes without its
/// password though both stores keep them, the start's clean-ups pass both stores by,
/// `Accounts.Remove` is refused, and `Accounts.LastError` says what to do. A switch then names
/// a store as a start would: nothing is cleared, the account signs in with the token kept
/// there, and the proxy takes its password.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_store_this_version_does_not_know_touches_neither_store() {
    let (service, files) = (Arc::new(SecretMemoryStore::default()), Arc::new(SecretMemoryStore::default()));
    let config = format!("{WITH_PROXY}secret_store = \"file\"\n[[accounts]]\nid = \"{ACCOUNT}\"\nlabel = \"Personal\"\nmode = \"read-only\"\nservice = \"onedrive\"\n");
    let unowned = SecretId::AccountToken(AccountId::new("c0ffee000000"));
    for store in [&service, &files] {
        for secret in [SecretId::AccountToken(AccountId::new(ACCOUNT)), proxy_password(), unowned.clone()] {
            store.store(&secret, "label", "kept").await.unwrap();
        }
    }
    let d = Daemon::start(Some(&config), service.clone(), files.clone()).await;
    let gone = d.dir.path().join("accounts").join("c0ffee000000");
    std::fs::create_dir_all(&gone).unwrap();
    let path = d.manager.list().await.unwrap().remove(0);
    let account = d.daemon.manager.account(&path.as_ref()).unwrap();

    d.daemon.manager.clear_store_not_in_use().await;
    d.daemon.manager.remove_unowned_tokens().await;

    assert_eq!((service.count(), files.count()), (3, 3), "nothing deleted");
    assert!(gone.is_dir());
    let state = account.account.state().get();
    assert_eq!((state.state, state.trouble), (SignInState::SignedOut, None), "Accounts.LastError says why");
    assert_eq!(d.daemon.manager.proxy().setting(), through_proxy(""));
    assert_eq!(d.manager.secret_store().await.unwrap(), "file");
    let said = d.manager.last_error().await.unwrap();
    assert!(said.contains("secret_store = \"file\" in config.toml is not known: choose the store your sign-ins are in"), "{said}");
    // Before its folder is forgotten: refused with LastError's sentence, not the sign-in's.
    let refused = d.manager.remove(&path.as_ref()).await.unwrap_err();
    assert!(refused.to_string().contains("choose the store your sign-ins are in") && d.config().contains(ACCOUNT), "{refused}");

    let said = d.manager.set_secret_store("files").await.unwrap();

    assert_eq!(said, "K1Drive's secrets are kept in files only you can read from now on.");
    assert!(d.config().contains("secret_store = \"files\""), "{}", d.config());
    assert_eq!((service.count(), files.count()), (3, 3), "nothing cleared");
    assert_eq!(account.account.state().get().state, SignInState::SignedIn);
    assert_eq!(d.daemon.manager.proxy().setting(), through_proxy("kept"));
    assert_eq!(d.manager.last_error().await.unwrap(), "");
}

/// The proxy's password read at the start from the store that was in use is dropped when a
/// switch came first, even when another switch came back to that store: the switches deleted
/// it there, and it is given again. The read is the test's own, awaited to its end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_password_read_before_a_switch_is_not_taken() {
    let service = Arc::new(HeldReads::new());
    service.inner.store(&proxy_password(), "label", "secret").await.unwrap();
    let d = Daemon::start(Some(WITH_PROXY), service.clone(), Arc::new(SecretMemoryStore::default())).await;
    // The start's read, then the test's, both held.
    tokio::time::timeout(Duration::from_secs(5), service.reading.notified()).await.unwrap();
    let manager = d.daemon.manager.clone();
    let taking = tokio::spawn(async move { manager.take_proxy_password().await });
    tokio::time::timeout(Duration::from_secs(5), service.reading.notified()).await.unwrap();

    d.manager.set_secret_store("files").await.unwrap();
    d.manager.set_secret_store("secret-service").await.unwrap();
    service.open.send_replace(true);
    tokio::time::timeout(Duration::from_secs(5), taking).await.unwrap().unwrap();

    assert_eq!(d.daemon.manager.proxy().setting(), through_proxy(""));
}

/// `Accounts.Remove` deletes the account's token from both stores: from the store not in use
/// too, where a switch may have left it. While that store does not delete it, the account's
/// directory stays, the record by which the clean-up of the tokens no account owns finds it;
/// that clean-up deletes it from both stores too, and then the directory.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_removed_accounts_token_goes_from_both_stores() {
    let (service, files) = (Arc::new(SecretMemoryStore::default()), Arc::new(SecretMemoryStore::default()));
    let token = SecretId::AccountToken(AccountId::new(ACCOUNT));
    // Left by a switch to the files, in a Secret Service locked from the start on.
    service.store(&token, "label", "RT-LEFT").await.unwrap();
    service.set_locked(true);
    let d = Daemon::start(Some(WITH_ACCOUNT), service.clone(), files.clone()).await;
    let dir = d.dir.path().join("accounts").join(ACCOUNT);
    let path = d.manager.list().await.unwrap().remove(0);

    d.manager.remove(&path.as_ref()).await.unwrap();

    assert!(!d.config().contains(ACCOUNT), "removed");
    assert_eq!(service.current(&token).as_deref(), Some("RT-LEFT"));
    assert!(dir.is_dir(), "the record stays");
    d.daemon.manager.remove_unowned_tokens().await;
    assert!(dir.is_dir(), "the record stays while the Secret Service is locked");

    service.set_locked(false);
    d.daemon.manager.remove_unowned_tokens().await;

    assert_eq!(service.count(), 0);
    assert!(!dir.exists());
}

/// An account a switch signs out stays held until the switch drops it, past the write of
/// `config.toml`: no sign-in of it begins and no refresh of its token starts meanwhile, so
/// neither stores a token in the store being left, nor reads one there and stores the next in
/// the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_account_signed_out_for_a_switch_is_held_until_it_is_let_go() {
    let d = Daemon::start(None, Arc::new(SecretMemoryStore::default()), Arc::new(SecretMemoryStore::default())).await;
    let path = d.daemon.manager.add("Personal", &d.daemon.connection).await.unwrap().path.clone();
    let account = d.daemon.manager.account(&path.as_ref()).unwrap().account.clone();

    let held = account.sign_out_here().await;

    let short = Duration::from_millis(50);
    assert!(tokio::time::timeout(short, account.begin_sign_in()).await.is_err(), "no sign-in begins");
    assert!(tokio::time::timeout(short, account.tokens().access_token()).await.is_err(), "no refresh starts");
    assert_eq!(account.state().get().state, SignInState::SignedOut);
    drop(held);
    assert!(account.tokens().access_token().await.is_err(), "signed out: no token to refresh");
}

/// A Secret Service that is not there: every call is refused `Unavailable`.
struct Unavailable;

#[async_trait::async_trait]
impl SecretStore for Unavailable {
    async fn exists(&self, _: &SecretId) -> Result<bool, SecretError> {
        Err(SecretError::Unavailable("no Secret Service on the session bus".into()))
    }
    async fn load(&self, _: &SecretId) -> Result<Option<String>, SecretError> {
        Err(SecretError::Unavailable("no Secret Service on the session bus".into()))
    }
    async fn store(&self, _: &SecretId, _: &str, _: &str) -> Result<(), SecretError> {
        Err(SecretError::Unavailable("no Secret Service on the session bus".into()))
    }
    async fn delete(&self, _: &SecretId) -> Result<(), SecretError> {
        Err(SecretError::Unavailable("no Secret Service on the session bus".into()))
    }
    async fn delete_while_open(&self, _: &SecretId) -> Result<(), SecretError> {
        Err(SecretError::Unavailable("no Secret Service on the session bus".into()))
    }
    async fn answers(&self) -> Result<(), SecretError> {
        Err(SecretError::Unavailable("no Secret Service on the session bus".into()))
    }
}

/// A store that answers, holds nothing and deletes, and refuses every other call: whatever a
/// sign-out would ask of it fails.
struct Refusing;

#[async_trait::async_trait]
impl SecretStore for Refusing {
    async fn exists(&self, _: &SecretId) -> Result<bool, SecretError> {
        Err(SecretError::Other("refused".into()))
    }
    async fn load(&self, _: &SecretId) -> Result<Option<String>, SecretError> {
        Err(SecretError::Other("refused".into()))
    }
    async fn store(&self, _: &SecretId, _: &str, _: &str) -> Result<(), SecretError> {
        Err(SecretError::Other("refused".into()))
    }
    async fn delete(&self, _: &SecretId) -> Result<(), SecretError> {
        Err(SecretError::Other("refused".into()))
    }
    async fn delete_while_open(&self, _: &SecretId) -> Result<(), SecretError> {
        Ok(())
    }
    async fn delete_every_proxy_password(&self) -> Result<(), SecretError> {
        Ok(())
    }
}

/// A store whose reads are answered only once `open` says so, as those of a locked wallet are
/// while it asks to be unlocked: the answer is what it held as the read began. `reading` is
/// told as a read starts.
struct HeldReads {
    inner: SecretMemoryStore,
    reading: tokio::sync::Notify,
    open: tokio::sync::watch::Sender<bool>,
}

impl HeldReads {
    fn new() -> Self {
        Self { inner: SecretMemoryStore::default(), reading: tokio::sync::Notify::new(), open: tokio::sync::watch::Sender::new(false) }
    }
}

#[async_trait::async_trait]
impl SecretStore for HeldReads {
    async fn exists(&self, secret: &SecretId) -> Result<bool, SecretError> {
        self.inner.exists(secret).await
    }
    async fn load(&self, secret: &SecretId) -> Result<Option<String>, SecretError> {
        let read = self.inner.load(secret).await;
        self.reading.notify_one();
        let _ = self.open.subscribe().wait_for(|open| *open).await;
        read
    }
    async fn store(&self, secret: &SecretId, label: &str, value: &str) -> Result<(), SecretError> {
        self.inner.store(secret, label, value).await
    }
    async fn delete(&self, secret: &SecretId) -> Result<(), SecretError> {
        self.inner.delete(secret).await
    }
    async fn delete_while_open(&self, secret: &SecretId) -> Result<(), SecretError> {
        self.inner.delete_while_open(secret).await
    }
}

/// A Nextcloud account's secret is a password: no file keeps it. With such an account there is no
/// switch to the files, with the files no such account is added, and where `config.toml` was edited
/// by hand nothing is read from them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_password_is_kept_in_no_file() {
    let token = SecretId::AccountToken(AccountId::new(ACCOUNT));
    let account = format!("[[accounts]]\nid = \"{ACCOUNT}\"\nlabel = \"Own\"\nmode = \"read-only\"\nservice = \"nextcloud\"\nserver = \"http://127.0.0.1:9/\"\n");
    let why = "kept in the system's wallet only, never in a file";

    let (service, files) = (Arc::new(SecretMemoryStore::default()), Arc::new(SecretMemoryStore::default()));
    service.store(&token, "label", "password").await.unwrap();
    let d = Daemon::start(Some(&account), service.clone(), files.clone()).await;
    let refused = d.manager.set_secret_store("files").await.unwrap_err();
    assert!(refused.to_string().contains(why), "{refused:?}");
    // Kept with no server by an earlier version, it is its server's from the first read on.
    assert_eq!((service.current(&token).as_deref(), files.count()), (Some("server=http://127.0.0.1:9/\npassword"), 0));
    assert!(!d.config().contains("secret_store"), "{}", d.config());

    let (service, files) = (Arc::new(SecretMemoryStore::default()), Arc::new(SecretMemoryStore::default()));
    files.store(&token, "label", "password").await.unwrap();
    let d = Daemon::start(Some(&format!("secret_store = \"files\"\n{account}")), service.clone(), files.clone()).await;
    let client = d.manager.inner().connection().clone();
    let account = AccountProxy::builder(&client).path(d.manager.list().await.unwrap().remove(0)).build().await.unwrap();
    assert_ne!(account.state().await.unwrap(), "signed-in");
    // Going back takes it from the files.
    d.manager.set_secret_store("secret-service").await.unwrap();
    assert_eq!((files.count(), service.count()), (0, 0));

    let d = Daemon::start(Some("secret_store = \"files\"\n"), service.clone(), files.clone()).await;
    let refused = d.manager.sign_in_to_server("nextcloud", "https://cloud.example.org", "read-only").await.unwrap_err();
    assert!(refused.to_string().contains(why), "{refused:?}");
}
