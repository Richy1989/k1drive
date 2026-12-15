//! `Account.SetAppRegistration`: an account signs in again with another app registration, and
//! takes it only once that sign-in reached its own drive. Microsoft is wiremock: the account's
//! first registration is [`CLIENT_ID`] at `common`, the new one [`NEW_CLIENT_ID`] at
//! `consumers`; the secret store is in memory.

mod common;

use std::time::Duration;

use common::*;
use konedrived::account::state::SignInState;
use konedrived::config::{AppRegistration, ConfigStore, Mode, Paths, Tenant, DEFAULT_CLIENT_ID};
use serde_json::json;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const NEW_CLIENT_ID: &str = "11111111-2222-3333-4444-555555555555";

/// Where the new registration exchanges its code and refreshes its token.
const NEW_TOKEN_PATH: &str = "/consumers/oauth2/v2.0/token";

fn new_registration() -> AppRegistration {
    AppRegistration::Own { client_id: NEW_CLIENT_ID.into(), tenant: Tenant::Named("consumers".into()) }
}

/// The new registration at `consumers`: the code `new-code` gives `AT-NEW` and `RT-NEW`, whose
/// drive is `drive`; `bad-code` is refused; a refresh with `RT-NEW` gives `AT-NEW2`.
async fn mock_new_registration(server: &MockServer, drive: &str) {
    Mock::given(method("POST"))
        .and(path(NEW_TOKEN_PATH))
        .and(body_string_contains(format!("client_id={NEW_CLIENT_ID}")))
        .and(body_string_contains("code=new-code"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"token_type": "Bearer", "access_token": "AT-NEW", "expires_in": 3600, "refresh_token": "RT-NEW"}),
        ))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path(NEW_TOKEN_PATH))
        .and(body_string_contains("code=bad-code"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "invalid_grant", "error_description": "bad code"})))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path(NEW_TOKEN_PATH))
        .and(body_string_contains(format!("client_id={NEW_CLIENT_ID}")))
        .and(body_string_contains("refresh_token=RT-NEW"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"token_type": "Bearer", "access_token": "AT-NEW2", "expires_in": 3600, "refresh_token": "RT-NEW"}),
        ))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me"))
        .and(header("authorization", "Bearer AT-NEW"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"displayName": "Test User", "userPrincipalName": "test@outlook.com"})))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/drive"))
        .and(header("authorization", "Bearer AT-NEW"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": drive, "quota": {"used": 1u64, "total": 2u64}})))
        .mount(server)
        .await;
}

/// The fixture's account signed in with its first registration, drive `D1` recorded.
async fn signed_in(sign_in_timeout: Duration) -> Fixture {
    let f = Fixture::new(sign_in_timeout).await;
    let url = f.svc.begin_sign_in().await.unwrap();
    simulate_browser(&url, "code=good-code").await;
    wait_for(f.svc.state(), |s| s.quota.total != 0).await;
    f
}

/// The bodies of the token requests `server` received at `token_path` that hold `holding`.
async fn token_requests(server: &MockServer, token_path: &str, holding: &str) -> Vec<String> {
    let requests = server.received_requests().await.unwrap();
    requests
        .iter()
        .filter(|r| r.url.path() == token_path)
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .filter(|body| body.contains(holding))
        .collect()
}

/// What `config.toml` holds now.
fn config_now(f: &Fixture) -> konedrived::config::Config {
    toml::from_str(&std::fs::read_to_string(Paths::in_dir(f.dir.path()).config_file).unwrap()).unwrap()
}

/// The account's registration in `config.toml`, in its state, and its stored refresh token.
fn registration_now(f: &Fixture) -> (AppRegistration, AppRegistration, Option<String>) {
    let config = config_now(f);
    (config.accounts[0].app_registration(), f.svc.state().get().registration, f.store.current())
}

/// A change on a signed-in account: nothing changes while it waits; once its sign-in reached
/// the account's drive, `config.toml`, the stored token and the state hold the new
/// registration, the next refresh goes to the new tenant with the new client ID, and the
/// account's drive and mode are as before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_takes_the_new_registration_once_its_sign_in_reached_the_accounts_drive() {
    let f = signed_in(Duration::from_secs(10)).await;
    mock_new_registration(&f.server, "D1").await;
    let mode = f.svc.mode();

    let url = f.svc.set_app_registration(NEW_CLIENT_ID, " consumers ").await.unwrap();
    let parsed = url::Url::parse(&url).unwrap();
    assert_eq!(parsed.path(), "/consumers/oauth2/v2.0/authorize");
    assert!(parsed.query_pairs().any(|(k, v)| k == "client_id" && v == NEW_CLIENT_ID), "{url}");
    assert_eq!(registration_now(&f), (own_registration(), own_registration(), Some("RT1".into())), "nothing changes while it waits");
    assert_eq!(f.svc.state().get().state, SignInState::SignedIn);

    let browser = simulate_browser(&url, "code=new-code").await;
    assert_eq!(browser.status(), 200);
    assert!(browser.text().await.unwrap().contains("Signed in with the new app registration."));
    wait_for(f.svc.state(), |s| s.registration == new_registration()).await;
    assert_eq!(registration_now(&f), (new_registration(), new_registration(), Some("RT-NEW".into())));
    let config = config_now(&f);
    assert_eq!(config.accounts[0].drive_id.as_ref().map(|d| d.as_str().to_owned()), Some("d1".into()));
    assert_eq!(config.accounts[0].login_hint, "test@outlook.com");
    let s = f.svc.state().get();
    assert_eq!((s.state, s.mode, s.published_error()), (SignInState::SignedIn, mode, String::new()));

    f.svc.tokens().invalidate().await;
    assert_eq!(f.svc.tokens().access_token().await.unwrap(), "AT-NEW2", "the refresh goes to the new registration");
}

