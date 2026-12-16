use std::collections::HashMap;

use konedrive_oauth::oauth_client::{OAuthClient, OAuthError};
use konedrive_oauth::pkce::Pkce;
use konedrive_proxy::http_client::HttpClient;

use super::*;

#[test]
fn each_mode_asks_for_its_own_scope() {
    assert_eq!(ACCESS_SCOPES.for_mode(false), READ_ONLY_SCOPE);
    assert_eq!(ACCESS_SCOPES.for_mode(true), READ_WRITE_SCOPE);
}

/// A scope is Google's whole address: `drive.readonly` writes nothing, `drive.file` is not the
/// whole drive, and only `drive` writes it.
#[test]
fn granted_scopes_are_read_by_their_whole_name() {
    assert!(grants_writes(READ_WRITE_SCOPE));
    assert!(grants_writes(&format!("openid {READ_WRITE_SCOPE}")));
    assert!(!grants_writes(READ_ONLY_SCOPE));
    assert!(!grants_writes("https://www.googleapis.com/auth/drive.file"));
    assert!(is_read_only(READ_ONLY_SCOPE));
    assert!(is_read_only(&format!("openid https://www.googleapis.com/auth/userinfo.email {READ_ONLY_SCOPE}")));
    assert!(!is_read_only(READ_WRITE_SCOPE));
    assert!(!is_read_only("https://www.googleapis.com/auth/drive.file"));
}

#[tokio::test]
async fn a_sign_in_goes_to_googles_addresses_with_no_device_code() {
    let client = OAuthClient::new(HttpClient::direct(), Endpoints::google().oauth_endpoints(), "cid.apps.googleusercontent.com".into(), READ_ONLY_SCOPE);
    let pkce = Pkce::from_verifier("verifier".into());
    let picker = client.picker_authorize_url("http://127.0.0.1:4321", &pkce, "s");
    assert_eq!(picker.as_str().split('?').next().unwrap(), "https://accounts.google.com/o/oauth2/v2/auth");
    let q: HashMap<String, String> = picker.query_pairs().into_owned().collect();
    assert_eq!((q["prompt"].as_str(), q["scope"].as_str()), ("select_account", READ_ONLY_SCOPE));
    assert!(!q.contains_key("response_mode"), "Microsoft's alone");
    let pinned = client.pinned_authorize_url("http://127.0.0.1:4321", &pkce, "s", Some("ann@gmail.com"));
    let q: HashMap<String, String> = pinned.query_pairs().into_owned().collect();
    assert_eq!(q["login_hint"], "ann@gmail.com");
    assert!(!q.contains_key("prompt"));
    assert!(matches!(client.request_device_code().await, Err(OAuthError::Rejected { .. })));
}
