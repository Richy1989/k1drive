#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use konedrived::account::testing::single_account;
use konedrived::account::AccountService;
use konedrived::config::{AccountId, AppRegistration, ConfigError, ConfigStore, Paths, Tenant};
use konedrive_onedrive::sign_in::Endpoints;
use konedrive_oauth::secret::RefreshTokenMemoryStore;
use konedrived::account::state::{AccountSnapshot, StateHandle};
use serde_json::json;
use url::Url;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub const CLIENT_ID: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

/// Where a sign-in at `common` exchanges its code and refreshes its token.
pub const TOKEN_PATH: &str = "/common/oauth2/v2.0/token";

/// Whether the tests run as root, whom no mode keeps from reading or writing a directory.
pub fn is_root() -> bool {
    // SAFETY: no arguments, no failure.
    unsafe { libc::geteuid() == 0 }
}

pub fn endpoints(server: &MockServer) -> Endpoints {
    let base = Url::parse(&format!("{}/", server.uri())).unwrap();
    Endpoints { login: base.clone(), graph: base }
}

/// [`CLIENT_ID`] at `common`: the app registration of the tests' own accounts.
pub fn own_registration() -> AppRegistration {
    AppRegistration::Own { client_id: CLIENT_ID.into(), tenant: Tenant::Common }
}

/// Account `id` of `config` signs in with `registration`.
pub fn give_registration(config: &ConfigStore, id: &AccountId, registration: &AppRegistration) {
    config
        .update_account(id, |account| {
            account.set_app_registration(registration);
            Ok::<_, ConfigError>(())
        })
        .unwrap();
}

fn tokens_body() -> serde_json::Value {
    json!({"token_type": "Bearer", "access_token": "AT1", "expires_in": 3600, "refresh_token": "RT1"})
}

/// Token endpoint (code `good-code` and any refresh) plus `/me` and `/me/drive` for `AT1`.
pub async fn mock_microsoft(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path(TOKEN_PATH))
        .and(body_string_contains("grant_type=authorization_code"))
        .and(body_string_contains("code=good-code"))
        .respond_with(ResponseTemplate::new(200).set_body_json(tokens_body()))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path(TOKEN_PATH))
        .and(body_string_contains("grant_type=refresh_token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(tokens_body()))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me"))
        .and(header("authorization", "Bearer AT1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "displayName": "Test User", "mail": null, "userPrincipalName": "test@outlook.com"
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/drive"))
        .and(header("authorization", "Bearer AT1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "D1", "quota": {"used": 1073741824u64, "total": 5368709120u64}
        })))
        .mount(server)
        .await;
}

/// Where a sign-in at `common` asks for a device code.
pub const DEVICE_CODE_PATH: &str = "/common/oauth2/v2.0/devicecode";

/// The code [`mock_device_code`] gives to enter.
pub const USER_CODE: &str = "FQK3ZJ9PL";

/// Microsoft gives a device code at `common`, polled with no wait between polls and working
/// for `expires_in` seconds; the person enters [`USER_CODE`].
pub async fn mock_device_code(server: &MockServer, expires_in: u64) {
    Mock::given(method("POST"))
        .and(path(DEVICE_CODE_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "device_code": "DC", "user_code": USER_CODE, "verification_uri": "https://microsoft.com/devicelogin",
            "expires_in": expires_in, "interval": 0, "message": "To sign in, …"
        })))
        .mount(server)
        .await;
}

/// The next `times` polls of the device code are answered `answer`: an error of RFC 8628
/// §3.5, such as `authorization_pending`, or `None` for the tokens of `AT1`
/// ([`mock_microsoft`]'s `/me` and `/me/drive` answer for it).
pub async fn mock_device_code_poll(server: &MockServer, answer: Option<&str>, times: u64) {
    // An error is answered a little late, so that polls with no wait between them do not run
    // the mock hot.
    let response = match answer {
        Some(error) => ResponseTemplate::new(400)
            .set_body_json(json!({"error": error, "error_description": "said"}))
            .set_delay(Duration::from_millis(20)),
        None => ResponseTemplate::new(200).set_body_json(tokens_body()),
    };
    Mock::given(method("POST"))
        .and(path(TOKEN_PATH))
        .and(body_string_contains("device_code=DC"))
        .respond_with(response)
        .up_to_n_times(times)
        .mount(server)
        .await;
}

