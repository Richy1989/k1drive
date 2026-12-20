use std::time::Duration;

use futures_util::FutureExt;
use k1drive_proxy::http_client::HttpClient;

use serde_json::json;
use url::Url;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;
use crate::oauth_client::{AuthorizationParameters, OAuthEndpoints};
use crate::secret::RefreshTokenMemoryStore;

/// A service's scopes as OneDrive's are: `Files.Read` for a read-only account, and a scope that
/// names a write is no read-only one.
static SCOPES: AccessScopes = AccessScopes {
    read_only: "Files.Read User.Read offline_access",
    read_write: "Files.ReadWrite User.Read offline_access",
    grants_writes: |scope| scope.split_whitespace().any(|p| p.eq_ignore_ascii_case("Files.ReadWrite")),
    is_read_only: |scope| !scope.to_ascii_lowercase().contains("write"),
    all_files: None,
};

/// A service's endpoints under `base`, as Microsoft's are under a tenant's authority.
fn endpoints_under(base: Url) -> OAuthEndpoints {
    OAuthEndpoints {
        issuer: "Microsoft",
        authorization: base.join("authorize").unwrap(),
        token: base.join("token").unwrap(),
        device_authorization: Some(base.join("devicecode").unwrap()),
        parameters: AuthorizationParameters { every: &[], picker: &[], pinned: &[] }, refresh_names_scope: true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SignInState {
    SignedOut,
    SignedIn,
}

#[derive(Debug, Clone)]
struct AccountSnapshot {
    state: SignInState,
    last_error: String,
}

/// The account's state as a refresh changes it: what the daemon's `StateHandle` does with a
/// [`RefreshReport`].
#[derive(Clone)]
struct StateHandle(Arc<std::sync::Mutex<AccountSnapshot>>);

impl StateHandle {
    fn get(&self) -> AccountSnapshot {
        self.0.lock().unwrap().clone()
    }
}

impl RefreshReport for StateHandle {
    fn failed(&self, message: &str) {
        self.0.lock().unwrap().last_error = message.to_owned();
    }

    fn signed_out(&self, message: &str) {
        *self.0.lock().unwrap() = AccountSnapshot { state: SignInState::SignedOut, last_error: message.to_owned() };
    }
}

fn manager(server: &MockServer, store: Arc<RefreshTokenMemoryStore>) -> (TokenManager, StateHandle) {
    let state = StateHandle(Arc::new(std::sync::Mutex::new(AccountSnapshot { state: SignInState::SignedIn, last_error: String::new() })));
    let tokens = TokenManager::new(store, state.clone(), &SCOPES);
    tokens.set_oauth(Some(client(server, "common", "cid")));
    (tokens, state)
}

/// The client of the app registration `client_id`, signing in at `tenant` on `server`.
fn client(server: &MockServer, tenant: &str, client_id: &str) -> OAuthClient {
    let base = Url::parse(&format!("{}/{tenant}/oauth2/v2.0/", server.uri())).unwrap();
    OAuthClient::new(HttpClient::direct(), endpoints_under(base), client_id.into(), SCOPES.read_only)
}

fn response(access: &str, expires_in: u64) -> TokenResponse {
    TokenResponse { access_token: access.into(), expires_in, refresh_token: None, scope: None }
}

/// The client secret of the account's app registration is read from the store at each
/// refresh and sent with it; the client installed keeps none.
#[tokio::test]
async fn a_refresh_sends_the_client_secret_the_store_keeps() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/common/oauth2/v2.0/token"))
        .and(body_string_contains("client_secret=S1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "access_token": "AT", "expires_in": 3600 })))
        .expect(1)
        .mount(&server)
        .await;
    let store = Arc::new(RefreshTokenMemoryStore::with_token("RT0"));
    store.store_client_secret("S1").await.unwrap();
    let (tokens, _) = manager(&server, store);
    assert_eq!(tokens.access_token().await.unwrap(), "AT");
}

/// A change of the app registration stores the new client secret with the new refresh token,
/// and installs the client without it; a store that does not take the token gets the secret
/// before back.
#[tokio::test]
async fn a_change_of_registration_stores_its_secret_and_takes_it_back_when_the_token_is_not_stored() {
    let server = MockServer::start().await;
    let store = Arc::new(RefreshTokenMemoryStore::with_token("RT0"));
    store.store_client_secret("OLD").await.unwrap();
    let (tokens, _) = manager(&server, Arc::clone(&store));
    let changed = client(&server, "common", "cid2").with_client_secret("NEW".into());
    tokens.replace_client(changed, "RT1", &response("AT", 3600), || Ok::<_, SecretError>(()), |_| {}).await.unwrap();
    assert_eq!((store.current().as_deref(), store.current_client_secret().as_deref()), (Some("RT1"), Some("NEW")));
    assert_eq!(tokens.oauth.lock().unwrap().clone().unwrap().take_client_secret().0, None);

    store.refuse_token_stores();
    let undone = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let again = client(&server, "common", "cid3").with_client_secret("THIRD".into());
    let result = tokens.replace_client(again, "RT2", &response("AT2", 3600), || Ok::<_, SecretError>(()), |_| undone.store(true, std::sync::atomic::Ordering::SeqCst)).await;
    assert!(result.is_err());
    assert!(undone.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!((store.current().as_deref(), store.current_client_secret().as_deref()), (Some("RT1"), Some("NEW")));
}

/// Every refresh asks for the installed client's scope, and what it grants is told to
/// the hook — the scope the response names, or what was asked when it names none.
#[tokio::test]
async fn a_refresh_asks_for_the_installed_scope_and_reports_the_grant() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/common/oauth2/v2.0/token"))
        .and(body_string_contains("scope=Files.ReadWrite+User.Read"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "AT-RW", "expires_in": 3600, "scope": "https://graph.microsoft.com/Files.ReadWrite User.Read"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let (tokens, _) = manager(&server, Arc::new(RefreshTokenMemoryStore::with_token("RT0")));
    let oauth = tokens.oauth.lock().unwrap().clone().unwrap();
    tokens.set_oauth(Some(oauth.with_scope(SCOPES.read_write)));
    let granted = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&granted);
    tokens.set_on_granted(Arc::new(move |asked: &'static str, scope: &str| {
        seen.lock().unwrap().push((asked, scope.to_owned()))
    }));
    let (token, scope) = tokens.access_token_and_scope().await.unwrap();
    assert_eq!(token, "AT-RW");
    assert_eq!(scope, "https://graph.microsoft.com/Files.ReadWrite User.Read");
    assert_eq!(*granted.lock().unwrap(), vec![(SCOPES.read_write, scope)]);
}

/// While a switch commits, no token can be refreshed — the refresh lock is held — and
/// the new token is cached only once the commit went through.
#[tokio::test]
async fn no_refresh_starts_during_a_commit_and_it_seeds_only_when_it_succeeds() {
    let server = MockServer::start().await;
    mock_refresh(&server, 200, rotated(), 0).await;
    let (tokens, _) = manager(&server, Arc::new(RefreshTokenMemoryStore::with_token("RT0")));
    tokens.seed(&response("AT-OLD", 3600)).await;
    let refused: Result<(), &str> = tokens.commit_as(&scoped("AT-NEW", "Files.ReadWrite"), SCOPES.read_only, || Err("refused")).await;
    assert!(refused.is_err());
    assert_eq!(tokens.access_token().await.unwrap(), "AT-OLD", "a failed commit caches nothing");
    let held = tokens
        .commit_as(&scoped("AT-NEW", "Files.ReadWrite"), SCOPES.read_only, || {
            Ok::<_, ()>(tokens.refreshing.try_lock().is_err())
        })
        .await
        .unwrap();
    assert!(held, "the refresh lock is held while the commit runs");
    assert_eq!(tokens.access_token().await.unwrap(), "AT-NEW");
}

/// A token asked for with `Files.ReadWrite` is not used once the account asks
/// for `Files.Read` only, however long it has left: the next call refreshes down.
#[tokio::test]
async fn a_token_asked_for_under_another_scope_is_refreshed_down() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/common/oauth2/v2.0/token"))
        .and(body_string_contains("scope=Files.Read+User.Read"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"access_token": "AT-RO", "expires_in": 3600})))
        .expect(1)
        .mount(&server)
        .await;
    let (tokens, _) = manager(&server, Arc::new(RefreshTokenMemoryStore::with_token("RT0")));
    tokens.seed_as(&response("AT-RW", 3600), SCOPES.read_write).await;
    assert_eq!(tokens.access_token().await.unwrap(), "AT-RO");
    assert_eq!(tokens.access_token().await.unwrap(), "AT-RO", "cached from then on");
}

