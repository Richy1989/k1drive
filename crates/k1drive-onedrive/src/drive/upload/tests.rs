use std::sync::Arc;

use k1drive_proxy::http_client::HttpClient;
use serde_json::json;
use wiremock::matchers::{body_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;
use crate::drive::RetryPolicy;
use k1drive_cloud::{CloudItemId, ContentTag, ItemTag, WritePrecondition};
use k1drive_oauth::token::StaticToken;

/// 2024-05-01T10:00:00Z, and a day later.
const MAY_1: i64 = 1_714_557_600;
const MAY_2_TEXT: &str = "2024-05-02T10:00:00Z";

fn client(server: &MockServer) -> DriveClient {
    let base = Url::parse(&format!("{}/", server.uri())).unwrap();
    DriveClient::new(base, Arc::new(StaticToken::new("T")), &HttpClient::direct())
}

/// The session at `address` of a file of `size` bytes.
fn session_at(address: String, size: u64) -> UploadSession {
    UploadSession { address, expires_at: None, size }
}

/// A new file `name` in the folder `parent`.
fn new_file(parent: &str, name: &str) -> UploadTarget {
    UploadTarget::NewFile { parent: CloudItemId::new(parent), name: name.to_owned(), requested_id: None }
}

/// The `length` bytes from `offset` of a file whose content is `content`.
fn part_of(content: Vec<u8>, offset: u64, length: u64) -> UploadPart {
    UploadPart::new(Arc::new(bytes::Bytes::from(content)), offset, length).expect("a part of some bytes")
}

#[tokio::test]
async fn a_new_file_is_one_session_and_its_put_goes_without_the_token() {
    let graph = MockServer::start().await;
    let up = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/me/drive/items/P!1:/a%20b%23.txt:/createUploadSession"))
        .and(header("authorization", "Bearer T"))
        .and(body_json(json!({"item": {
            "@microsoft.graph.conflictBehavior": "fail", "name": "a b#.txt",
            "fileSystemInfo": {"lastModifiedDateTime": "2024-05-01T10:00:00Z"}
        }})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "uploadUrl": format!("{}/up/s1", up.uri()), "expirationDateTime": MAY_2_TEXT
        })))
        .mount(&graph).await;
    Mock::given(method("PUT")).and(path("/up/s1")).and(header("content-range", "bytes 0-4/5"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id": "N", "name": "a b#.txt", "size": 5, "eTag": "e1"})))
        .mount(&up).await;
    let drive = client(&graph);
    let session = drive.create_upload_session(&new_file("P!1", "a b#.txt"), 5, MAY_1).await.unwrap();
    let FragmentOutcome::Done(item) = drive.send_fragment(&session, &part_of(b"hello".to_vec(), 0, 5)).await.unwrap() else {
        panic!("one fragment is the whole file")
    };
    assert_eq!(item.id, "N");
    let opening = &graph.received_requests().await.unwrap()[0];
    assert!(opening.headers.get("if-match").is_none(), "a new file is guarded by its name, not by If-Match");
    let sent = up.received_requests().await.unwrap();
    assert_eq!(sent[0].body, b"hello");
    assert!(sent[0].headers.get("authorization").is_none(), "the upload URL never gets the token");
    let lengths: Vec<_> = sent[0].headers.get_all("content-length").iter().collect();
    assert_eq!(lengths, ["5"], "a streamed body says its length");
    assert!(sent[0].headers.get("transfer-encoding").is_none(), "and is not chunked");
}

#[tokio::test]
async fn a_changed_file_opens_its_session_by_id_guarded_by_its_content_tag() {
    let graph = MockServer::start().await;
    Mock::given(method("POST")).and(path("/me/drive/items/I/createUploadSession")).and(header("if-match", "c1"))
        .and(body_json(json!({"item": {
            "@microsoft.graph.conflictBehavior": "replace",
            "fileSystemInfo": {"lastModifiedDateTime": "2024-05-01T10:00:00Z"}
        }})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "uploadUrl": format!("{}/up/s2", graph.uri()), "expirationDateTime": MAY_2_TEXT
        })))
        .mount(&graph).await;
    let precondition = WritePrecondition { item_tag: Some(ItemTag::new("e1")), cloud_content_tag: Some(ContentTag::new("c1")), synced_content_tag: None };
    let target = UploadTarget::Existing { item: CloudItemId::new("I"), precondition };
    let session = client(&graph).create_upload_session(&target, 10, MAY_1).await.unwrap();
    assert_eq!((session.expires_at, session.size), (Some(MAY_1 + 86_400), 10));
    assert!(session.address.ends_with("/up/s2"));
    assert!(!format!("{session:?}").contains("/up/"), "an upload URL is a credential: never in a log");
}

