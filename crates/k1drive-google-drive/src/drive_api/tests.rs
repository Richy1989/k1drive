use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use k1drive_oauth::token::{AuthError, TokenSource};
use serde_json::json;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

/// A token that is renewed each time it is refused: `T0`, then `T1`…
#[derive(Default)]
struct RenewedToken {
    renewals: AtomicU32,
}

#[async_trait::async_trait]
impl TokenSource for RenewedToken {
    async fn access_token(&self) -> Result<String, AuthError> {
        Ok(format!("T{}", self.renewals.load(Ordering::SeqCst)))
    }

    async fn reject(&self, _token: &str) {
        self.renewals.fetch_add(1, Ordering::SeqCst);
    }
}

fn client(server: &MockServer, tokens: Arc<dyn TokenSource>) -> DriveApiClient {
    let base = Url::parse(&format!("{}/", server.uri())).unwrap();
    DriveApiClient::new(base, tokens, &HttpClient::direct()).with_retry(RetryPolicy { attempts: 3, default_wait: Duration::from_millis(10), max_wait: Duration::from_millis(50) })
}

fn refusal(status: u16, reason: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({ "error": { "code": status, "message": format!("said {reason}"), "errors": [{ "reason": reason }] } }))
}

#[tokio::test]
async fn a_refused_token_is_renewed_once_and_a_second_refusal_is_the_answer() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/drive/v3/about")).and(header("authorization", "Bearer T0")).respond_with(refusal(401, "authError")).mount(&server).await;
    Mock::given(method("GET")).and(path("/drive/v3/about")).and(header("authorization", "Bearer T1")).respond_with(ResponseTemplate::new(200).set_body_json(json!({}))).mount(&server).await;
    let tokens = Arc::new(RenewedToken::default());
    let client = client(&server, tokens.clone());
    client.about().await.unwrap();
    assert_eq!(tokens.renewals.load(Ordering::SeqCst), 1);

    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/drive/v3/about")).respond_with(refusal(401, "authError")).mount(&server).await;
    let error = super::DriveApiClient::new(Url::parse(&format!("{}/", server.uri())).unwrap(), Arc::new(RenewedToken::default()), &HttpClient::direct()).about().await.unwrap_err();
    assert_eq!(error.status(), Some(401));
    assert_eq!(server.received_requests().await.unwrap().len(), 2, "renewed once, not again");
}

#[tokio::test]
async fn a_read_waits_out_googles_rate_limit_and_a_write_gets_it_back() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/drive/v3/about")).respond_with(refusal(403, "userRateLimitExceeded")).up_to_n_times(2).mount(&server).await;
    Mock::given(method("GET")).and(path("/drive/v3/about")).respond_with(ResponseTemplate::new(200).set_body_json(json!({}))).mount(&server).await;
    Mock::given(method("POST")).and(path("/drive/v3/files")).respond_with(refusal(429, "rateLimitExceeded")).mount(&server).await;
    let client = client(&server, Arc::new(RenewedToken::default()));
    client.about().await.unwrap();
    let written = client.create_file(&json!({ "name": "a" })).await.unwrap_err();
    assert_eq!(written.status(), Some(429));
    let posts = server.received_requests().await.unwrap().iter().filter(|request| request.method.as_str() == "POST").count();
    assert_eq!(posts, 1, "a write is not asked again");

    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/drive/v3/about")).respond_with(refusal(503, "backendError")).mount(&server).await;
    let kept_asking = self::client(&server, Arc::new(RenewedToken::default())).about().await.unwrap_err();
    assert!(kept_asking.refusal().is_some_and(ApiRefusal::is_wait), "the last answer, which says to wait");
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn an_error_answer_is_read_for_its_reason_and_message() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/drive/v3/files/F")).respond_with(refusal(403, "storageQuotaExceeded").insert_header("retry-after", "7")).mount(&server).await;
    Mock::given(method("GET")).and(path("/drive/v3/files/G")).respond_with(ResponseTemplate::new(500).set_body_string("not JSON")).mount(&server).await;
    let client = client(&server, Arc::new(RenewedToken::default()));
    let error = client.get_file("F").await.unwrap_err();
    assert_eq!(error.refusal(), Some(&ApiRefusal { status: 403, reason: "storageQuotaExceeded".into(), message: "said storageQuotaExceeded".into(), retry_after: Some(Duration::from_secs(7)) }));
    let unreadable = client.get_file("G").await.unwrap_err();
    assert_eq!(unreadable.refusal(), Some(&ApiRefusal { status: 500, reason: String::new(), message: "status 500".into(), retry_after: None }));
}

/// Google answers `411` to a `PUT` with no body that does not say its length is 0: a session's
/// status.
#[tokio::test]
async fn a_request_to_a_session_with_no_bytes_says_its_length_is_zero() {
    let server = MockServer::start().await;
    Mock::given(method("PUT")).and(path("/upload/session")).and(header("content-length", "0")).respond_with(ResponseTemplate::new(308)).mount(&server).await;
    Mock::given(method("PUT")).and(path("/upload/session")).respond_with(ResponseTemplate::new(411)).with_priority(10).mount(&server).await;
    let client = client(&server, Arc::new(RenewedToken::default()));
    let address = format!("{}/upload/session", server.uri());
    assert_eq!(client.session_status(&address, 5).await.unwrap(), uploads::SessionAnswer::More { next_offset: 0 });
}

/// A part whose content cannot be read half-way through is given up before its end, says why,
/// and tells reachability nothing: that is the disk's, not Google's.
#[tokio::test]
async fn a_part_whose_read_failed_leaves_the_service_reachable() {
    struct FailingAfterFirstRead;
    #[async_trait::async_trait]
    impl k1drive_cloud::UploadContent for FailingAfterFirstRead {
        async fn read(&self, offset: u64, len: usize) -> Result<bytes::Bytes, ContentNotRead> {
            match offset {
                0 => Ok(bytes::Bytes::from(vec![1; len])),
                _ => Err(ContentNotRead::Changed),
            }
        }
    }
    let server = MockServer::start().await;
    Mock::given(method("PUT")).and(path("/upload/session")).respond_with(ResponseTemplate::new(308)).mount(&server).await;
    let reachability = Reachability::new();
    let client = client(&server, Arc::new(RenewedToken::default())).with_reachability(Arc::clone(&reachability));
    let size = 2 * k1drive_cloud::UploadPart::READ as u64;
    let part = k1drive_cloud::UploadPart::new(Arc::new(FailingAfterFirstRead), 0, size).unwrap();

    let refused = client.send_session_part(&format!("{}/upload/session", server.uri()), size, &part).await.unwrap_err();

    assert_eq!(refused, ApiError::PartNotRead(ContentNotRead::Changed));
    assert!(!reachability.is_unreachable(), "the disk's failure, not Google's");
}
