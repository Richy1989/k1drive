use std::sync::Arc;

use k1drive_oauth::token::StaticToken;
use k1drive_proxy::http_client::HttpClient;
use serde_json::json;
use tokio::io::AsyncReadExt;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

/// A fake Graph that answers the metadata of the item `A1` with `item` and its bytes with
/// `bytes`, and the source over it.
async fn serve(mut item: serde_json::Value, bytes: &[u8]) -> (MockServer, CloudSource) {
    let server = MockServer::start().await;
    item["id"] = json!("A1");
    item["@microsoft.graph.downloadUrl"] = json!(format!("{}/bytes-of-a1", server.uri()));
    Mock::given(method("GET")).and(path_regex("/items/A1$")).respond_with(ResponseTemplate::new(200).set_body_json(item)).mount(&server).await;
    Mock::given(method("GET")).and(path("/bytes-of-a1")).respond_with(ResponseTemplate::new(200).set_body_bytes(bytes)).mount(&server).await;
    let base = url::Url::parse(&format!("{}/", server.uri())).unwrap();
    let client = k1drive_onedrive::drive::DriveClient::new(base, Arc::new(StaticToken::new("T")), &HttpClient::direct());
    (server, CloudSource::new(CloudDrives::new(Arc::new(k1drive_onedrive::OneDrive::new(client)))))
}

/// `A1` of the account's own drive.
fn a1() -> CloudItemReference {
    CloudItemReference { drive_id: k1drive_cloud::DriveId::new("d0").unwrap(), item_id: k1drive_cloud::CloudItemId::new("A1") }
}

async fn read_whole(fetched: Fetched) -> Vec<u8> {
    let (mut stream, mut bytes) = (fetched.stream, Vec::new());
    stream.read_to_end(&mut bytes).await.unwrap();
    bytes
}

#[tokio::test]
async fn the_size_of_an_answer_is_the_one_cloud_said_and_none_when_it_said_none() {
    // The metadata says a size: that one.
    let (_server, source) = serve(json!({"file": {}, "size": 5, "cTag": "c1"}), b"bytes").await;
    let fetched = source.fetch(&a1(), 0, None).await.ok().expect("the item is answered");
    assert_eq!(fetched.size, Some(5));
    assert_eq!(read_whole(fetched).await, b"bytes");

    // An empty file: the cloud says 0, which is a size.
    let (_server, source) = serve(json!({"file": {}, "size": 0, "cTag": "c2"}), b"").await;
    assert_eq!(source.fetch(&a1(), 0, None).await.ok().expect("the item is answered").size, Some(0));

    // The metadata says none: not said, which is not an empty file.
    let (_server, source) = serve(json!({"file": {}, "cTag": "c1"}), b"bytes").await;
    assert_eq!(source.fetch(&a1(), 0, None).await.ok().expect("the item is answered").size, None, "a size the cloud did not say");

    // A range a program reads tells nothing of the item, whatever the metadata said.
    let (_server, source) = serve(json!({"file": {}, "size": 5, "cTag": "c1"}), b"bytes").await;
    assert_eq!(source.read_range(&a1(), 0, 5).await.ok().expect("the range is answered").size, None);
}

/// An item of another drive the folder opened is read from that drive, one of the own drive from
/// the own drive.
#[tokio::test]
async fn an_items_content_is_read_from_the_drive_of_its_binding() {
    let server = MockServer::start().await;
    for (prefix, bytes) in [("/me/drive", "own"), ("/drives/b!D1", "other")] {
        let item = json!({ "id": "A1", "file": {}, "size": bytes.len(), "cTag": "c", "@microsoft.graph.downloadUrl": format!("{}/bytes{prefix}", server.uri()) });
        Mock::given(method("GET")).and(path(format!("{prefix}/items/A1"))).respond_with(ResponseTemplate::new(200).set_body_json(item)).mount(&server).await;
        Mock::given(method("GET")).and(path(format!("/bytes{prefix}"))).respond_with(ResponseTemplate::new(200).set_body_bytes(bytes)).mount(&server).await;
    }
    let base = url::Url::parse(&format!("{}/", server.uri())).unwrap();
    let connection = crate::cloud_service::connect(crate::cloud_service::CloudService::OneDrive, &crate::cloud_service::ServiceEndpoints::at(&base), Arc::new(StaticToken::new("T")), &HttpClient::direct());
    let drives = CloudDrives::new(connection.open());
    let other = k1drive_cloud::DriveId::new("b!D1").unwrap();
    drives.open(&connection, other.clone()).unwrap();
    let source = CloudSource::new(drives);

    assert_eq!(read_whole(source.fetch(&a1(), 0, None).await.ok().unwrap()).await, b"own");
    let of_other = CloudItemReference { drive_id: other, item_id: k1drive_cloud::CloudItemId::new("A1") };
    assert_eq!(read_whole(source.fetch(&of_other, 0, None).await.ok().unwrap()).await, b"other");
}