#[tokio::test]
async fn an_empty_new_file_is_a_guarded_put_then_a_patch_for_its_time() {
    let graph = MockServer::start().await;
    Mock::given(method("PUT")).and(path("/me/drive/items/P:/empty.txt:/content"))
        .and(query_param("@microsoft.graph.conflictBehavior", "fail"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id": "E", "size": 0, "eTag": "e1"})))
        .mount(&graph).await;
    Mock::given(method("PATCH")).and(path("/me/drive/items/E")).and(header("if-match", "e1"))
        .and(body_json(json!({"fileSystemInfo": {"lastModifiedDateTime": "2024-05-01T10:00:00Z"}})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "E", "size": 0, "eTag": "e2"})))
        .mount(&graph).await;
    let item = client(&graph).upload_empty(&new_file("P", "empty.txt"), MAY_1).await.unwrap();
    assert_eq!(item.e_tag.as_deref(), Some("e2"), "the answer after the time was set");
    let put = &graph.received_requests().await.unwrap()[0];
    assert!(put.headers.get("if-match").is_none(), "a new file is guarded by conflictBehavior, not by If-Match");
    let lengths: Vec<_> = put.headers.get_all("content-length").iter().collect();
    assert_eq!(lengths, ["0"], "Graph needs the length of an empty body, once");
}

#[tokio::test]
async fn a_big_file_goes_in_fragments_and_the_last_answers_the_item() {
    let up = MockServer::start().await;
    let total = FRAGMENT_UNIT + 10;
    Mock::given(method("PUT")).and(path("/up/s3"))
        .and(header("content-range", format!("bytes 0-{}/{total}", FRAGMENT_UNIT - 1).as_str()))
        .respond_with(ResponseTemplate::new(202).set_body_json(json!({
            "expirationDateTime": MAY_2_TEXT, "nextExpectedRanges": [format!("{FRAGMENT_UNIT}-")]
        })))
        .mount(&up).await;
    Mock::given(method("PUT")).and(path("/up/s3"))
        .and(header("content-range", format!("bytes {FRAGMENT_UNIT}-{}/{total}", total - 1).as_str()))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id": "B", "size": total})))
        .mount(&up).await;
    let drive = client(&up);
    let session = session_at(format!("{}/up/s3", up.uri()), total);
    let content: Vec<u8> = [vec![1; FRAGMENT_UNIT as usize], vec![2; 10]].concat();
    let first = drive.send_fragment(&session, &part_of(content.clone(), 0, FRAGMENT_UNIT)).await.unwrap();
    assert_eq!(first, FragmentOutcome::More(UploadProgress { next_offset: FRAGMENT_UNIT, expires_at: Some(MAY_1 + 86_400) }));
    let FragmentOutcome::Done(item) = drive.send_fragment(&session, &part_of(content.clone(), FRAGMENT_UNIT, 10)).await.unwrap() else {
        panic!("the last fragment answers the item")
    };
    assert_eq!(item.size, Some(total as i64));
    let sent = up.received_requests().await.unwrap();
    assert_eq!((sent[0].body.as_slice(), sent[1].body.as_slice()), (&content[..FRAGMENT_UNIT as usize], &content[FRAGMENT_UNIT as usize..]));
    let misaligned = drive.send_fragment(&session, &part_of(content, 0, 1000)).await.unwrap_err();
    assert!(matches!(misaligned, WriteError::Failed(_)), "{misaligned:?}");
    assert_eq!(up.received_requests().await.unwrap().len(), 2, "a misaligned fragment is never sent");
}