/// A change with a device code asks the new registration for the code at its own tenant, and
/// takes it once the sign-in with the code reached the account's drive; the registration the
/// account has already needs none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_with_a_device_code_takes_the_new_registration_once_its_sign_in_reached_the_accounts_drive() {
    let f = signed_in(Duration::from_secs(10)).await;
    mock_new_registration(&f.server, "D1").await;
    Mock::given(method("POST"))
        .and(path("/consumers/oauth2/v2.0/devicecode"))
        .and(body_string_contains(format!("client_id={NEW_CLIENT_ID}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "device_code": "DC-NEW", "user_code": "NEWCODE", "verification_uri": "https://microsoft.com/devicelogin",
            "expires_in": 900, "interval": 0
        })))
        .mount(&f.server)
        .await;
    Mock::given(method("POST"))
        .and(path(NEW_TOKEN_PATH))
        .and(body_string_contains(format!("client_id={NEW_CLIENT_ID}")))
        .and(body_string_contains("device_code=DC-NEW"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"token_type": "Bearer", "access_token": "AT-NEW", "expires_in": 3600, "refresh_token": "RT-NEW"}),
        ))
        .mount(&f.server)
        .await;

    let code = f.svc.set_app_registration_with_device_code(NEW_CLIENT_ID, "consumers").await.unwrap().expect("a sign-in");
    assert_eq!(code.code, "NEWCODE");
    wait_for(f.svc.state(), |s| s.registration == new_registration()).await;
    assert_eq!(registration_now(&f), (new_registration(), new_registration(), Some("RT-NEW".into())));
    assert_eq!(f.svc.state().get().published_error(), "");
    assert_eq!(f.svc.set_app_registration_with_device_code(NEW_CLIENT_ID, "consumers").await.unwrap(), None);
}

/// A cancel that comes while Microsoft is still asked for the device code of a change waits
/// for that start, and then ends the change: the account keeps its registration, though the
/// person signs in with the code.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancel_that_comes_while_a_device_code_is_asked_for_ends_the_change() {
    let f = signed_in(Duration::from_secs(10)).await;
    mock_new_registration(&f.server, "D1").await;
    Mock::given(method("POST"))
        .and(path("/consumers/oauth2/v2.0/devicecode"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({
                    "device_code": "DC-NEW", "user_code": "NEWCODE", "verification_uri": "https://microsoft.com/devicelogin",
                    "expires_in": 900, "interval": 0
                }))
                .set_delay(Duration::from_millis(500)),
        )
        .mount(&f.server)
        .await;
    Mock::given(method("POST"))
        .and(path(NEW_TOKEN_PATH))
        .and(body_string_contains("device_code=DC-NEW"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"token_type": "Bearer", "access_token": "AT-NEW", "expires_in": 3600, "refresh_token": "RT-NEW"}),
        ))
        .mount(&f.server)
        .await;

    let svc = std::sync::Arc::clone(&f.svc);
    let change = tokio::spawn(async move { svc.set_app_registration_with_device_code(NEW_CLIENT_ID, "consumers").await });
    tokio::time::sleep(Duration::from_millis(150)).await;
    f.svc.cancel_sign_in().await;
    assert!(change.await.unwrap().unwrap().is_some(), "the code was given");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(registration_now(&f), (own_registration(), own_registration(), Some("RT1".into())));
    assert_eq!(f.svc.state().get().state, SignInState::SignedIn);
}

