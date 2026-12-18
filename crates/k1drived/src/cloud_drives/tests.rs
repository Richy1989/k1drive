use std::sync::Arc;

use k1drive_cloud::DriveId;
use k1drive_oauth::token::StaticToken;
use k1drive_proxy::http_client::HttpClient;
use serde_json::json;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;
use crate::cloud_service::{connect, CloudService, ServiceEndpoints};

fn connection(server: &MockServer) -> DriveConnection {
    let base = Url::parse(&format!("{}/", server.uri())).unwrap();
    connect(CloudService::OneDrive, &ServiceEndpoints::at(&base), Arc::new(StaticToken::new("T")), &HttpClient::direct())
}

fn other() -> DriveId {
    DriveId::new("b!D1").unwrap()
}

/// Before its drive is opened an item of another drive is asked of the own drive, as every item
/// is today; once it is opened, of that drive, and the own drive's items stay the own drive's.
#[tokio::test]
async fn an_item_of_a_drive_not_opened_goes_to_the_own_drive_until_its_drive_is_opened() {
    let server = MockServer::start().await;
    for prefix in ["/me/drive", "/drives/b!D1"] {
        Mock::given(method("GET"))
            .and(path(format!("{prefix}/root")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "R", "root": {}, "folder": {}, "webUrl": format!("https://example.com{prefix}") })))
            .mount(&server)
            .await;
    }
    let connection = connection(&server);
    let drives = CloudDrives::new(connection.open());
    let own = DriveId::new("d0").unwrap();
    let page = |drive: Arc<dyn CloudDrive>| async move { drive.read_root_web_page().await.unwrap().unwrap().path().to_owned() };

    assert!(!drives.is_opened(&other()));
    assert_eq!(page(drives.of(&other())).await, "/me/drive");
    drives.open(&connection, other()).expect("OneDrive opens a drive by its id");
    assert!(drives.is_opened(&other()));
    assert_eq!(page(drives.of(&other())).await, "/drives/b!D1");
    assert_eq!(page(drives.of(&own)).await, "/me/drive");
    assert_eq!(page(Arc::clone(drives.own())).await, "/me/drive");
}

/// A second open answers the drive of the first, and a clone shares what was opened; a Google
/// Drive account opens none.
#[tokio::test]
async fn a_drive_is_opened_once_and_a_service_that_opens_none_answers_none() {
    let server = MockServer::start().await;
    let connection = connection(&server);
    let drives = CloudDrives::new(connection.open());
    let first = drives.open(&connection, other()).unwrap();
    let clone = drives.clone();
    assert!(Arc::ptr_eq(&first, &clone.open(&connection, other()).unwrap()));
    assert!(Arc::ptr_eq(&first, &clone.of(&other())));

    let google = crate::fake_google_drive::FakeGoogleDrive::start().await;
    let google = DriveConnection::new(google.client());
    let drives = CloudDrives::new(google.open());
    assert!(drives.open(&google, other()).is_none());
    assert!(!drives.is_opened(&other()));
}
