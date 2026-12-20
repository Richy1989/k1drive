use serde_json::json;
use wiremock::matchers::{body_string, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

async fn begin(server: &MockServer, answer: ResponseTemplate) -> Result<LoginFlow, LoginError> {
    Mock::given(method("POST")).and(path("/nc/index.php/login/v2")).respond_with(answer).mount(server).await;
    LoginFlow::begin(&ServerAddress::parse(&format!("{}/nc", server.uri())).unwrap(), &HttpClient::direct()).await
}

fn begun(page: &str, ask_at: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({ "poll": { "token": "the token", "endpoint": format!("{ask_at}/nc/login/v2/poll") }, "login": format!("{page}/nc/login/v2/flow/x") }))
}

#[tokio::test]
async fn an_approved_sign_in_gives_the_app_password() {
    let server = MockServer::start().await;
    let flow = begin(&server, begun(&server.uri(), &server.uri())).await.unwrap();
    assert_eq!(flow.page().path(), "/nc/login/v2/flow/x");
    let asked = || Mock::given(method("POST")).and(path("/nc/login/v2/poll")).and(body_string("token=the+token"));
    asked().respond_with(ResponseTemplate::new(404)).up_to_n_times(2).mount(&server).await;
    asked().respond_with(ResponseTemplate::new(200).set_body_json(json!({ "server": "x", "loginName": "me", "appPassword": "a:b" }))).mount(&server).await;
    assert_eq!(flow.ask().await, Ok(None));
    assert_eq!(flow.ask().await, Ok(None));
    assert_eq!(flow.ask().await, Ok(Credentials::new("me", "a:b")));
}

#[tokio::test]
async fn a_sign_in_led_to_another_server_is_refused() {
    for other_is_the_page in [true, false] {
        let server = MockServer::start().await;
        let other = "https://other.example.org".to_owned();
        let (page, ask_at) = if other_is_the_page { (other.clone(), server.uri()) } else { (server.uri(), other.clone()) };
        assert_eq!(begin(&server, begun(&page, &ask_at)).await.err(), Some(LoginError::Elsewhere(other)));
    }
    let server = MockServer::start().await;
    let moved = ResponseTemplate::new(301).insert_header("location", "https://other.example.org/secret?x=1");
    assert_eq!(begin(&server, moved).await.err(), Some(LoginError::Elsewhere("https://other.example.org".into())));
}

#[tokio::test]
async fn a_server_that_is_no_nextcloud_is_said_to_be_none() {
    for (answer, error) in [
        (ResponseTemplate::new(404), LoginError::NotNextcloud),
        (ResponseTemplate::new(200).set_body_string("<html>"), LoginError::NotNextcloud),
        (ResponseTemplate::new(503), LoginError::Answered(503)),
    ] {
        assert_eq!(begin(&MockServer::start().await, answer).await.err(), Some(error));
    }
}

#[test]
fn the_credentials_are_kept_as_one_text() {
    let credentials = Credentials::new("me@example.org", "a:b").unwrap();
    assert_eq!(Credentials::from_secret(&credentials.to_secret()), Some(credentials));
    for refused in ["", "me", ":password", "me:"] {
        assert_eq!(Credentials::from_secret(refused), None, "{refused}");
    }
    assert_eq!(Credentials::new("a:b", "password"), None);
}

#[tokio::test]
async fn a_password_is_in_no_debug_output() {
    assert_eq!(format!("{:?}", Credentials::new("me", "hidden")), "Some(Credentials(..))");
    let server = MockServer::start().await;
    let flow = begin(&server, begun(&server.uri(), &server.uri())).await.unwrap();
    assert_eq!(format!("{flow:?}"), "LoginFlow(..)");
    // An answer that cannot be read is not quoted.
    let broken = r#"{"loginName": "me", "appPassword": 5, "x": "hidden"}"#;
    Mock::given(path("/nc/login/v2/poll")).respond_with(ResponseTemplate::new(200).set_body_string(broken)).mount(&server).await;
    assert_eq!(flow.ask().await, Err(LoginError::NotNextcloud));
}

#[test]
fn a_password_is_never_taken_for_one_that_can_only_read() {
    for asked in [ACCESS_SCOPES.read_only, ACCESS_SCOPES.read_write] {
        assert!(!(ACCESS_SCOPES.is_read_only)(asked));
    }
    assert!((ACCESS_SCOPES.grants_writes)(ACCESS_SCOPES.read_write) && !(ACCESS_SCOPES.grants_writes)(ACCESS_SCOPES.read_only));
}

/// Nor in that of what carries it through the sign-in.
#[test]
fn a_password_is_not_in_the_debug_output_of_the_tokens_it_is_handed_on_as() {
    let tokens = k1drive_oauth::oauth_client::TokenResponse::of_password("hidden".into());
    let shown = format!("{tokens:?}");
    assert!(shown.starts_with("TokenResponse") && !shown.contains("hidden"), "{shown}");
}