/// A signed-out account is changed too, and signed in by the change.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_signs_a_signed_out_account_in() {
    let f = signed_in(Duration::from_secs(10)).await;
    mock_new_registration(&f.server, "D1").await;
    f.svc.sign_out().await.unwrap();
    assert_eq!(f.store.current(), None);

    let url = f.svc.set_app_registration(NEW_CLIENT_ID, "consumers").await.unwrap();
    assert_eq!(f.svc.state().get().state, SignInState::SignedOut, "a signed-out account stays signed out while it waits");
    simulate_browser(&url, "code=new-code").await;
    let s = wait_for(f.svc.state(), |s| s.state == SignInState::SignedIn).await;
    assert_eq!(s.registration, new_registration());
    assert_eq!(f.store.current().as_deref(), Some("RT-NEW"));
    wait_for(f.svc.state(), |s| s.email == "test@outlook.com").await;
}

/// A sign-in that reaches another drive is refused, with its sentence in `LastError` and in
/// the browser; `config.toml`, the stored token and the state keep the old registration, which
/// the account still refreshes with.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_that_reaches_another_drive_changes_nothing() {
    let f = signed_in(Duration::from_secs(10)).await;
    mock_new_registration(&f.server, "D2").await;
    let url = f.svc.set_app_registration(NEW_CLIENT_ID, "consumers").await.unwrap();
    let browser = simulate_browser(&url, "code=new-code").await;
    let said = "The browser signed in to a different OneDrive than test@outlook.com, so the app registration was not \
                changed. Another organization or another Microsoft account is a different OneDrive: add it as one more, \
                or remove this one and add that one.";
    assert!(browser.text().await.unwrap().contains(said), "the browser reads it too");
    let s = wait_for(f.svc.state(), |s| !s.published_error().is_empty()).await;
    assert_eq!(s.published_error(), said);
    assert_eq!(s.state, SignInState::SignedIn);
    assert_eq!(registration_now(&f), (own_registration(), own_registration(), Some("RT1".into())));

    f.svc.tokens().invalidate().await;
    assert_eq!(f.svc.tokens().access_token().await.unwrap(), "AT1", "the old registration still refreshes");
}

/// A cancel, a call for the registration the account has, a newer change, a code Microsoft
/// refuses and the timeout keep the old registration and leave the account as it was; a cancel
/// says nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_that_does_not_end_in_a_sign_in_keeps_the_old_registration() {
    let f = signed_in(Duration::from_secs(10)).await;
    mock_new_registration(&f.server, "D1").await;
    let unchanged = || (own_registration(), own_registration(), Some("RT1".to_owned()));

    let url = f.svc.set_app_registration(NEW_CLIENT_ID, "consumers").await.unwrap();
    assert!(url.contains("/consumers/"), "{url}");
    f.svc.cancel_sign_in().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(registration_now(&f), unchanged());
    assert_eq!((f.svc.state().get().state, f.svc.state().get().published_error()), (SignInState::SignedIn, String::new()));

    let given_up = f.svc.set_app_registration(NEW_CLIENT_ID, "consumers").await.unwrap();
    assert_eq!(f.svc.set_app_registration(CLIENT_ID, "").await.unwrap(), "", "the registration it has");
    // The browser of the change given up answers: its listener is gone, or its answer is not taken.
    let query: std::collections::HashMap<String, String> = url::Url::parse(&given_up).unwrap().query_pairs().into_owned().collect();
    let redirect = query["redirect_uri"].replace("localhost", "127.0.0.1");
    let _ = reqwest::get(format!("{redirect}/?code=new-code&state={}", query["state"])).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(registration_now(&f), unchanged());

    let first = f.svc.set_app_registration(NEW_CLIENT_ID, "consumers").await.unwrap();
    let newer = f.svc.set_app_registration(NEW_CLIENT_ID, "consumers").await.unwrap();
    assert_ne!(first, newer);
    let browser = simulate_browser(&newer, "code=bad-code").await;
    assert!(browser.text().await.unwrap().contains("Sign-in failed: invalid_grant: bad code"));
    let s = wait_for(f.svc.state(), |s| !s.published_error().is_empty()).await;
    assert!(s.published_error().starts_with("Sign-in failed: invalid_grant: bad code"), "{}", s.published_error());
    assert!(s.published_error().ends_with("The app registration was not changed."), "{}", s.published_error());
    assert_eq!(registration_now(&f), unchanged());

    let slow = signed_in(Duration::from_millis(300)).await;
    slow.svc.set_app_registration(NEW_CLIENT_ID, "consumers").await.unwrap();
    let s = wait_for(slow.svc.state(), |s| !s.published_error().is_empty()).await;
    assert!(s.published_error().starts_with("Timed out waiting for the browser"), "{}", s.published_error());
    assert!(s.published_error().ends_with("The app registration was not changed."), "{}", s.published_error());
    assert_eq!(registration_now(&slow), unchanged());
}

