use std::sync::Arc;
use std::time::Duration;

use k1drive_proxy::http_client::HttpClient;
use serde_json::json;
use url::Url;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use super::*;
use k1drive_oauth::token::StaticToken;

fn client(server: &MockServer) -> DriveClient {
    let base = Url::parse(&format!("{}/", server.uri())).unwrap();
    DriveClient::new(base, Arc::new(StaticToken::new("T")), &HttpClient::direct())
}

const REVISIONS: &str = "/me/drive/items/F!1/versions";
const RESTORE: &str = "/me/drive/items/F!1/versions/1.0/restoreVersion";

#[tokio::test]
async fn revisions_follow_graph_pages_in_order_and_allow_missing_metadata() {
    let server = MockServer::start().await;
    let next = format!("{}{REVISIONS}?cursor=2", server.uri());
    Mock::given(method("GET")).and(path(REVISIONS)).and(header("authorization", "Bearer T")).and(query_param("cursor", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"value": [{"id": "1.0", "size": -20}]})))
        .with_priority(1).expect(1).mount(&server).await;
    Mock::given(method("GET")).and(path(REVISIONS)).and(header("authorization", "Bearer T"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [{"id": "2.0", "size": 20, "lastModifiedDateTime": "2026-03-01T10:00:00Z",
                "lastModifiedBy": {"user": {"displayName": ""}, "application": {"displayName": "Excel"}}}],
            "@odata.nextLink": next
        })))
        .with_priority(2).expect(1).mount(&server).await;

    let revisions = client(&server).list_revisions("F!1").await.unwrap();
    assert_eq!(
        revisions,
        [
            FileRevision {
                id: "2.0".into(),
                modified_at: Some(1_772_359_200),
                modified_by: Some("Excel".into()),
                size: Some(20),
            },
            FileRevision { id: "1.0".into(), modified_at: None, modified_by: None, size: None },
        ]
    );
}

#[tokio::test]
async fn revisions_refuse_a_next_link_to_another_host_or_one_repeated() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path(REVISIONS))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"value": [], "@odata.nextLink": "https://example.test/versions"})))
        .expect(1).mount(&server).await;
    assert!(matches!(client(&server).list_revisions("F!1").await, Err(DriveError::Failed(_))));

    let server = MockServer::start().await;
    let same = format!("{}{REVISIONS}", server.uri());
    Mock::given(method("GET")).and(path(REVISIONS))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"value": [{"id": "1.0"}], "@odata.nextLink": same})))
        .expect(1).mount(&server).await;
    assert!(matches!(client(&server).list_revisions("F!1").await, Err(DriveError::Failed(_))));
}

#[tokio::test]
async fn a_restore_is_one_post_with_its_guard_and_an_empty_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).and(path(RESTORE)).and(header("authorization", "Bearer T")).and(header("if-match", "\"e1\""))
        .respond_with(|request: &Request| {
            let lengths: Vec<_> = request.headers.get_all("content-length").iter().collect();
            ResponseTemplate::new(if lengths == ["0"] && request.body.is_empty() { 204 } else { 411 })
        })
        .expect(1).mount(&server).await;
    client(&server).restore_revision("F!1", "1.0", "\"e1\"").await.unwrap();
}

#[tokio::test]
async fn a_restore_answers_what_the_guard_and_onedrive_said() {
    for (status, retry_after) in [(412, None), (404, None), (429, Some("30")), (503, None), (500, None), (403, None)] {
        let server = MockServer::start().await;
        let mut answer = ResponseTemplate::new(status);
        if let Some(seconds) = retry_after {
            answer = answer.insert_header("retry-after", seconds);
        }
        Mock::given(method("POST")).and(path(RESTORE)).respond_with(answer).expect(1).mount(&server).await;
        let answered = client(&server).restore_revision("F!1", "1.0", "\"e1\"").await;
        let expected = match status {
            412 => matches!(answered, Err(WriteError::Changed)),
            404 => matches!(answered, Err(WriteError::NotFound)),
            429 => matches!(answered, Err(WriteError::Throttled { retry_after: Some(wait) }) if wait == Duration::from_secs(30)),
            503 => matches!(answered, Err(WriteError::Throttled { retry_after: None })),
            500 => matches!(answered, Err(WriteError::Transient(_))),
            _ => matches!(answered, Err(WriteError::Forbidden)),
        };
        assert!(expected, "{status}: {answered:?}");
    }
}
