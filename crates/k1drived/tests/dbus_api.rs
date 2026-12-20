//! `io.github.kartas39.K1Drive.Account` over a private test bus, on the account object the manager
//! exports (`/io/github/kartas39/K1Drive/Accounts/<id>`); the client id is `Accounts`'s. And the checked-in
//! XML of the interfaces on that object, `Account` and its folder's `Folder`, held against
//! the live ones.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use futures_util::StreamExt;
use k1drive_dbus::accounts::{AccountProxy, AccountsProxy, FolderProxy};
use k1drive_dbus::testing::TestBus;
use k1drive_dbus::{ACCOUNT_INTERFACE_NAME, FOLDER_INTERFACE_NAME};
use k1drived::account::secret::SecretId;
use k1drived::account::testing::SecretMemoryStore;
use k1drived::config::AccountId;
use wiremock::MockServer;

const XML: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../dbus/io.github.kartas39.K1Drive.Account.xml"));
const FOLDER_XML: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../dbus/io.github.kartas39.K1Drive.Folder.xml"));

struct Setup {
    manager: AccountsProxy<'static>,
    proxy: AccountProxy<'static>,
    id: String,
    secret_store: Arc<SecretMemoryStore>,
    client: zbus::Connection,
    _daemon: k1drived::daemon::startup::Daemon,
    _server: MockServer,
    _dir: tempfile::TempDir,
    _bus: TestBus,
}

/// A daemon with one account, `Personal`, and Microsoft played by wiremock.
async fn setup(sign_in_timeout: Duration) -> Setup {
    let bus = TestBus::start();
    let server = MockServer::start().await;
    mock_microsoft(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let secret_store = Arc::new(SecretMemoryStore::default());
    let daemon = start_daemon(&bus, dir.path(), endpoints(&server), secret_store.clone(), sign_in_timeout).await;
    let client = bus.connect().await;
    let manager = AccountsProxy::new(&client).await.unwrap();
    let path = daemon.manager.add("Personal", &daemon.connection).await.unwrap().path.clone();
    let id = path.as_str().rsplit('/').next().unwrap().to_owned();
    let proxy = AccountProxy::new(&client, path).await.unwrap();
    Setup { manager, proxy, id, secret_store, client, _daemon: daemon, _server: server, _dir: dir, _bus: bus }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exposes_initial_properties() {
    let s = setup(Duration::from_secs(5)).await;
    assert_eq!(s.proxy.state().await.unwrap(), "signed-out");
    assert_eq!(s.proxy.last_error().await.unwrap(), "");
    assert_eq!((s.proxy.read_only_wanted().await.unwrap(), s.proxy.unsent_before_read_only().await.unwrap()), (false, 0));
    assert_eq!(s.proxy.quota_total().await.unwrap(), 0);
    assert_eq!(s.proxy.id().await.unwrap(), s.id);
    assert_eq!(s.proxy.label().await.unwrap(), "Personal");
    assert_eq!(s.proxy.mode().await.unwrap(), "read-only");
    assert_eq!((s.proxy.client_id().await.unwrap(), s.proxy.tenant().await.unwrap()), (String::new(), String::new()));
    // Its folder, on the same object: signed out, the sync is doing nothing.
    let folder = FolderProxy::new(&s.client, s.proxy.inner().path().to_owned()).await.unwrap();
    assert_eq!(folder.overall().await.unwrap(), k1drive_dbus::overall::Reason::SignedOut.into());
    assert_eq!(folder.sync_reason().await.unwrap(), "");
}

/// A setting of the folder is said once, before the call answers: by the call, through what
/// the folder's own task sends, which then does not send it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_setting_is_said_once() {
    let s = setup(Duration::from_secs(5)).await;
    let path = s.proxy.inner().path().to_owned();
    let properties = zbus::fdo::PropertiesProxy::builder(&s.client)
        .destination(k1drive_dbus::SERVICE_NAME)
        .path(path.clone())
        .build()
        .await
        .unwrap();
    let mut changed = properties.receive_properties_changed().await.unwrap();
    let folder = FolderProxy::builder(&s.client).path(path).cache_properties(zbus::proxy::CacheProperties::No).build().await.unwrap();
    folder.set_ignore_patterns(&["*.tmp"]).await.unwrap();
    let mut carrying = 0;
    while let Ok(Some(signal)) = tokio::time::timeout(Duration::from_millis(500), changed.next()).await {
        carrying += usize::from(signal.args().unwrap().changed_properties.contains_key("IgnorePatterns"));
    }
    assert_eq!(carrying, 1);
    assert_eq!(folder.ignore_patterns().await.unwrap(), ["*.tmp"]);
}

/// The daemon's build, as `k1drivectl --version` and the window read it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exposes_its_build() {
    let s = setup(Duration::from_secs(5)).await;
    assert_eq!(s.manager.version().await.unwrap(), k1drive_dbus::version::VERSION);
    assert_eq!(s.manager.commit().await.unwrap(), k1drive_dbus::version::COMMIT);
    assert!(s.manager.version().await.unwrap().starts_with(env!("CARGO_PKG_VERSION")));
}