/// A secret store that does not take the new refresh token: `config.toml` is written back, and the
/// account keeps its registration and its token.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_store_that_refuses_the_token_writes_config_back() {
    let f = signed_in(Duration::from_secs(10)).await;
    mock_new_registration(&f.server, "D1").await;
    let url = f.svc.set_app_registration(NEW_CLIENT_ID, "consumers").await.unwrap();
    f.store.set_locked(true);
    simulate_browser(&url, "code=new-code").await;
    let s = wait_for(f.svc.state(), |s| !s.published_error().is_empty()).await;
    assert_eq!(s.published_error(), "secret storage is locked. The app registration was not changed.");
    f.store.set_locked(false);
    assert_eq!(registration_now(&f), (own_registration(), own_registration(), Some("RT1".into())));
    assert_eq!(s.state, SignInState::SignedIn);
}

/// Two empty strings take the account back to konedrive's registration: both keys leave its
/// entry. The registration it has already answers no sign-in and changes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_empty_strings_go_back_to_konedrives_registration() {
    let f = signed_in(Duration::from_secs(10)).await;
    assert_eq!(f.svc.set_app_registration(&format!(" {CLIENT_ID} "), "common").await.unwrap(), "", "on it already");

    let url = f.svc.set_app_registration("", "").await.unwrap();
    assert!(url.contains(&format!("client_id={DEFAULT_CLIENT_ID}")) && url.contains("/common/oauth2/v2.0/authorize"), "{url}");
    simulate_browser(&url, "code=good-code").await;
    wait_for(f.svc.state(), |s| s.registration == AppRegistration::KOneDrive).await;
    let written = std::fs::read_to_string(Paths::in_dir(f.dir.path()).config_file).unwrap();
    assert!(!written.contains("client_id") && !written.contains("tenant"), "{written}");
}

/// A read-write account's change asks to change files, pinned to its email, and stays
/// read-write when the new registration grants that.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_write_accounts_change_asks_for_read_write_pinned_to_its_email() {
    let f = signed_in(Duration::from_secs(10)).await;
    let config = ConfigStore::open(&Paths::in_dir(f.dir.path()));
    config
        .update_account(f.svc.id(), |account| {
            account.mode = Mode::ReadWrite;
            Ok::<_, konedrived::config::ConfigError>(())
        })
        .unwrap();
    mock_new_registration(&f.server, "D1").await;
    Mock::given(method("POST"))
        .and(path(NEW_TOKEN_PATH))
        .and(body_string_contains("code=read-write-code"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "token_type": "Bearer", "access_token": "AT-NEW", "expires_in": 3600, "refresh_token": "RT-NEW",
            "scope": "Files.ReadWrite User.Read"
        })))
        .mount(&f.server)
        .await;
    let url = f.svc.set_app_registration(NEW_CLIENT_ID, "consumers").await.unwrap();
    let parsed = url::Url::parse(&url).unwrap();
    let query: std::collections::HashMap<String, String> = parsed.query_pairs().into_owned().collect();
    assert_eq!(query["scope"], "Files.ReadWrite User.Read offline_access");
    assert_eq!((query["prompt"].as_str(), query["login_hint"].as_str()), ("login", "test@outlook.com"));

    simulate_browser(&url, "code=read-write-code").await;
    let s = wait_for(f.svc.state(), |s| s.registration == new_registration()).await;
    assert_eq!(s.mode, Mode::ReadWrite);
    f.svc.tokens().invalidate().await;
    assert_eq!(f.svc.tokens().access_token().await.unwrap(), "AT-NEW2");
    let refreshes = token_requests(&f.server, NEW_TOKEN_PATH, "refresh_token=RT-NEW").await;
    assert!(refreshes.last().is_some_and(|body| body.contains("Files.ReadWrite")), "the refresh asks to change files: {refreshes:?}");
}