/// `TokenExport`'s token (`docs/design/desktop.md` §2.5; `docs/developing.md`, "Exporting an
/// access token"): a token that can write is never handed out. A
/// read-write account's comes from a refresh that asks for `Files.Read` only, and the
/// account's own token stays cached as it was; a read-only token is handed out as is.
#[tokio::test]
async fn the_read_only_token_is_a_subset_refresh_when_the_account_can_write() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/common/oauth2/v2.0/token"))
        .and(body_string_contains("scope=Files.Read+User.Read"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "AT-RO", "expires_in": 3600, "refresh_token": "RT1", "scope": "Files.Read User.Read"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let store = Arc::new(RefreshTokenMemoryStore::with_token("RT0"));
    let (tokens, _) = read_write_manager(&server, store.clone());
    tokens.seed(&scoped("AT-RW", "Files.ReadWrite User.Read")).await;
    assert_eq!(tokens.read_only_token().await.unwrap(), "AT-RO");
    assert_eq!(store.current().as_deref(), Some("RT1"), "the rotated refresh token is kept");
    assert_eq!(tokens.access_token().await.unwrap(), "AT-RW", "the account's own token is untouched");

    tokens.seed(&scoped("AT-READ", "Files.Read User.Read")).await;
    assert_eq!(tokens.read_only_token().await.unwrap(), "AT-READ", "no refresh for a read-only token");
}

/// Microsoft answering the subset refresh with a token that can write: refused.
#[tokio::test]
async fn a_read_only_token_that_can_write_is_refused() {
    let server = MockServer::start().await;
    mock_refresh(&server, 200, json!({"access_token": "AT-RW2", "expires_in": 3600, "scope": "Files.ReadWrite"}), 1).await;
    let (tokens, _) = read_write_manager(&server, Arc::new(RefreshTokenMemoryStore::with_token("RT0")));
    tokens.seed(&scoped("AT-RW", "Files.ReadWrite User.Read")).await;
    assert!(matches!(tokens.read_only_token().await, Err(AuthError::Transient(_))));
}

fn scoped(access: &str, scope: &str) -> TokenResponse {
    TokenResponse { scope: Some(scope.into()), ..response(access, 3600) }
}

/// [`manager`], refreshing for a read-write account.
fn read_write_manager(server: &MockServer, store: Arc<RefreshTokenMemoryStore>) -> (TokenManager, StateHandle) {
    let (tokens, state) = manager(server, store);
    let oauth = tokens.oauth.lock().unwrap().clone().unwrap();
    tokens.set_oauth(Some(oauth.with_scope(SCOPES.read_write)));
    (tokens, state)
}

async fn mock_refresh(server: &MockServer, status: u16, body: serde_json::Value, expect: u64) {
    Mock::given(method("POST"))
        .and(path("/common/oauth2/v2.0/token"))
        .and(body_string_contains("grant_type=refresh_token"))
        .respond_with(ResponseTemplate::new(status).set_body_json(body).set_delay(Duration::from_millis(100)))
        .expect(expect)
        .mount(server)
        .await;
}

fn rotated() -> serde_json::Value {
    json!({"token_type": "Bearer", "access_token": "AT1", "expires_in": 3600, "refresh_token": "RT1"})
}

#[tokio::test]
async fn fresh_cached_token_needs_no_request() {
    let server = MockServer::start().await;
    mock_refresh(&server, 200, rotated(), 0).await;
    let (tokens, _) = manager(&server, Arc::new(RefreshTokenMemoryStore::with_token("RT0")));
    tokens.seed(&response("AT0", 3600)).await;
    assert_eq!(tokens.access_token().await.unwrap(), "AT0");
}

#[tokio::test]
async fn near_expiry_refreshes_and_stores_the_rotated_token() {
    let server = MockServer::start().await;
    mock_refresh(&server, 200, rotated(), 1).await;
    let store = Arc::new(RefreshTokenMemoryStore::with_token("RT0"));
    let (tokens, _) = manager(&server, store.clone());
    tokens.seed(&response("AT0", 60)).await;
    assert_eq!(tokens.access_token().await.unwrap(), "AT1");
    assert_eq!(store.current().as_deref(), Some("RT1"));
}

#[tokio::test]
async fn concurrent_callers_share_one_refresh() {
    let server = MockServer::start().await;
    mock_refresh(&server, 200, rotated(), 1).await;
    let (tokens, _) = manager(&server, Arc::new(RefreshTokenMemoryStore::with_token("RT0")));
    let tokens = Arc::new(tokens);
    let calls: Vec<_> = (0..10)
        .map(|_| {
            let tokens = tokens.clone();
            tokio::spawn(async move { tokens.access_token().await })
        })
        .collect();
    for call in calls {
        assert_eq!(call.await.unwrap().unwrap(), "AT1");
    }
}

#[tokio::test]
async fn a_late_rejection_of_a_renewed_token_keeps_the_new_one() {
    let server = MockServer::start().await;
    mock_refresh(&server, 200, rotated(), 1).await;
    let (tokens, _) = manager(&server, Arc::new(RefreshTokenMemoryStore::with_token("RT0")));
    tokens.seed(&response("AT0", 3600)).await;
    tokens.reject("AT0").await;
    assert_eq!(tokens.access_token().await.unwrap(), "AT1", "the rejected token is renewed");
    tokens.reject("AT0").await;
    assert_eq!(tokens.access_token().await.unwrap(), "AT1", "a second answer to the old token renews nothing");
}

#[tokio::test]
async fn invalid_grant_signs_out() {
    let server = MockServer::start().await;
    mock_refresh(&server, 400, json!({"error": "invalid_grant", "error_description": "expired"}), 1).await;
    let store = Arc::new(RefreshTokenMemoryStore::with_token("RT0"));
    let (tokens, state) = manager(&server, store.clone());
    assert_eq!(tokens.access_token().await, Err(AuthError::SignedOut));
    assert_eq!(store.current(), None);
    let s = state.get();
    assert_eq!(s.state, SignInState::SignedOut);
    assert_eq!(s.last_error, SESSION_EXPIRED);
}

/// A token endpoint that does not answer: told apart from a server error, and the session kept.
#[tokio::test]
async fn a_token_endpoint_that_does_not_answer_is_unreachable_and_keeps_the_session() {
    let state = StateHandle(Arc::new(std::sync::Mutex::new(AccountSnapshot { state: SignInState::SignedIn, last_error: String::new() })));
    let store = Arc::new(RefreshTokenMemoryStore::with_token("RT0"));
    let tokens = TokenManager::new(store.clone(), state.clone(), &SCOPES);
    let nobody = Url::parse("http://127.0.0.1:9/common/oauth2/v2.0/").unwrap();
    tokens.set_oauth(Some(OAuthClient::new(HttpClient::direct(), endpoints_under(nobody), "cid".into(), SCOPES.read_only)));
    assert!(matches!(tokens.access_token().await, Err(AuthError::Unreachable(_))));
    assert_eq!(store.current().as_deref(), Some("RT0"));
    assert_eq!(state.get().state, SignInState::SignedIn);
}

#[tokio::test]
async fn server_errors_are_transient_and_keep_the_session() {
    let server = MockServer::start().await;
    mock_refresh(&server, 503, json!({}), 1).await;
    let store = Arc::new(RefreshTokenMemoryStore::with_token("RT0"));
    let (tokens, state) = manager(&server, store.clone());
    assert!(matches!(tokens.access_token().await, Err(AuthError::Transient(_))));
    assert_eq!(store.current().as_deref(), Some("RT0"));
    assert_eq!(state.get().state, SignInState::SignedIn);
}

#[tokio::test]
async fn locked_store_is_reported() {
    let server = MockServer::start().await;
    mock_refresh(&server, 200, rotated(), 0).await;
    let store = Arc::new(RefreshTokenMemoryStore::with_token("RT0"));
    store.set_locked(true);
    let (tokens, state) = manager(&server, store);
    assert_eq!(tokens.access_token().await, Err(AuthError::Locked));
    assert_eq!(state.get().last_error, STORE_LOCKED);
    assert_eq!(state.get().state, SignInState::SignedIn);
}

#[tokio::test]
async fn no_stored_token_means_signed_out() {
    let server = MockServer::start().await;
    mock_refresh(&server, 200, rotated(), 0).await;
    let (tokens, _) = manager(&server, Arc::new(RefreshTokenMemoryStore::default()));
    assert_eq!(tokens.access_token().await, Err(AuthError::SignedOut));
}

#[tokio::test]
async fn forget_deletes_the_secret_and_the_cache() {
    let server = MockServer::start().await;
    mock_refresh(&server, 200, rotated(), 0).await;
    let store = Arc::new(RefreshTokenMemoryStore::with_token("RT0"));
    let (tokens, _) = manager(&server, store.clone());
    tokens.seed(&response("AT0", 3600)).await;
    tokens.forget().await.unwrap();
    assert_eq!(store.current(), None);
    assert_eq!(tokens.access_token().await, Err(AuthError::SignedOut));
}

#[tokio::test]
async fn forget_cached_keeps_the_secret_and_drops_the_cache() {
    let server = MockServer::start().await;
    mock_refresh(&server, 200, rotated(), 1).await;
    let store = Arc::new(RefreshTokenMemoryStore::with_token("RT0"));
    let (tokens, _) = manager(&server, store.clone());
    tokens.seed(&response("AT0", 3600)).await;
    let held = tokens.forget_cached().await;
    assert_eq!(store.current().as_deref(), Some("RT0"), "the stored token stays");
    let waiting = tokio::time::timeout(Duration::from_millis(50), tokens.access_token()).await;
    assert!(waiting.is_err(), "no refresh while the lock is held: {waiting:?}");
    drop(held);
    assert_eq!(tokens.access_token().await.unwrap(), "AT1", "the cached one is gone: a refresh is asked");
}

#[tokio::test]
async fn forget_waits_for_an_in_flight_refresh_to_commit_first() {
    let server = MockServer::start().await;
    mock_refresh(&server, 200, rotated(), 1).await;
    let store = Arc::new(RefreshTokenMemoryStore::with_token("RT0"));
    let (tokens, _) = manager(&server, store.clone());
    tokens.seed(&response("AT0", 60)).await;
    let tokens = Arc::new(tokens);

    let refreshing = tokens.clone();
    let refresh = tokio::spawn(async move { refreshing.access_token().await });
    // Give the refresh a chance to take the refresh lock and start its (100ms-delayed)
    // request before `forget` tries to take the same lock.
    tokio::time::sleep(Duration::from_millis(20)).await;
    tokens.forget().await.unwrap();

    // Whichever order the two actually ran in, the rotated token from the refresh
    // must never survive a `forget` that raced with it.
    let _ = refresh.await.unwrap();
    assert_eq!(store.current(), None);
}

fn read_only_refresh(delay: Duration) -> Mock {
    Mock::given(method("POST"))
        .and(path("/common/oauth2/v2.0/token"))
        .and(body_string_contains("scope=Files.Read+User.Read"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"access_token": "AT-RO", "expires_in": 3600, "scope": "Files.Read User.Read"}))
                .set_delay(delay),
        )
}