/// One account, signed out, in a directory of its own, on [`own_registration`], and Microsoft
/// mocked.
pub struct Fixture {
    pub server: MockServer,
    pub dir: tempfile::TempDir,
    pub store: Arc<RefreshTokenMemoryStore>,
    pub svc: Arc<AccountService>,
}

impl Fixture {
    pub async fn new(sign_in_timeout: Duration) -> Self {
        let server = MockServer::start().await;
        mock_microsoft(&server).await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(RefreshTokenMemoryStore::default());
        let config = ConfigStore::open(&Paths::in_dir(dir.path()));
        let id = config.add_account("Personal").unwrap().id;
        give_registration(&config, &id, &own_registration());
        let svc = single_account(dir.path(), endpoints(&server), store.clone(), sign_in_timeout).await.unwrap();
        Self { server, dir, store, svc }
    }

    /// The account's `account.json`.
    pub fn cache(&self) -> PathBuf {
        cache_of(self.dir.path(), &self.svc)
    }
}

/// Where `svc`, made with `single_account(dir, …)`, caches its name and quota.
pub fn cache_of(dir: &Path, svc: &AccountService) -> PathBuf {
    Paths::in_dir(dir).account(svc.id()).unwrap().account_cache
}

/// The daemon as `main` starts it (`accounts::start`), on a private bus: its files in
/// `dir`, Microsoft at `endpoints`, `secret_store` for the Secret Service, neither Baloo nor
/// thumbnails, and local folders only (`Options::drive` gives none).
pub async fn start_daemon(
    bus: &konedrive_dbus::testing::TestBus,
    dir: &Path,
    endpoints: Endpoints,
    secret_store: Arc<konedrived::account::testing::SecretMemoryStore>,
    sign_in_timeout: Duration,
) -> konedrived::daemon::startup::Daemon {
    let options = konedrived::daemon::manager::Options {
        endpoints,
        secret_stores: secret_store.as_secret_service(),
        sign_in_timeout,
        baloo: konedrived::desktop::baloo::Baloo::disabled,
        thumbnails: None,
        drive: konedrived::daemon::manager::no_drive(),
        bus: Arc::new(konedrived::dbus::export::OnBus),
        proxy_environment: Default::default(),
        latest_release: None,
    };
    start_daemon_with(bus, dir, options).await
}

/// [`start_daemon`] with `options` of the test's own.
pub async fn start_daemon_with(
    bus: &konedrive_dbus::testing::TestBus,
    dir: &Path,
    options: konedrived::daemon::manager::Options,
) -> konedrived::daemon::startup::Daemon {
    let registry = konedrived::account_folder::registry::Registry::new();
    konedrived::daemon::startup::start_on(bus.builder(), Paths::in_dir(dir), options, registry).await.unwrap()
}

/// Polls `check` until it holds (proxy properties are read from the daemon each time).
pub async fn eventually<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    for _ in 0..500 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("timed out waiting for {what}");
}

/// The live introspection of `path`.
pub async fn introspect(client: &zbus::Connection, path: &str) -> String {
    let introspectable = zbus::fdo::IntrospectableProxy::builder(client)
        .destination(konedrive_dbus::SERVICE_NAME)
        .unwrap()
        .path(path)
        .unwrap()
        .build()
        .await
        .unwrap();
    introspectable.introspect().await.unwrap()
}