/// After an interruption the session's status says where to go on; a
/// fragment it already has (`416`) is answered the same way.
#[tokio::test]
async fn an_interrupted_upload_resumes_from_the_next_expected_range() {
    let up = MockServer::start().await;
    Mock::given(method("GET")).and(path("/up/s4"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "expirationDateTime": MAY_2_TEXT, "nextExpectedRanges": ["655360-"]
        })))
        .mount(&up).await;
    Mock::given(method("PUT")).and(path("/up/s4")).respond_with(ResponseTemplate::new(416)).mount(&up).await;
    let drive = client(&up);
    let session = session_at(format!("{}/up/s4", up.uri()), 1_000_000);
    let resumed = UploadProgress { next_offset: 655_360, expires_at: Some(MAY_1 + 86_400) };
    assert_eq!(drive.upload_status(&session.address).await.unwrap(), resumed);
    let again = drive.send_fragment(&session, &part_of(vec![0; 1_000_000], 0, FRAGMENT_UNIT)).await.unwrap();
    assert_eq!(again, FragmentOutcome::More(resumed));
}

#[tokio::test]
async fn an_ended_session_is_session_gone_and_cancelling_it_is_done() {
    let up = MockServer::start().await;
    Mock::given(method("PUT")).and(path("/up/s5")).respond_with(ResponseTemplate::new(404)).mount(&up).await;
    Mock::given(method("DELETE")).and(path("/up/s5")).respond_with(ResponseTemplate::new(404)).mount(&up).await;
    let drive = client(&up);
    let session = session_at(format!("{}/up/s5", up.uri()), 10);
    let err = drive.send_fragment(&session, &part_of(vec![0; 10], 0, 10)).await.unwrap_err();
    assert!(matches!(err, WriteError::SessionGone), "{err:?}");
    drive.cancel_upload(&session.address).await.unwrap();
}

/// A fragment is sent once: refused for now (`429`, `503`) it is that refusal, with no answer
/// it is `Transient`; neither asks the session anything nor cancels it, which the caller keeps.
#[tokio::test]
async fn a_fragment_refused_for_now_is_sent_once_and_its_session_left_open() {
    for status in [429, 503] {
        let up = MockServer::start().await;
        Mock::given(method("PUT")).and(path("/up/s6")).respond_with(ResponseTemplate::new(status).insert_header("Retry-After", "1")).mount(&up).await;
        let drive = client(&up).with_retry(RetryPolicy { attempts: 3, default_wait: Duration::from_millis(5), max_wait: Duration::from_millis(20) });
        let err = drive.send_fragment(&session_at(format!("{}/up/s6", up.uri()), 5), &part_of(b"hello".to_vec(), 0, 5)).await.unwrap_err();
        assert!(matches!(err, WriteError::Throttled { .. }), "{status}: {err:?}");
        let methods: Vec<String> = up.received_requests().await.unwrap().iter().map(|r| r.method.to_string()).collect();
        assert_eq!(methods, ["PUT"], "{status}: one send, no status read, no cancel");
    }
    let drive = DriveClient::new(Url::parse("http://127.0.0.1:9/").unwrap(), Arc::new(StaticToken::new("T")), &HttpClient::direct());
    let lost = drive.send_fragment(&session_at(super::super::tests::dropping_url().await, 5), &part_of(b"hello".to_vec(), 0, 5)).await.unwrap_err();
    assert!(matches!(lost, WriteError::Transient(_)), "{lost:?}");
}
