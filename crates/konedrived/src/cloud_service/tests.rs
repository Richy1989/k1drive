use konedrive_cloud::CloudError;
use konedrive_oauth::token::StaticToken;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

/// The account page and a sign-in show a throttled answer as it came: one request, no wait,
/// and its own pool is not told to hold anything.
#[tokio::test]
async fn a_drive_opened_alone_answers_a_throttled_request_at_once() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/drive"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "3600"))
        .expect(1)
        .mount(&server)
        .await;
    let base = Url::parse(&format!("{}/", server.uri())).unwrap();
    let connection = CloudService::OneDrive.connect(&Endpoints { login: base.clone(), graph: base }, Arc::new(StaticToken::new("T")), &HttpClient::direct());
    let DriveConnection::OneDrive(client) = &connection;
    let width = client.pool().size();

    let throttled = connection.open_alone().read_quota().await;
    assert!(matches!(throttled, Err(CloudError::Transient(_))), "{throttled:?}");
    assert_eq!(client.pool().size(), width, "the transfer pool is not told");
}
