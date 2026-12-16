use konedrive_proxy::http_client::HttpClient;
use serde_json::json;
use url::Url;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;
use crate::oauth_client::{AuthorizationParameters, OAuthEndpoints};

const FIVE: Duration = Duration::from_secs(5);

fn tokens() -> TokenResponse {
    TokenResponse { access_token: "AT".into(), expires_in: 3600, refresh_token: Some("RT".into()), scope: None }
}

/// The poll is answered with tokens: signed in.
#[test]
fn tokens_sign_in() {
    assert!(matches!(next_poll(PollAnswer::Tokens(tokens()), FIVE), NextPoll::Tokens(t) if t.access_token == "AT"));
}

/// Nobody has signed in yet: the next poll waits as long as this one did.
#[test]
fn a_pending_sign_in_is_polled_again_as_often() {
    assert!(matches!(next_poll(PollAnswer::Pending, FIVE), NextPoll::Again { interval } if interval == FIVE));
}

/// Polled too often: every poll after it waits 5 seconds longer.
#[test]
fn slow_down_waits_five_seconds_longer() {
    let NextPoll::Again { interval } = next_poll(PollAnswer::SlowDown, FIVE) else { panic!("polled again") };
    assert_eq!(interval, Duration::from_secs(10));
    assert!(matches!(next_poll(PollAnswer::SlowDown, interval), NextPoll::Again { interval } if interval == Duration::from_secs(15)));
}

/// The person declined: the sign-in is over.
#[test]
fn a_declined_sign_in_ends() {
    assert!(matches!(next_poll(PollAnswer::Declined, FIVE), NextPoll::Ended(DeviceCodeError::Declined)));
}

/// The code expired: the sign-in is over.
#[test]
fn an_expired_code_ends_the_sign_in() {
    assert!(matches!(next_poll(PollAnswer::Expired, FIVE), NextPoll::Ended(DeviceCodeError::Expired)));
}

/// Microsoft does not know the device code: the sign-in is over, with what it said.
#[test]
fn a_bad_verification_code_ends_the_sign_in() {
    let answer = PollAnswer::BadCode { description: "unknown code".into() };
    let NextPoll::Ended(DeviceCodeError::Refused { error, description }) = next_poll(answer, FIVE) else { panic!("ended") };
    assert_eq!((error.as_str(), description.as_str()), ("bad_verification_code", "unknown code"));
}

/// Any other error: the sign-in is over, with what Microsoft said.
#[test]
fn another_error_ends_the_sign_in() {
    let answer = PollAnswer::Refused { error: "invalid_client".into(), description: "AADSTS7000218".into() };
    let NextPoll::Ended(why) = next_poll(answer, FIVE) else { panic!("ended") };
    assert_eq!(why.to_string(), "invalid_client: AADSTS7000218");
}

/// No answer, or a server error: polled again, half as often, never less than once a minute
/// unless Microsoft asked for that itself.
#[test]
fn a_poll_with_no_answer_halves_how_often_polls_are_made() {
    let again = |answer: PollAnswer, interval: u64| match next_poll(answer, Duration::from_secs(interval)) {
        NextPoll::Again { interval } => interval.as_secs(),
        other => panic!("polled again: {other:?}"),
    };
    assert_eq!(again(PollAnswer::Unreachable("no route".into()), 5), 10);
    assert_eq!(again(PollAnswer::Transient("503".into()), 10), 20);
    assert_eq!(again(PollAnswer::Unreachable("no route".into()), 40), 60);
    assert_eq!(again(PollAnswer::Transient("503".into()), 90), 90);
}

/// Each of Microsoft's errors is read as its own case.
#[test]
fn each_error_is_its_own_answer() {
    let rejected = |error: &str| Err(OAuthError::Rejected { error: error.into(), description: "said".into() });
    assert!(matches!(PollAnswer::of(rejected("authorization_pending")), PollAnswer::Pending));
    assert!(matches!(PollAnswer::of(rejected("slow_down")), PollAnswer::SlowDown));
    assert!(matches!(PollAnswer::of(rejected("authorization_declined")), PollAnswer::Declined));
    assert!(matches!(PollAnswer::of(rejected("expired_token")), PollAnswer::Expired));
    assert!(matches!(PollAnswer::of(rejected("bad_verification_code")), PollAnswer::BadCode { description } if description == "said"));
    assert!(matches!(PollAnswer::of(rejected("invalid_client")), PollAnswer::Refused { error, .. } if error == "invalid_client"));
    assert!(matches!(
        PollAnswer::of(Err(OAuthError::InvalidGrant("gone".into()))),
        PollAnswer::Refused { error, description } if error == "invalid_grant" && description == "gone"
    ));
    assert!(matches!(PollAnswer::of(Err(OAuthError::Unreachable("x".into()))), PollAnswer::Unreachable(_)));
    assert!(matches!(PollAnswer::of(Err(OAuthError::Transient("x".into()))), PollAnswer::Transient(_)));
    assert!(matches!(PollAnswer::of(Ok(tokens())), PollAnswer::Tokens(_)));
}