/// While a read-write account's read-only token is fetched, the account's own
/// cached token is still handed out: Graph calls do not wait for that request.
/// The token comes at the first poll, with the read-only refresh still under
/// way; the two seconds are only how long that refresh is sure to last.
#[tokio::test]
async fn the_accounts_own_token_does_not_wait_for_a_read_only_refresh() {
    let server = MockServer::start().await;
    read_only_refresh(Duration::from_secs(2)).mount(&server).await;
    let (tokens, _) = read_write_manager(&server, Arc::new(RefreshTokenMemoryStore::with_token("RT0")));
    let tokens = Arc::new(tokens);
    tokens.seed(&scoped("AT-RW", "Files.ReadWrite User.Read")).await;
    let export = tokio::spawn({
        let tokens = tokens.clone();
        async move { tokens.read_only_token().await }
    });
    // The refresh is under way, and answers in two seconds.
    while server.received_requests().await.unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let own = tokens.access_token().now_or_never();
    assert!(!export.is_finished(), "the read-only refresh ended before the account's token was asked for");
    assert_eq!(own.expect("the account's cached token waits for the read-only refresh").unwrap(), "AT-RW");
    assert_eq!(export.await.unwrap().unwrap(), "AT-RO");
}

/// The kept read-only token goes with the account's own: a rejected token, a sign-in and a
/// sign-out each drop it, and the account's own token is never it.
#[tokio::test]
async fn the_kept_read_only_token_is_dropped_with_the_accounts_own() {
    let server = MockServer::start().await;
    read_only_refresh(Duration::ZERO).mount(&server).await;
    let (tokens, _) = read_write_manager(&server, Arc::new(RefreshTokenMemoryStore::with_token("RT0")));
    let requests = || async { server.received_requests().await.unwrap().len() };

    tokens.seed(&scoped("AT-RW", "Files.ReadWrite User.Read")).await;
    assert_eq!(tokens.read_only_token().await.unwrap(), "AT-RO");
    assert_eq!(tokens.access_token().await.unwrap(), "AT-RW", "never the read-only one");
    assert_eq!(requests().await, 1);

    // A sign-in, seeded or committed.
    tokens.seed(&scoped("AT-RW2", "Files.ReadWrite User.Read")).await;
    assert_eq!(tokens.read_only_token().await.unwrap(), "AT-RO");
    assert_eq!(requests().await, 2);
    let committed = scoped("AT-RW3", "Files.ReadWrite User.Read");
    tokens.commit_as(&committed, SCOPES.read_write, || Ok::<_, ()>(())).await.unwrap();
    assert_eq!(tokens.read_only_token().await.unwrap(), "AT-RO");
    assert_eq!(requests().await, 3);

    // A rejected token.
    tokens.invalidate().await;
    assert_eq!(tokens.read_only_token().await.unwrap(), "AT-RO");
    assert_eq!(requests().await, 4);

    // A sign-out: nothing is kept, and nothing can be fetched.
    tokens.forget().await.unwrap();
    assert_eq!(tokens.read_only_token().await, Err(AuthError::SignedOut));
    assert_eq!(requests().await, 4);
}

