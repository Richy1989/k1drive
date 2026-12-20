//! The consent to reach all files (`docs/design/account-drives.md` §4), against a fake Microsoft
//! (wiremock) and over a private bus: an organization's account asks it with a sign-in of its
//! own, pinned to it, and only a grant of it for the account's own drive is taken; a refused,
//! narrower, foreign or cancelled sign-in changes nothing; nothing of it is written to
//! `config.toml`; every refresh asks it once the grant has it. A personal account needs none.
//! The kind of account is read with its identity, and kept in `account.json`.

mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use common::*;
use k1drive_dbus::accounts::AccountProxy;
use k1drive_dbus::error_name;
use k1drive_dbus::testing::TestBus;
use k1drive_oauth::secret::RefreshTokenMemoryStore;
use k1drived::account::all_files_consent::AllFilesConsent;
use k1drived::account::cache::AccountInfo;
use k1drived::account::secret::SecretId;
use k1drived::account::testing::{single_account, SecretMemoryStore};
use k1drived::account::AccountService;
use k1drived::config::{AccountId, ConfigStore, DriveId, Paths};
use serde_json::json;
use wiremock::matchers::{body_string_contains, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ALL_FILES: &str = "Files.Read.All User.Read offline_access";
const READ_ONLY: &str = "Files.Read User.Read offline_access";

/// Graph says every drive is of `drive_type` (nothing, empty); the token endpoint's answers beyond
/// `mock_microsoft`'s: the code `all-code` grants the consent (AT6/RT6, drive D1), `narrow-code`
/// grants only `Files.Read` (AT3, D1), `other-code` is another Microsoft account that grants it
/// (AT4, D9). A refresh answers what it was asked for: `AT-ALL` for the consent, `AT-RO` for
/// `Files.Read`.
async fn mock_consent(server: &MockServer, drive_type: &str) {
    if !drive_type.is_empty() {
        Mock::given(method("GET"))
            .and(path("/me/drive"))
            .and(query_param("$select", "driveType"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"driveType": drive_type})))
            .with_priority(1)
            .mount(server)
            .await;
    }
    let code = |code: &str, body: serde_json::Value| {
        Mock::given(method("POST"))
            .and(path(TOKEN_PATH))
            .and(body_string_contains("grant_type=authorization_code"))
            .and(body_string_contains(format!("code={code}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .with_priority(1)
    };
    code("all-code", json!({"access_token": "AT6", "expires_in": 3600, "refresh_token": "RT6", "scope": ALL_FILES})).mount(server).await;
    code("narrow-code", json!({"access_token": "AT3", "expires_in": 3600, "refresh_token": "RT3", "scope": READ_ONLY})).mount(server).await;
    code("other-code", json!({"access_token": "AT4", "expires_in": 3600, "refresh_token": "RT4", "scope": ALL_FILES})).mount(server).await;
    for (token, drive) in [("AT6", "D1"), ("AT3", "D1"), ("AT4", "D9"), ("AT-ALL", "D1"), ("AT-RO", "D1")] {
        Mock::given(method("GET"))
            .and(path("/me/drive"))
            .and(header("authorization", format!("Bearer {token}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": drive, "quota": {"used": 1, "total": 2}})))
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(path("/me"))
            .and(header("authorization", format!("Bearer {token}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"displayName": "Test User", "userPrincipalName": "test@outlook.com"})))
            .mount(server)
            .await;
    }
    let refresh = |scope: &str, body: serde_json::Value| {
        Mock::given(method("POST"))
            .and(path(TOKEN_PATH))
            .and(body_string_contains("grant_type=refresh_token"))
            .and(body_string_contains(format!("scope={scope}+User.Read")))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .with_priority(1)
    };
    refresh("Files.Read.All", json!({"access_token": "AT-ALL", "expires_in": 3600, "scope": ALL_FILES})).mount(server).await;
    refresh("Files.Read", json!({"access_token": "AT-RO", "expires_in": 3600, "scope": READ_ONLY})).mount(server).await;
}

/// The scope every refresh asked for so far, in order.
async fn refreshes(server: &MockServer) -> Vec<String> {
    let requests = server.received_requests().await.unwrap();
    requests
        .iter()
        .filter(|r| r.url.path() == TOKEN_PATH)
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .filter(|body| body.contains("grant_type=refresh_token"))
        .map(|body| url::form_urlencoded::parse(body.as_bytes()).find(|(k, _)| k == "scope").map(|(_, v)| v.into_owned()).unwrap_or_default())
        .collect()
}

struct Setup {
    server: MockServer,
    secret_store: Arc<SecretMemoryStore>,
    daemon: k1drived::daemon::startup::Daemon,
    account: AccountProxy<'static>,
    service: Arc<AccountService>,
    id: AccountId,
    dir: tempfile::TempDir,
    _bus: TestBus,
}

impl Setup {
    fn config(&self) -> &Arc<ConfigStore> {
        self.daemon.manager.config()
    }

    fn config_text(&self) -> String {
        std::fs::read_to_string(self.config().file()).unwrap()
    }

    fn refresh_token(&self) -> Option<String> {
        self.secret_store.current(&SecretId::AccountToken(self.id.clone()))
    }

    fn kept(&self) -> AccountInfo {
        k1drived::account::cache::load(&Paths::in_dir(self.dir.path()).account(&self.id).unwrap().account_cache).unwrap()
    }

    async fn wait_for_consent(&self, consent: &str) {
        let account = &self.account;
        eventually(consent, || async move { account.all_files_consent().await.unwrap() == consent }).await;
    }

    async fn wait_for_error(&self, words: &str) -> String {
        let account = &self.account;
        eventually(words, || async move { account.last_error().await.unwrap().contains(words) }).await;
        account.last_error().await.unwrap()
    }
}

/// A daemon whose one account, "Test", is signed in read-only to drive D1 (code `good-code`:
/// AT1/RT1), on drives Graph says are of `drive_type`.
async fn signed_in(drive_type: &str) -> Setup {
    let bus = TestBus::start();
    let server = MockServer::start().await;
    mock_microsoft(&server).await;
    mock_consent(&server, drive_type).await;
    let dir = tempfile::tempdir().unwrap();
    let secret_store = Arc::new(SecretMemoryStore::default());
    let daemon = start_daemon(&bus, dir.path(), endpoints(&server), secret_store.clone(), Duration::from_secs(10)).await;
    let client = bus.connect().await;
    let path = daemon.manager.add("Test", &daemon.connection).await.unwrap().path.clone();
    let id = AccountId::new(path.as_str().rsplit('/').next().unwrap());
    let account = AccountProxy::builder(&client).path(path).cache_properties(zbus::proxy::CacheProperties::No).build().await.unwrap();
    let url = account.begin_sign_in().await.unwrap();
    assert_eq!(simulate_browser(&url, "code=good-code").await.status(), 200);
    let proxy = &account;
    eventually("the account's email", || async move { proxy.email().await.unwrap() == "test@outlook.com" }).await;
    let service = Arc::clone(&daemon.manager.accounts()[0].account);
    let config = Arc::clone(daemon.manager.config());
    let drive_of = || config.account(&id).unwrap().drive_id;
    eventually("the drive recorded", || async { drive_of() == DriveId::new("D1") }).await;
    Setup { server, secret_store, daemon, account, service, id, dir, _bus: bus }
}

/// An organization's account: its kind is read and kept, it has not given the consent, and
/// the consent's sign-in asks for `Files.Read.All`, pinned to the account. Nothing is written
/// before the grant, and only `account.json` after it: the consent is given, the refresh token
/// is the new one, every refresh asks for it, and the mode stays as it was. Given, it needs no
/// sign-in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_organizations_account_reaches_all_files_once_its_consent_is_granted() {
    let s = signed_in("business").await;
    s.wait_for_consent("not-given").await;
    assert_eq!(s.kept().account_kind, "organization", "the kind is kept with the account");
    let config_before = s.config_text();

    let url = s.account.begin_all_files_consent().await.unwrap();
    let query: HashMap<String, String> = url::Url::parse(&url).unwrap().query_pairs().into_owned().collect();
    assert_eq!(query["scope"], ALL_FILES);
    assert_eq!((query["prompt"].as_str(), query["login_hint"].as_str()), ("login", "test@outlook.com"));
    assert_eq!(s.account.all_files_consent().await.unwrap(), "not-given", "nothing before the grant");

    let page = simulate_browser(&url, "code=all-code").await.text().await.unwrap();
    assert!(page.contains("K1Drive can reach files shared with test@outlook.com"), "{page}");
    s.wait_for_consent("given").await;
    assert_eq!(s.config_text(), config_before, "nothing of it in config.toml");
    assert_eq!(s.refresh_token().as_deref(), Some("RT6"));
    assert_eq!(s.kept().granted_scopes, ALL_FILES);
    assert_eq!((s.account.mode().await.unwrap().as_str(), s.account.last_error().await.unwrap().as_str()), ("read-only", ""));

    s.service.tokens().invalidate().await;
    assert_eq!(s.service.tokens().access_token().await.unwrap(), "AT-ALL");
    assert_eq!(refreshes(&s.server).await.last().unwrap(), ALL_FILES, "every refresh asks for it");
    assert_eq!(s.account.begin_all_files_consent().await.unwrap(), "", "given already: no sign-in");
}

/// A consent that is cancelled, refused in the browser ("Need admin approval" among them),
/// granted without `Files.Read.All`, or signed in as another Microsoft account changes nothing:
/// the account stays signed in, read-only, with its refresh token, and syncs as before;
/// `LastError` says why, and what an administrator's approval has to do with it (the browser,
/// refused, is told what any sign-in refused there is).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_consent_that_is_not_granted_changes_nothing() {
    let s = signed_in("business").await;
    s.wait_for_consent("not-given").await;
    let config_before = s.config_text();
    let unchanged = |s: &Setup| {
        assert_eq!(s.config_text(), config_before);
        assert_eq!(s.refresh_token().as_deref(), Some("RT1"));
        assert_eq!(s.service.state().get().all_files_consent, AllFilesConsent::NotGiven);
    };

    s.account.begin_all_files_consent().await.unwrap();
    s.account.cancel_sign_in().await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(s.account.last_error().await.unwrap(), "", "a cancel says nothing");
    unchanged(&s);

    let url = s.account.begin_all_files_consent().await.unwrap();
    simulate_browser(&url, "error=access_denied&error_description=AADSTS90094").await;
    let said = s.wait_for_error("Need admin approval").await;
    assert!(said.starts_with("Microsoft did not give K1Drive access to files shared with you") && said.ends_with("the account syncs as before."), "{said}");
    unchanged(&s);

    let url = s.account.begin_all_files_consent().await.unwrap();
    assert_eq!(s.account.last_error().await.unwrap(), "", "a new consent starts afresh");
    simulate_browser(&url, "code=narrow-code").await;
    s.wait_for_error("Need admin approval").await;
    unchanged(&s);

    let url = s.account.begin_all_files_consent().await.unwrap();
    simulate_browser(&url, "code=other-code").await;
    s.wait_for_error("different Microsoft account; nothing changed").await;
    unchanged(&s);

    assert_eq!((s.account.mode().await.unwrap().as_str(), s.account.state().await.unwrap().as_str()), ("read-only", "signed-in"));
}

/// The consent with a device code asks for `Files.Read.All` and is taken as in the browser.
/// A personal account needs none; an account that is not signed in, or whose kind is not known,
/// is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_consent_with_a_device_code_is_asked_only_of_a_signed_in_organizations_account() {
    let s = signed_in("business").await;
    s.wait_for_consent("not-given").await;
    mock_device_code(&s.server, 900).await;
    Mock::given(method("POST"))
        .and(path(TOKEN_PATH))
        .and(body_string_contains("device_code=DC"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"access_token": "AT6", "expires_in": 3600, "refresh_token": "RT6", "scope": ALL_FILES})))
        .with_priority(1)
        .mount(&s.server)
        .await;
    let (code, _, expires_in) = s.account.begin_all_files_consent_with_device_code().await.unwrap();
    assert_eq!((code.as_str(), expires_in), (USER_CODE, 900));
    let asked = s.server.received_requests().await.unwrap();
    let asked = asked.iter().find(|request| request.url.path() == DEVICE_CODE_PATH).expect("a code was asked for");
    assert!(String::from_utf8_lossy(&asked.body).contains("scope=Files.Read.All+"), "the consent asks for Files.Read.All");
    s.wait_for_consent("given").await;
    assert_eq!(s.refresh_token().as_deref(), Some("RT6"));
    s.account.sign_out().await.unwrap();
    let refused = s.account.begin_all_files_consent().await.unwrap_err();
    assert_eq!(error_name(&refused).as_deref(), Some("io.github.kartas39.K1Drive.Error.NotSignedIn"), "{refused:?}");

    let personal = signed_in("personal").await;
    personal.wait_for_consent("not-needed").await;
    assert_eq!(personal.kept().account_kind, "personal");
    assert_eq!(personal.account.begin_all_files_consent().await.unwrap(), "", "none needed");
    assert_eq!(personal.account.begin_all_files_consent_with_device_code().await.unwrap(), (String::new(), String::new(), 0));
    assert_eq!(personal.refresh_token().as_deref(), Some("RT1"));

    let unknown = signed_in("").await;
    assert_eq!(unknown.account.all_files_consent().await.unwrap(), "");
    let refused = unknown.account.begin_all_files_consent().await.unwrap_err();
    assert_eq!(error_name(&refused).as_deref(), Some("io.github.kartas39.K1Drive.Error.Failed"), "{refused:?}");
    assert!(refused.to_string().contains("work or school account"), "{refused:?}");
}