/// `SetAppRegistration` refuses what is not a registration `InvalidArgs`, answers no sign-in
/// for the registration the account has already, and refuses `Failed` an account whose drive
/// is not known and cannot be learned: this one has never signed in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_app_registration_refuses_before_any_sign_in() {
    let s = setup(Duration::from_secs(5)).await;
    let refused = |result: zbus::Result<String>| match result {
        Err(error) => match k1drive_dbus::error_name(&error) {
            Some(name) => (name.to_string(), k1drive_dbus::error_message(&error).unwrap_or_default().to_owned()),
            None => panic!("{error:?}"),
        },
        Ok(url) => panic!("{url:?}"),
    };
    for (client_id, tenant, said) in [
        ("abc", "", k1drived::config::INVALID_CLIENT_ID),
        (CLIENT_ID, "a?b", k1drived::config::INVALID_TENANT),
        ("", "organizations", k1drived::config::TENANT_WITHOUT_CLIENT_ID),
    ] {
        let (name, message) = refused(s.proxy.set_app_registration(client_id, tenant).await);
        assert_eq!((name.as_str(), message.as_str()), ("org.freedesktop.DBus.Error.InvalidArgs", said));
    }
    assert_eq!(s.proxy.set_app_registration("", " common ").await.unwrap(), "", "k1drive's own already");
    let (name, message) = refused(s.proxy.set_app_registration(CLIENT_ID, "consumers").await);
    assert_eq!(name, "org.freedesktop.DBus.Error.Failed");
    assert!(message.starts_with("This account's OneDrive drive is not known yet"), "{message}");
    assert_eq!((s.proxy.client_id().await.unwrap(), s.proxy.last_error().await.unwrap()), (String::new(), String::new()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sign_in_and_out_over_dbus() {
    let s = setup(Duration::from_secs(10)).await;
    let proxy = &s.proxy;
    let url = proxy.begin_sign_in().await.unwrap();
    eventually("signing-in", || async move { proxy.state().await.unwrap() == "signing-in" }).await;

    assert_eq!(simulate_browser(&url, "code=good-code").await.status(), 200);
    eventually("quota", || async move { proxy.quota_total().await.unwrap() == 5368709120 }).await;
    assert_eq!(proxy.state().await.unwrap(), "signed-in");
    assert_eq!(proxy.display_name().await.unwrap(), "Test User");
    assert_eq!(proxy.email().await.unwrap(), "test@outlook.com");
    assert_eq!(proxy.quota_used().await.unwrap(), 1073741824);
    let item = SecretId::AccountToken(AccountId::new(s.id.clone()));
    assert_eq!(s.secret_store.current(&item).as_deref(), Some("RT1"));
    assert_eq!(s.secret_store.label(&item).as_deref(), Some("K1Drive: test@outlook.com"));

    proxy.sign_out().await.unwrap();
    eventually("signed-out", || async move { proxy.state().await.unwrap() == "signed-out" }).await;
    assert_eq!(proxy.display_name().await.unwrap(), "");
    assert_eq!(s.secret_store.current(&item), None);
}

/// One change of the account's state is one `PropertiesChanged`, carrying every property it
/// changed with the value the daemon answers: a client never reads `signed-out` with the
/// name of the account that signed out, nor a name without its email, nor half a quota
/// (#363). Changes that come close together may go out as one; one is never split.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_of_the_account_is_one_properties_changed() {
    let s = setup(Duration::from_secs(10)).await;
    let properties = account_properties(&s.client, s.proxy.inner().path()).await;
    let mut changes = properties.receive_properties_changed().await.unwrap();

    let url = s.proxy.begin_sign_in().await.unwrap();
    assert_eq!(simulate_browser(&url, "code=good-code").await.status(), 200);
    // The profile is one change, and the quota read after it another.
    let named = receive_carrying(&mut changes, "DisplayName", "Test User".into()).await;
    assert_carried(&properties, &named, &["DisplayName", "Email"]).await;
    let quota = match named.contains_key("QuotaTotal") {
        true => named,
        false => receive_carrying(&mut changes, "QuotaTotal", 5368709120u64.into()).await,
    };
    assert_carried(&properties, &quota, &["QuotaTotal", "QuotaUsed"]).await;

    s.proxy.sign_out().await.unwrap();
    let signed_out = receive_carrying(&mut changes, "State", "signed-out".into()).await;
    assert_carried(&properties, &signed_out, &["State", "DisplayName", "Email", "QuotaTotal", "QuotaUsed"]).await;
    assert_eq!(signed_out["DisplayName"], zbus::Variant::from("").try_to_owned().unwrap(), "the name goes with the state");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn introspection_matches_the_checked_in_xml() {
    let s = setup(Duration::from_secs(5)).await;
    let live = introspect(&s.client, s.proxy.inner().path().as_str()).await;
    assert_eq!(signature_lines(&live, ACCOUNT_INTERFACE_NAME), signature_lines(XML, ACCOUNT_INTERFACE_NAME));
    assert_eq!(signature_lines(&live, FOLDER_INTERFACE_NAME), signature_lines(FOLDER_XML, FOLDER_INTERFACE_NAME));
}