/// An `invalid_grant` on a refresh of the account's own token drops the kept read-only
/// token with it: the account is signed out, and nothing is handed out.
#[tokio::test]
async fn an_invalid_grant_drops_the_kept_read_only_token() {
    let server = MockServer::start().await;
    read_only_refresh(Duration::ZERO).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/common/oauth2/v2.0/token"))
        .and(body_string_contains("Files.ReadWrite"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "invalid_grant", "error_description": "expired"})))
        .mount(&server)
        .await;
    let store = Arc::new(RefreshTokenMemoryStore::with_token("RT0"));
    let (tokens, _) = read_write_manager(&server, store.clone());
    // The account's own token is about to expire; the read-only one is fresh.
    tokens.seed(&TokenResponse { scope: Some("Files.ReadWrite User.Read".into()), ..response("AT-RW", 60) }).await;
    assert_eq!(tokens.read_only_token().await.unwrap(), "AT-RO");
    assert_eq!(tokens.read_only_token().await.unwrap(), "AT-RO", "kept");

    assert_eq!(tokens.access_token().await, Err(AuthError::SignedOut));
    assert_eq!(store.current(), None);
    assert_eq!(tokens.read_only_token().await, Err(AuthError::SignedOut), "the kept token went with the sign-out");
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

/// A change of app registration: the caller's write, the new refresh token stored, and the
/// new client and its token in use, so the next refresh goes to the new tenant with the new
/// client ID. A store the secret store refuses runs the caller's undo, and the old client and its
/// token stay.
#[tokio::test]
async fn replace_client_installs_the_new_registration_only_once_its_token_is_stored() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/consumers/oauth2/v2.0/token"))
        .and(body_string_contains("client_id=new-cid"))
        .and(body_string_contains("refresh_token=RT-NEW"))
        .respond_with(ResponseTemplate::new(200).set_body_json(rotated()))
        .expect(1)
        .mount(&server)
        .await;
    let store = Arc::new(RefreshTokenMemoryStore::with_token("RT0"));
    let (tokens, _) = manager(&server, store.clone());
    tokens.seed(&response("AT-OLD", 3600)).await;

    store.set_locked(true);
    let undone = std::sync::atomic::AtomicBool::new(false);
    let refused: Result<&str, SecretError> = tokens
        .replace_client(client(&server, "consumers", "new-cid"), "RT-NEW", &response("AT-NEW", 3600), || Ok("written"), |written| {
            assert_eq!(*written, "written");
            undone.store(true, std::sync::atomic::Ordering::SeqCst);
        })
        .await;
    assert!(matches!(refused, Err(SecretError::Locked)), "{refused:?}");
    assert!(undone.load(std::sync::atomic::Ordering::SeqCst), "the caller's write is taken back");
    assert_eq!(tokens.access_token().await.unwrap(), "AT-OLD");
    assert_eq!(tokens.oauth.lock().unwrap().as_ref().unwrap().scope(), SCOPES.read_only);

    store.set_locked(false);
    let refused_write: Result<(), SecretError> = tokens
        .replace_client(client(&server, "consumers", "new-cid"), "RT-NEW", &response("AT-NEW", 3600), || Err(SecretError::Other("no".into())), |_| {})
        .await;
    assert!(refused_write.is_err());
    assert_eq!(store.current().as_deref(), Some("RT0"), "a write that failed stores nothing");

    let replaced: Result<(), SecretError> = tokens
        .replace_client(client(&server, "consumers", "new-cid"), "RT-NEW", &response("AT-NEW", 1), || Ok(()), |_| {})
        .await;
    assert!(replaced.is_ok());
    assert_eq!(store.current().as_deref(), Some("RT-NEW"));
    // The new token is not fresh: the refresh goes to the new registration's endpoint.
    assert_eq!(tokens.access_token().await.unwrap(), "AT1");
}