/// Normalizes one interface to sorted lines such as `method SetLabel in=s out=`
/// and `property State s read`. Argument names are ignored.
pub fn signature_lines(xml: &str, interface: &str) -> Vec<String> {
    let start = xml
        .find(&format!("<interface name=\"{interface}\""))
        .unwrap_or_else(|| panic!("interface {interface} missing in:\n{xml}"));
    let end = start + xml[start..].find("</interface>").expect("unterminated interface");
    let mut lines = Vec::new();
    let mut method: Option<(String, String, String)> = None;
    let flush = |method: &mut Option<(String, String, String)>, lines: &mut Vec<String>| {
        if let Some((name, input, output)) = method.take() {
            lines.push(format!("method {name} in={input} out={output}"));
        }
    };
    for raw in xml[start..end].split('<').skip(1) {
        let tag = raw.split('>').next().unwrap_or_default().trim();
        let attr = |key: &str| -> String {
            let pattern = format!("{key}=\"");
            tag.find(&pattern)
                .map(|i| {
                    let rest = &tag[i + pattern.len()..];
                    rest[..rest.find('"').unwrap()].to_owned()
                })
                .unwrap_or_default()
        };
        if tag.starts_with("method ") {
            flush(&mut method, &mut lines);
            method = Some((attr("name"), String::new(), String::new()));
        } else if tag.starts_with("arg ") {
            if let Some((_, input, output)) = method.as_mut() {
                if attr("direction") == "out" {
                    output.push_str(&attr("type"));
                } else {
                    input.push_str(&attr("type"));
                }
            }
        } else if tag.starts_with("/method") {
            flush(&mut method, &mut lines);
        } else if tag.starts_with("property ") {
            flush(&mut method, &mut lines);
            lines.push(format!("property {} {} {}", attr("name"), attr("type"), attr("access")));
        } else if tag.starts_with("signal ") {
            flush(&mut method, &mut lines);
            lines.push(format!("signal {}", attr("name")));
        }
    }
    flush(&mut method, &mut lines);
    lines.sort();
    lines
}

/// Plays the browser: calls the authorization URL's redirect URI with `params` and its `state`.
pub async fn simulate_browser(authorize_url: &str, params: &str) -> reqwest::Response {
    let url = Url::parse(authorize_url).unwrap();
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let redirect = query["redirect_uri"].replace("localhost", "127.0.0.1");
    reqwest::get(format!("{redirect}/?{params}&state={}", query["state"])).await.unwrap()
}

pub async fn wait_for(state: &StateHandle, pred: impl Fn(&AccountSnapshot) -> bool) -> AccountSnapshot {
    let mut changes = state.subscribe();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let snapshot = changes.borrow_and_update().clone();
            if pred(&snapshot) {
                return snapshot;
            }
            changes.changed().await.expect("state channel closed");
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out; last state: {:?}", state.get()))
}

/// The `org.freedesktop.DBus.Properties` of the account at `path`, read by `client`: its
/// `PropertiesChanged` and its `GetAll`.
pub async fn account_properties(client: &zbus::Connection, path: &zbus::zvariant::ObjectPath<'_>) -> zbus::fdo::PropertiesProxy<'static> {
    zbus::fdo::PropertiesProxy::builder(client).destination(konedrive_dbus::SERVICE_NAME).unwrap().path(path.to_owned()).unwrap().build().await.unwrap()
}

/// The properties of `Account`, as their names and values, that the next `PropertiesChanged`
/// of `Account` saying `property` is `value` carries; those before it are passed over.
pub async fn receive_carrying(
    changes: &mut (impl futures_util::Stream<Item = zbus::fdo::PropertiesChanged> + Unpin),
    property: &str,
    value: zbus::zvariant::Value<'_>,
) -> std::collections::BTreeMap<String, zbus::zvariant::OwnedValue> {
    use futures_util::StreamExt;
    loop {
        let signal = tokio::time::timeout(Duration::from_secs(10), changes.next()).await.expect("a PropertiesChanged within 10 s").expect("the bus goes on");
        let args = signal.args().unwrap();
        if args.interface_name.as_str() == konedrive_dbus::ACCOUNT_INTERFACE_NAME && args.changed_properties.get(property) == Some(&value) {
            return args.changed_properties.iter().map(|(name, value)| (name.to_string(), value.try_to_owned().unwrap())).collect();
        }
    }
}

/// Every one of `together` is in `carried`, with the value the daemon answers now.
pub async fn assert_carried(properties: &zbus::fdo::PropertiesProxy<'_>, carried: &std::collections::BTreeMap<String, zbus::zvariant::OwnedValue>, together: &[&str]) {
    let interface = zbus::names::InterfaceName::from_static_str(konedrive_dbus::ACCOUNT_INTERFACE_NAME).unwrap();
    let answered = properties.get_all(interface).await.unwrap();
    for name in together {
        assert_eq!(carried.get(*name), answered.get(*name), "{name} in {:?}", carried.keys().collect::<Vec<_>>());
    }
}
