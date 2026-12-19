use k1drive_cloud::CloudError;
use k1drive_oauth::token::StaticToken;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use k1drive_cloud::DriveId;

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
    let connection = connect(CloudService::OneDrive, &ServiceEndpoints::at(&base), Arc::new(StaticToken::new("T")), &HttpClient::direct());
    let width = connection.pool().size();

    let throttled = connection.open_alone().read_quota().await;
    assert!(matches!(throttled, Err(CloudError::Transient(_))), "{throttled:?}");
    assert_eq!(connection.pool().size(), width, "the account's transfer pool is not told");
}

/// One request, answered at once with Google's word to wait: the drive opened alone tells only
/// its own pool, which nothing else uses.
#[tokio::test]
async fn a_google_drive_opened_alone_answers_a_throttled_request_at_once() {
    let fake = crate::fake_google_drive::FakeGoogleDrive::start().await;
    fake.with(|drive| drive.throttle("GET", "about", 0, 3600, 1));
    let connection = DriveConnection::new(fake.client());

    let throttled = connection.open_alone().read_quota().await;
    assert!(matches!(throttled, Err(CloudError::Throttled { .. })), "{throttled:?}");
    assert_eq!(fake.with(|drive| drive.count("GET", "about")), 1, "no second try");
}

/// The account's own drive and another opened from its connection report into one pool and one
/// reachability: a `429` of the other drive narrows the pool the own drive's requests take
/// their slots from, and is what the reachability last heard. Google opens no other drive.
#[tokio::test]
async fn two_drives_of_one_connection_share_its_pool_and_its_reachability() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/drives/b!D1"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "1"))
        .mount(&server)
        .await;
    let base = Url::parse(&format!("{}/", server.uri())).unwrap();
    let connection = connect(CloudService::OneDrive, &ServiceEndpoints::at(&base), Arc::new(StaticToken::new("T")), &HttpClient::direct());
    let _own = connection.open();
    let other = connection.open_drive(DriveId::new("b!D1").unwrap()).expect("OneDrive opens a drive by its id");
    let width = connection.pool().size();
    let clone = connection.clone();

    let read = tokio::spawn(async move { other.read_quota().await });
    let narrowed = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while clone.pool().size() >= width {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    read.abort();
    assert!(narrowed.is_ok(), "the throttle of the other drive narrowed the account's one pool");
    assert!(Arc::ptr_eq(connection.reachability(), clone.reachability()), "one reachability for the account");

    let google = crate::fake_google_drive::FakeGoogleDrive::start().await;
    assert!(DriveConnection::new(google.client()).open_drive(DriveId::new("x").unwrap()).is_none());
}

/// Each service's sign-in goes to its own addresses, with its tenant where it has one, and asks
/// for its own scopes; a redirect names its own host.
#[test]
fn each_service_signs_in_at_its_own_addresses_with_its_own_scopes() {
    let base = Url::parse("http://127.0.0.1:9/").unwrap();
    let endpoints = ServiceEndpoints::at(&base);
    let microsoft = oauth_endpoints(CloudService::OneDrive, &endpoints, "contoso.com");
    assert_eq!(microsoft.token.as_str(), "http://127.0.0.1:9/contoso.com/oauth2/v2.0/token");
    assert!(microsoft.device_authorization.is_some());
    let google = oauth_endpoints(CloudService::GoogleDrive, &endpoints, "contoso.com");
    assert_eq!((google.authorization.as_str(), google.token.as_str()), ("http://127.0.0.1:9/authorize", "http://127.0.0.1:9/token"));
    assert!(google.device_authorization.is_none());

    let server = ServerAddress::parse("https://cloud.example.org/nc").unwrap();
    let nextcloud = oauth_endpoints(CloudService::Nextcloud, &endpoints.clone().with_server(server), "contoso.com");
    assert_eq!(nextcloud.token.as_str(), "https://cloud.example.org/nc/");
    assert_eq!(ServiceEndpoints::real().nextcloud, ServerAddress::nowhere(), "no server but an account's own");

    assert_eq!(access_scopes(CloudService::OneDrive).read_write, k1drive_onedrive::sign_in::READ_WRITE_SCOPES);
    assert_eq!(access_scopes(CloudService::GoogleDrive).read_only, k1drive_google_drive::sign_in::READ_ONLY_SCOPE);
    assert_eq!(access_scopes(CloudService::GoogleDrive).read_write, k1drive_google_drive::sign_in::READ_WRITE_SCOPE);
    assert_eq!((redirect_host(CloudService::OneDrive), redirect_host(CloudService::GoogleDrive)), ("http://localhost", "http://127.0.0.1"));
}