/// Two accounts on different registrations: each refreshes, and signs in, with its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_account_refreshes_and_signs_in_with_its_own_registration() {
    let server = MockServer::start().await;
    mock_microsoft(&server).await;
    mock_new_registration(&server, "D2").await;
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    let config = std::sync::Arc::new(ConfigStore::open(&paths));
    let account = |label: &str, registration: AppRegistration, token: &str| {
        let id = config.add_account(label).unwrap().id;
        give_registration(&config, &id, &registration);
        konedrived::account::AccountService::new(
            std::sync::Arc::clone(&config),
            &id,
            paths.account(&id).unwrap(),
            endpoints(&server),
            std::sync::Arc::new(konedrive_oauth::secret::RefreshTokenMemoryStore::with_token(token)),
            Duration::from_secs(10),
            &konedrive_proxy::http_client::HttpClient::direct(),
        )
    };
    let first = account("First", own_registration(), "RT0");
    let second = account("Second", new_registration(), "RT-NEW");
    assert_eq!(first.tokens().access_token().await.unwrap(), "AT1");
    let refreshes = token_requests(&server, "/common/oauth2/v2.0/token", "refresh_token=RT0").await;
    assert!(refreshes.iter().all(|body| body.contains(&format!("client_id={CLIENT_ID}"))) && !refreshes.is_empty(), "{refreshes:?}");
    assert_eq!(second.tokens().access_token().await.unwrap(), "AT-NEW2");

    let url = url::Url::parse(&second.begin_sign_in().await.unwrap()).unwrap();
    assert_eq!(url.path(), "/consumers/oauth2/v2.0/authorize");
    assert!(url.query_pairs().any(|(k, v)| k == "client_id" && v == NEW_CLIENT_ID), "{url}");
    second.cancel_sign_in().await;
}

/// A daemon started on a file with the top-level `client_id` of before gives it to its
/// accounts, and `Account.ClientId` says so; the key leaves the file. konedrive's own client ID
/// written out there, as a file of before may hold it, is konedrive's registration: no account
/// takes it, and it leaves the file too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_daemon_gives_the_top_level_client_id_to_its_accounts() {
    for (key, taken) in [(CLIENT_ID, CLIENT_ID), (DEFAULT_CLIENT_ID, "")] {
        let bus = konedrive_dbus::testing::TestBus::start();
        let server = MockServer::start().await;
        let dir = tempfile::tempdir().unwrap();
        let config_file = Paths::in_dir(dir.path()).config_file;
        std::fs::write(
            &config_file,
            format!("config_version = 2\nclient_id = \"{key}\"\n\n[[accounts]]\nid = \"3f9a1c0e5b7d\"\nlabel = \"Personal\"\n"),
        )
        .unwrap();
        let secret_store = std::sync::Arc::new(konedrived::account::testing::SecretMemoryStore::default());
        let _daemon = start_daemon(&bus, dir.path(), endpoints(&server), secret_store, Duration::from_secs(5)).await;
        let client = bus.connect().await;
        let proxy = konedrive_dbus::accounts::AccountProxy::new(&client, "/org/konedrive/Accounts/3f9a1c0e5b7d").await.unwrap();
        assert_eq!((proxy.client_id().await.unwrap(), proxy.tenant().await.unwrap()), (taken.to_owned(), String::new()), "{key}");
        let written = std::fs::read_to_string(&config_file).unwrap();
        assert!(!written.split("[[accounts]]").next().unwrap().contains("client_id"), "{written}");
        assert_eq!(written.contains(&format!("client_id = \"{key}\"")), !taken.is_empty(), "{written}");
    }
}