fn client(server: &MockServer) -> OAuthClient {
    let base = Url::parse(&format!("{}/common/oauth2/v2.0/", server.uri())).unwrap();
    let endpoints = OAuthEndpoints {
        issuer: "Microsoft",
        authorization: base.join("authorize").unwrap(),
        token: base.join("token").unwrap(),
        device_authorization: Some(base.join("devicecode").unwrap()),
        parameters: AuthorizationParameters { every: &[], picker: &[], pinned: &[] }, refresh_names_scope: true,
    };
    OAuthClient::new(HttpClient::direct(), endpoints, "cid".into(), "Files.Read User.Read offline_access")
}

/// Microsoft's answer to the code request, polled with no wait, and working for `expires_in`
/// seconds.
async fn mock_device_code(server: &MockServer, expires_in: u64) {
    Mock::given(method("POST"))
        .and(path("/common/oauth2/v2.0/devicecode"))
        .and(body_string_contains("client_id=cid"))
        .and(body_string_contains("scope=Files.Read+User.Read+offline_access"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "device_code": "DC", "user_code": "ABCD1234", "verification_uri": "https://microsoft.com/devicelogin",
            "expires_in": expires_in, "interval": 0, "message": "To sign in, …"
        })))
        .mount(server)
        .await;
}

/// The polls of the device code `DC` are answered `body` with `status`, `times` times.
async fn mock_poll(server: &MockServer, status: u16, body: serde_json::Value, times: u64) {
    Mock::given(method("POST"))
        .and(path("/common/oauth2/v2.0/token"))
        .and(body_string_contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code"))
        .and(body_string_contains("device_code=DC"))
        .and(body_string_contains("client_id=cid"))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .up_to_n_times(times)
        .mount(server)
        .await;
}

fn pending() -> serde_json::Value {
    json!({"error": "authorization_pending", "error_description": "AADSTS70016: pending"})
}

/// The code request gives the code, its address and its expiry; the polls go on while nobody
/// has signed in, and end with the tokens. (`slow_down` would make the test wait 5 seconds:
/// [`slow_down_waits_five_seconds_longer`] has it.)
#[tokio::test]
async fn the_polls_end_with_the_tokens_once_the_person_signed_in() {
    let server = MockServer::start().await;
    mock_device_code(&server, 60).await;
    mock_poll(&server, 400, pending(), 2).await;
    mock_poll(&server, 200, json!({"token_type": "Bearer", "access_token": "AT", "expires_in": 3600, "refresh_token": "RT"}), 1).await;
    let client = client(&server);
    let authorization = client.request_device_code().await.unwrap();
    assert_eq!((authorization.user_code.as_str(), authorization.expires_in), ("ABCD1234", 60));
    assert_eq!(authorization.verification_uri, "https://microsoft.com/devicelogin");
    assert!(!format!("{authorization:?}").contains("DC"), "the device code is never printed");
    let tokens = client.wait_for_device_code(&authorization).await.unwrap();
    assert_eq!(tokens.refresh_token.as_deref(), Some("RT"));
}

/// A registration that does not allow public client flows gives no code.
#[tokio::test]
async fn a_registration_without_public_client_flows_gives_no_code() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/common/oauth2/v2.0/devicecode"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "error": "invalid_client", "error_description": "AADSTS70002: The client application must be marked as 'mobile.'"
        })))
        .mount(&server)
        .await;
    let error = client(&server).request_device_code().await.unwrap_err();
    assert!(matches!(&error, OAuthError::Rejected { error, .. } if error == "invalid_client"), "{error:?}");
    assert!(error.to_string().contains("AADSTS70002"), "{error}");
}

/// The person declines, Microsoft says the code expired, or refuses: the polls end so.
#[tokio::test]
async fn the_polls_end_as_microsoft_says() {
    for (body, end) in [
        (json!({"error": "authorization_declined"}), DeviceCodeError::Declined),
        (json!({"error": "expired_token"}), DeviceCodeError::Expired),
        (
            json!({"error": "bad_verification_code", "error_description": "unknown"}),
            DeviceCodeError::Refused { error: "bad_verification_code".into(), description: "unknown".into() },
        ),
    ] {
        let server = MockServer::start().await;
        mock_device_code(&server, 60).await;
        mock_poll(&server, 400, pending(), 1).await;
        mock_poll(&server, 400, body, 1).await;
        let client = client(&server);
        let authorization = client.request_device_code().await.unwrap();
        assert_eq!(client.wait_for_device_code(&authorization).await.unwrap_err(), end);
    }
}

/// A code nobody signs in with ends as expired once it has, whatever the polls are answered.
#[tokio::test]
async fn the_polls_end_when_the_code_expires() {
    let server = MockServer::start().await;
    mock_device_code(&server, 1).await;
    mock_poll(&server, 400, pending(), u64::MAX).await;
    let client = client(&server);
    let authorization = client.request_device_code().await.unwrap();
    assert_eq!(client.wait_for_device_code(&authorization).await.unwrap_err(), DeviceCodeError::Expired);
}
