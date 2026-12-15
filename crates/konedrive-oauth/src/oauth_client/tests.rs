use std::collections::HashMap;

use konedrive_proxy::http_client::HttpClient;

use super::*;

/// What a read-only account asks for, as OneDrive's does.
const READ_ONLY: &str = "Files.Read User.Read offline_access";

/// A service's endpoints under `base`, as Microsoft's are under a tenant's authority.
fn endpoints_under(base: &str) -> OAuthEndpoints {
    let base = Url::parse(base).unwrap();
    OAuthEndpoints {
        issuer: "Microsoft",
        authorization: base.join("authorize").unwrap(),
        token: base.join("token").unwrap(),
        device_authorization: base.join("devicecode").unwrap(),
    }
}

fn client() -> OAuthClient {
    OAuthClient::new(
        HttpClient::direct(),
        endpoints_under("https://login.microsoftonline.com/common/oauth2/v2.0/"),
        "0f8fad5b-d9cb-469f-a165-70867728950e".into(),
        READ_ONLY,
    )
}

#[test]
fn authorize_url_carries_all_parameters() {
    let pkce = Pkce::from_verifier("verifier".into());
    let url = client().authorize_url("http://localhost:4321", &pkce, "xyz");
    assert_eq!(
        url.as_str().split('?').next().unwrap(),
        "https://login.microsoftonline.com/common/oauth2/v2.0/authorize"
    );
    let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
    assert_eq!(q["client_id"], "0f8fad5b-d9cb-469f-a165-70867728950e");
    assert_eq!(q["response_type"], "code");
    assert_eq!(q["redirect_uri"], "http://localhost:4321");
    assert_eq!(q["response_mode"], "query");
    assert_eq!(q["scope"], "Files.Read User.Read offline_access");
    assert_eq!(q["state"], "xyz");
    assert_eq!(q["code_challenge"], pkce.challenge);
    assert_eq!(q["code_challenge_method"], "S256");
}

/// A sign-in that writes is pinned to the account it is for, named where it is known; any other
/// sign-in offers the account picker.
#[test]
fn the_sign_in_page_is_pinned_to_an_account_or_offers_the_picker() {
    let pkce = Pkce::from_verifier("verifier".into());
    let pinned = client().pinned_authorize_url("http://localhost:1", &pkce, "s", Some("test@outlook.com"));
    let q: HashMap<String, String> = pinned.query_pairs().into_owned().collect();
    assert_eq!((q["prompt"].as_str(), q["login_hint"].as_str()), ("login", "test@outlook.com"));
    let unknown = client().pinned_authorize_url("http://localhost:1", &pkce, "s", Some(""));
    let q: HashMap<String, String> = unknown.query_pairs().into_owned().collect();
    assert_eq!(q["prompt"], "login");
    assert!(!q.contains_key("login_hint"));

    let picker = client().picker_authorize_url("http://localhost:1", &pkce, "s");
    let q: HashMap<String, String> = picker.query_pairs().into_owned().collect();
    assert_eq!(q["prompt"], "select_account");
    assert!(!q.contains_key("login_hint"));
    let response = TokenResponse { access_token: "AT".into(), expires_in: 1, refresh_token: None, scope: None };
    assert_eq!(response.granted(READ_ONLY), READ_ONLY, "no scope in the response is what was asked for");
}

use serde_json::json;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn mock_client(server: &MockServer) -> OAuthClient {
    OAuthClient::new(HttpClient::direct(), endpoints_under(&format!("{}/common/oauth2/v2.0/", server.uri())), "cid".into(), READ_ONLY)
}

async fn mock_token(server: &MockServer, status: u16, body: serde_json::Value) {
    Mock::given(method("POST"))
        .and(path("/common/oauth2/v2.0/token"))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .expect(1)
        .mount(server)
        .await;
}

#[tokio::test]
async fn exchange_code_posts_pkce_verifier_and_parses_tokens() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/common/oauth2/v2.0/token"))
        .and(body_string_contains("grant_type=authorization_code"))
        .and(body_string_contains("code=the-code"))
        .and(body_string_contains("code_verifier=the-verifier"))
        .and(body_string_contains("client_id=cid"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "token_type": "Bearer", "access_token": "AT", "expires_in": 3600, "refresh_token": "RT"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let tokens = mock_client(&server)
        .exchange_code("the-code", "the-verifier", "http://localhost:1")
        .await
        .unwrap();
    assert_eq!(tokens.access_token, "AT");
    assert_eq!(tokens.expires_in, 3600);
    assert_eq!(tokens.refresh_token.as_deref(), Some("RT"));
}

#[tokio::test]
async fn refresh_maps_invalid_grant() {
    let server = MockServer::start().await;
    mock_token(&server, 400, json!({"error": "invalid_grant", "error_description": "expired"})).await;
    let err = mock_client(&server).refresh("RT").await.unwrap_err();
    assert!(matches!(err, OAuthError::InvalidGrant(ref d) if d == "expired"), "{err:?}");
}

#[tokio::test]
async fn other_client_errors_are_rejected() {
    let server = MockServer::start().await;
    mock_token(&server, 400, json!({"error": "invalid_client", "error_description": "bad app"})).await;
    let err = mock_client(&server).refresh("RT").await.unwrap_err();
    assert!(matches!(err, OAuthError::Rejected { ref error, .. } if error == "invalid_client"), "{err:?}");
}

#[tokio::test]
async fn server_errors_are_transient() {
    let server = MockServer::start().await;
    mock_token(&server, 503, json!({})).await;
    let err = mock_client(&server).refresh("RT").await.unwrap_err();
    assert!(matches!(err, OAuthError::Transient(_)), "{err:?}");
}

#[tokio::test]
async fn a_token_endpoint_that_does_not_answer_is_unreachable() {
    let client = OAuthClient::new(HttpClient::direct(), endpoints_under("http://127.0.0.1:9/common/oauth2/v2.0/"), "cid".into(), READ_ONLY);
    assert!(matches!(client.refresh("RT").await, Err(OAuthError::Unreachable(message)) if message.starts_with("cannot reach Microsoft")));
}