/// At a start the kind and the grant kept in `account.json` decide the consent before the
/// service is asked anything: the first refresh asks for `Files.Read.All`. A kind the service
/// does not say now leaves the kind kept.
#[tokio::test]
async fn the_kind_and_the_grant_kept_decide_the_consent_at_a_start() {
    let server = MockServer::start().await;
    mock_microsoft(&server).await;
    mock_consent(&server, "business").await;
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    let config = ConfigStore::open(&paths);
    let id = config.add_account("Work").unwrap().id;
    config.record_drive(&id, &DriveId::new("D1").unwrap()).unwrap();
    let info = AccountInfo {
        email: "test@outlook.com".into(),
        granted_scopes: ALL_FILES.into(),
        drive_id: "D1".into(),
        account_kind: "organization".into(),
        ..AccountInfo::default()
    };
    k1drived::account::cache::save(&paths.account(&id).unwrap().account_cache, &info).unwrap();
    // Graph no longer says the kind.
    server.reset().await;
    mock_microsoft(&server).await;
    let svc = single_account(dir.path(), endpoints(&server), Arc::new(RefreshTokenMemoryStore::with_token("RT0")), Duration::from_secs(5)).await.unwrap();
    svc.startup().await;
    assert_eq!(svc.state().get().all_files_consent, AllFilesConsent::Given);
    wait_for(svc.state(), |s| s.display_name == "Test User").await;
    assert_eq!(refreshes(&server).await.first().map(String::as_str), Some(ALL_FILES), "the first refresh asks for it");
    let kept = k1drived::account::cache::load(&paths.account(&id).unwrap().account_cache).unwrap();
    assert_eq!(kept.account_kind, "organization", "kept when the service says none");
    assert_eq!(svc.state().get().account_kind, Some(k1drive_cloud::AccountKind::Organization));
}