/// A change of the mode changes what the installed client asks for, and nothing else.
#[tokio::test]
async fn set_scope_keeps_the_client() {
    let server = MockServer::start().await;
    let (tokens, _) = manager(&server, Arc::new(RefreshTokenMemoryStore::with_token("RT0")));
    tokens.set_oauth(Some(client(&server, "consumers", "cid")));
    tokens.set_scope(SCOPES.read_write);
    let oauth = tokens.oauth.lock().unwrap().clone().unwrap();
    assert_eq!(oauth.scope(), SCOPES.read_write);
    let pkce = crate::pkce::Pkce::from_verifier("v".into());
    assert!(oauth.authorize_url("http://localhost:1", &pkce, "s").path().starts_with("/consumers/"));
}

/// A password that stays the same is handed out as it is kept, whatever is asked for, and no
/// token endpoint is asked: the server here answers nothing.
#[tokio::test]
async fn a_password_is_handed_out_with_no_request() {
    let server = MockServer::start().await;
    let store = Arc::new(RefreshTokenMemoryStore::default());
    store.store("ann:secret").await.unwrap();
    let (tokens, state) = manager(&server, store.clone());
    let tokens = tokens.of_password();
    assert_eq!(tokens.access_token_and_scope().await.unwrap(), ("ann:secret".into(), SCOPES.read_only.into()));
    tokens.set_scope(SCOPES.read_write);
    assert_eq!(tokens.access_token_and_scope().await.unwrap(), ("ann:secret".into(), SCOPES.read_write.into()));
    assert!(server.received_requests().await.unwrap().is_empty());
    assert_eq!(state.get().state, SignInState::SignedIn);
}

