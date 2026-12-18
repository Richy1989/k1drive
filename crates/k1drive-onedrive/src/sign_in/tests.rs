use std::collections::HashMap;

use k1drive_oauth::oauth_client::OAuthClient;
use k1drive_oauth::pkce::Pkce;
use k1drive_proxy::http_client::HttpClient;
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

fn client() -> OAuthClient {
    OAuthClient::new(HttpClient::direct(), Endpoints::microsoft().oauth_endpoints("common"), "0f8fad5b-d9cb-469f-a165-70867728950e".into(), SCOPES)
}

fn mock_endpoints(server: &MockServer) -> Endpoints {
    let base = Url::parse(&format!("{}/", server.uri())).unwrap();
    Endpoints { login: base.clone(), graph: base }
}

/// Each kind of tenant signs in under its own address, and the tenant is one path segment
/// whatever it holds.
#[test]
fn each_tenant_has_its_own_authority() {
    let endpoints = Endpoints::microsoft();
    let authority = |tenant: &str| endpoints.authority(tenant).to_string();
    assert_eq!(authority("common"), "https://login.microsoftonline.com/common/oauth2/v2.0/");
    assert_eq!(authority("consumers"), "https://login.microsoftonline.com/consumers/oauth2/v2.0/");
    assert_eq!(
        authority("72f988bf-86f1-41af-91ab-2d7cd011db47"),
        "https://login.microsoftonline.com/72f988bf-86f1-41af-91ab-2d7cd011db47/oauth2/v2.0/"
    );
    assert_eq!(authority("contoso.onmicrosoft.com"), "https://login.microsoftonline.com/contoso.onmicrosoft.com/oauth2/v2.0/");
    assert_eq!(authority("a/b?c"), "https://login.microsoftonline.com/a%2Fb%3Fc/oauth2/v2.0/");
    let pkce = Pkce::from_verifier("verifier".into());
    let url = OAuthClient::new(HttpClient::direct(), endpoints.oauth_endpoints("consumers"), "cid".into(), SCOPES).authorize_url("http://localhost:1", &pkce, "s");
    assert_eq!(url.as_str().split('?').next().unwrap(), "https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize");
}

/// Each mode asks for its own scope; only read-write asks to change files.
#[test]
fn each_mode_asks_for_its_own_scope() {
    let pkce = Pkce::from_verifier("verifier".into());
    let url = client().with_scope(scopes_for(true)).authorize_url("http://localhost:1", &pkce, "s");
    let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
    assert_eq!(q["scope"], "Files.ReadWrite User.Read offline_access");
    assert_eq!(scopes_for(false), "Files.Read User.Read offline_access");
    assert!(grants_writes(scopes_for(true)) && !grants_writes(scopes_for(false)));
    assert!(is_read_only(scopes_for(false)) && !is_read_only(scopes_for(true)));
}

/// The consent to reach all files is the mode's wider permission in the grant, however
/// Microsoft spells it; `Files.ReadWrite.All` holds it for a read-only account too, and
/// `Files.Read.All` alone does not for a read-write one. Each mode's scope asks it, reads as
/// having it, and is read-only exactly when the mode is.
#[test]
fn the_consent_to_reach_all_files_is_read_from_every_wider_permission_of_the_mode() {
    assert_eq!((ALL_FILES_SCOPES, ALL_FILES_READ_WRITE_SCOPES), ("Files.Read.All User.Read offline_access", "Files.ReadWrite.All User.Read offline_access"));
    for (granted, read_only, read_write) in [
        ("Files.Read.All User.Read offline_access", true, false),
        ("https://graph.microsoft.com/files.read.all https://graph.microsoft.com/User.Read", true, false),
        ("Files.ReadWrite.All User.Read", false, true),
        ("Files.Read.All Files.ReadWrite.All User.Read", true, true),
        ("Files.Read Files.ReadWrite User.Read offline_access", false, false),
        ("Files.Read.All.Other", false, false),
        ("", false, false),
    ] {
        assert_eq!((is_all_files_granted(granted, false), is_all_files_granted(granted, true)), (read_only, read_write), "{granted:?}");
    }
    let all_files = ACCESS_SCOPES.all_files.as_ref().expect("Microsoft has the consent");
    assert!((all_files.is_granted)(all_files.read_only, false) && (all_files.is_granted)(all_files.read_write, true));
    assert!(is_read_only(all_files.read_only) && grants_writes(all_files.read_write) && !grants_writes(all_files.read_only));
}

/// A granted scope is read however Microsoft spells it: with the resource or without, in
/// any case. Anything that writes is not read-only, whether or not it writes files.
#[test]
fn granted_scopes_are_read_by_permission() {
    assert!(grants_writes("https://graph.microsoft.com/Files.ReadWrite https://graph.microsoft.com/User.Read"));
    assert!(grants_writes("files.readwrite.all openid"));
    assert!(!grants_writes("Files.Read Files.ReadWrite.AppFolder User.Read"));
    assert!(!grants_writes(""));
    assert!(is_read_only("https://graph.microsoft.com/Files.Read User.Read offline_access openid profile"));
    assert!(!is_read_only("Files.Read Sites.ReadWrite.All"));
    assert!(!is_read_only("Files.Read Sites.Manage.All"));
}

/// The exchange and the refresh go to the token endpoint of the client's own tenant.
#[tokio::test]
async fn token_requests_go_to_the_tenants_endpoint() {
    let server = MockServer::start().await;
    let tokens = json!({"token_type": "Bearer", "access_token": "AT", "expires_in": 3600, "refresh_token": "RT"});
    Mock::given(method("POST"))
        .and(path("/contoso.onmicrosoft.com/oauth2/v2.0/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(tokens))
        .expect(2)
        .mount(&server)
        .await;
    let client = OAuthClient::new(HttpClient::direct(), mock_endpoints(&server).oauth_endpoints("contoso.onmicrosoft.com"), "cid".into(), SCOPES);
    client.exchange_code("the-code", "the-verifier", "http://localhost:1").await.unwrap();
    client.refresh("RT").await.unwrap();
}