/// A read-only account's refresh answered with a token that can write, consent Microsoft still
/// holds from when the account was read-write, beside the consent to reach all files given
/// read-only (F66): the token is used to read only, and the consent that answer names is given
/// all the same, so the next refresh asks for `Files.Read.All` and the person is not asked it
/// again.
#[tokio::test]
async fn a_consent_held_beside_writes_is_given_to_a_read_only_account() {
    const HELD: &str = "Files.ReadWrite Files.Read.All User.Read offline_access";
    let server = MockServer::start().await;
    mock_microsoft(&server).await;
    // Mounted before `mock_consent`'s: the first of a priority answers.
    Mock::given(method("POST"))
        .and(path(TOKEN_PATH))
        .and(body_string_contains("grant_type=refresh_token"))
        .and(body_string_contains("scope=Files.Read+User.Read"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"access_token": "AT-RO", "expires_in": 3600, "scope": HELD})))
        .with_priority(1)
        .mount(&server)
        .await;
    mock_consent(&server, "business").await;
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    let config = ConfigStore::open(&paths);
    let id = config.add_account("Work").unwrap().id;
    config.record_drive(&id, &DriveId::new("D1").unwrap()).unwrap();
    let info = AccountInfo {
        email: "test@outlook.com".into(),
        granted_scopes: READ_ONLY.into(),
        drive_id: "D1".into(),
        account_kind: "organization".into(),
        ..AccountInfo::default()
    };
    k1drived::account::cache::save(&paths.account(&id).unwrap().account_cache, &info).unwrap();
    let svc = single_account(dir.path(), endpoints(&server), Arc::new(RefreshTokenMemoryStore::with_token("RT0")), Duration::from_secs(5)).await.unwrap();
    svc.startup().await;
    assert_eq!(svc.state().get().all_files_consent, AllFilesConsent::NotGiven, "the grant kept has it not");

    let s = wait_for(svc.state(), |s| s.all_files_consent == AllFilesConsent::Given).await;
    assert_eq!((s.mode, s.granted_scopes.as_str(), s.wider_grant.as_str()), (k1drived::config::Mode::ReadOnly, READ_ONLY, HELD), "used to read only");
    svc.tokens().invalidate().await;
    svc.tokens().access_token().await.unwrap();
    let asked = refreshes(&server).await;
    assert_eq!((asked.first().map(String::as_str), asked.last().map(String::as_str)), (Some(READ_ONLY), Some(ALL_FILES)), "the next refresh asks for it");
}