/// A refused password is deleted and the account signed out, so that it is not sent again; one a
/// new sign-in stored meanwhile stays.
#[tokio::test]
async fn a_refused_password_signs_the_account_out() {
    let server = MockServer::start().await;
    let store = Arc::new(RefreshTokenMemoryStore::default());
    store.store("ann:new").await.unwrap();
    let (tokens, state) = manager(&server, store.clone());
    let tokens = tokens.of_password();
    assert_eq!(tokens.access_token().await.unwrap(), "ann:new");
    tokens.reject("ann:old").await;
    assert_eq!(tokens.access_token().await.unwrap(), "ann:new");
    assert_eq!(state.get().state, SignInState::SignedIn);

    tokens.reject("ann:new").await;
    assert_eq!(store.load().await.unwrap(), None);
    assert_eq!((state.get().state, state.get().last_error.as_str()), (SignInState::SignedOut, SESSION_EXPIRED));
    assert_eq!(tokens.access_token().await, Err(AuthError::SignedOut));
}

/// A store in memory whose reads can be held up or fail, and whose deletes can fail.
#[derive(Default)]
struct TroubledStore {
    kept: RefreshTokenMemoryStore,
    fails_load: std::sync::atomic::AtomicBool,
    fails_delete: std::sync::atomic::AtomicBool,
    /// Every read waits while it is held.
    gate: tokio::sync::Mutex<()>,
    reads: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl RefreshTokenStore for TroubledStore {
    async fn exists(&self) -> Result<bool, SecretError> {
        self.kept.exists().await
    }

    async fn load(&self) -> Result<Option<String>, SecretError> {
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let _gate = self.gate.lock().await;
        match self.fails_load.load(std::sync::atomic::Ordering::SeqCst) {
            true => Err(SecretError::Other("cannot be read".into())),
            false => self.kept.load().await,
        }
    }

    async fn store(&self, password: &str) -> Result<(), SecretError> {
        self.kept.store(password).await
    }

    async fn delete(&self) -> Result<(), SecretError> {
        match self.fails_delete.load(std::sync::atomic::Ordering::SeqCst) {
            true => Err(SecretError::Other("cannot be deleted".into())),
            false => self.kept.delete().await,
        }
    }
}

/// A manager of the password `store` keeps; `server` answers nothing.
fn password_manager(server: &MockServer, store: Arc<TroubledStore>) -> (Arc<TokenManager>, StateHandle) {
    let state = StateHandle(Arc::new(std::sync::Mutex::new(AccountSnapshot { state: SignInState::SignedIn, last_error: String::new() })));
    let tokens = TokenManager::new(store, state.clone(), &SCOPES).of_password();
    tokens.set_oauth(Some(client(server, "common", "cid")));
    (Arc::new(tokens), state)
}

/// While the store is asked about a refused password, which may wait for the user to unlock it,
/// nobody is handed the refused password from the cache.
#[tokio::test]
async fn a_refused_password_leaves_the_cache_before_the_store_is_asked() {
    let store = Arc::new(TroubledStore::default());
    store.store("ann:secret").await.unwrap();
    let server = MockServer::start().await;
    let (tokens, state) = password_manager(&server, store.clone());
    assert_eq!(tokens.access_token().await.unwrap(), "ann:secret");
    let gate = store.gate.lock().await;
    let reads = store.reads.load(std::sync::atomic::Ordering::SeqCst);
    let rejecting = tokio::spawn({
        let tokens = Arc::clone(&tokens);
        async move { tokens.reject("ann:secret").await }
    });
    while store.reads.load(std::sync::atomic::Ordering::SeqCst) == reads {
        tokio::task::yield_now().await;
    }
    assert_eq!(tokens.access_token().now_or_never(), None, "it waits, and is not handed the refused one");
    drop(gate);
    rejecting.await.unwrap();
    assert_eq!(tokens.access_token().await, Err(AuthError::SignedOut));
    assert_eq!((store.kept.current(), state.get().state), (None, SignInState::SignedOut));
}

/// A refused password that cannot be deleted, or cannot even be read to be, is never handed out
/// again: a refresh that reads it signs the account out. A sign-in gives it, or another, again.
#[tokio::test]
async fn a_refused_password_that_stays_in_the_store_is_not_handed_out_again() {
    for fails in ["delete", "load"] {
        let store = Arc::new(TroubledStore::default());
        store.store("ann:secret").await.unwrap();
        let server = MockServer::start().await;
        let (tokens, state) = password_manager(&server, store.clone());
        assert_eq!(tokens.access_token().await.unwrap(), "ann:secret");
        let failing = if fails == "delete" { &store.fails_delete } else { &store.fails_load };
        failing.store(true, std::sync::atomic::Ordering::SeqCst);
        tokens.reject("ann:secret").await;
        failing.store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(store.kept.current().as_deref(), Some("ann:secret"), "{fails}");
        for _ in 0..2 {
            assert_eq!(tokens.access_token().await, Err(AuthError::SignedOut), "{fails}");
        }
        assert_eq!((state.get().state, state.get().last_error.as_str()), (SignInState::SignedOut, SESSION_EXPIRED), "{fails}");
        // Signed in again, by the user, with the same password: it is given.
        tokens.seed(&TokenResponse::of_password("ann:secret".into())).await;
        assert_eq!(tokens.access_token().await.unwrap(), "ann:secret", "{fails}");
    }
}
