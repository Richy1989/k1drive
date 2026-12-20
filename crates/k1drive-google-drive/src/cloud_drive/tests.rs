use std::sync::Arc;
use std::time::Duration;

use k1drive_cloud::{ContentHash, Placement};
use k1drive_oauth::token::StaticToken;
use k1drive_proxy::http_client::HttpClient;
use serde_json::{json, Value};
use tokio::io::AsyncReadExt;
use wiremock::matchers::{body_json, header, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;
use crate::drive_api::file_resource::FILE_FIELDS;
use crate::drive_api::RetryPolicy;
use item_state::item_tag_of;

const SHEET: &str = "application/vnd.google-apps.spreadsheet";

fn drive(server: &MockServer) -> GoogleDrive {
    let base = Url::parse(&format!("{}/", server.uri())).unwrap();
    let client = DriveApiClient::new(base, Arc::new(StaticToken::new("T")), &HttpClient::direct())
        .with_retry(RetryPolicy { attempts: 3, default_wait: Duration::from_millis(10), max_wait: Duration::from_millis(50) });
    GoogleDrive::new(client)
}

fn id(text: &str) -> CloudItemId {
    CloudItemId::new(text)
}

fn file(id: &str, parent: &str, revision: &str) -> Value {
    json!({ "id": id, "name": format!("{id}.txt"), "mimeType": "text/plain", "parents": [parent], "size": "3", "md5Checksum": "900150983cd24fb0d6963f7d28e17f72",
            "headRevisionId": revision, "modifiedTime": "2026-12-15T10:00:00Z", "webViewLink": format!("https://drive.google.com/file/d/{id}/view") })
}

fn folder(id: &str, parent: &str) -> Value {
    json!({ "id": id, "name": id, "mimeType": FOLDER_MIME_TYPE, "parents": [parent] })
}

fn sheet(id: &str) -> Value {
    json!({ "id": id, "name": "Budget", "mimeType": SHEET, "parents": ["ROOT"], "webViewLink": format!("https://docs.google.com/spreadsheets/d/{id}/edit") })
}

fn resource(value: &Value) -> FileResource {
    serde_json::from_value(value.clone()).unwrap()
}

/// A precondition of the item as `value` describes it, with `revision` as its cloud content tag.
fn precondition(value: &Value, revision: Option<&str>) -> WritePrecondition {
    WritePrecondition { item_tag: Some(item_tag_of(&resource(value))), cloud_content_tag: revision.map(ContentTag::new), synced_content_tag: None }
}

fn ok(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

async fn read_all(read: ContentRead) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut stream = read.stream;
    stream.read_to_end(&mut bytes).await.unwrap();
    bytes
}

/// My Drive's root is `ROOT`.
async fn mount_root(server: &MockServer) {
    Mock::given(method("GET")).and(path("/drive/v3/files/root")).and(query_param("fields", "id")).respond_with(ok(json!({ "id": "ROOT" }))).mount(server).await;
    Mock::given(method("GET")).and(path("/drive/v3/files/ROOT")).and(query_param("fields", FILE_FIELDS))
        .respond_with(ok(json!({ "id": "ROOT", "name": "My Drive", "mimeType": FOLDER_MIME_TYPE })))
        .mount(server).await;
}

/// `id`'s metadata is `body`.
async fn mount_file(server: &MockServer, id: &str, body: Value) {
    Mock::given(method("GET")).and(path(format!("/drive/v3/files/{id}"))).and(query_param("fields", FILE_FIELDS)).respond_with(ok(body)).mount(server).await;
}

async fn requests(server: &MockServer, method_name: &str, request_path: &str) -> Vec<wiremock::Request> {
    server.received_requests().await.unwrap().into_iter().filter(|request| request.method.as_str() == method_name && request.url.path() == request_path).collect()
}

fn cursor_of(page: &ChangePage) -> (&'static str, String) {
    match &page.end {
        ChangePageEnd::NextPage(cursor) => ("next", cursor.as_str().to_owned()),
        ChangePageEnd::UpToDate(cursor) => ("up to date", cursor.as_str().to_owned()),
    }
}

fn names(page: &ChangePage) -> Vec<String> {
    page.changes
        .iter()
        .map(|change| match change {
            CloudChange::Root(_) => "root".to_owned(),
            CloudChange::Present(state) => state.name.clone(),
            CloudChange::Removed(item) | CloudChange::Unread(item) | CloudChange::Listed { folder: item, .. } => format!("-{}", item.as_str()),
        })
        .collect()
}

#[tokio::test]
async fn the_drive_who_signed_in_and_how_full_it_is_are_read_from_google() {
    let server = MockServer::start().await;
    mount_root(&server).await;
    Mock::given(method("GET")).and(path("/drive/v3/about")).and(header("authorization", "Bearer T"))
        .respond_with(ok(json!({ "user": { "displayName": "Ann", "emailAddress": "ann@example.com" }, "storageQuota": { "limit": "100", "usage": "30", "usageInDrive": "12", "usageInDriveTrash": "2" } })))
        .mount(&server).await;
    let drive = drive(&server);
    assert_eq!(drive.read_drive_id().await.unwrap(), DriveId::new("ROOT").unwrap());
    assert_eq!(drive.read_identity().await.unwrap(), CloudIdentity { display_name: "Ann".into(), address: "ann@example.com".into(), kind: None });
    assert_eq!(drive.read_quota().await.unwrap(), Quota { total: 100, used: 30, remaining: Some(70), state: QuotaState::NotSaid, in_recycle_bin: Some(2), in_other_services: Some(18) },
        "what is not in Drive is Gmail's and Google Photos'");

    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/drive/v3/about")).respond_with(ok(json!({ "storageQuota": { "usage": "30" } }))).mount(&server).await;
    assert_eq!(self::drive(&server).read_quota().await.unwrap(), Quota { total: 0, used: 30, remaining: None, state: QuotaState::Unlimited, in_recycle_bin: None, in_other_services: None });
}

/// `A` and `B` below it are My Drive's; `S` is in a folder shared with the account. The files of
/// `A`, `B` and the root come in two pages; then the changes from the token read first.
async fn mount_my_drive(server: &MockServer) {
    mount_root(server).await;
    Mock::given(method("GET")).and(path("/drive/v3/changes/startPageToken")).respond_with(ok(json!({ "startPageToken": "100" }))).mount(server).await;
    Mock::given(method("GET")).and(path("/drive/v3/files")).and(query_param("q", folders_query()))
        .respond_with(ok(json!({ "files": [folder("B", "A"), folder("S", "SHARED"), folder("A", "ROOT")] })))
        .mount(server).await;
    let batch = files_of_query(&["A".into(), "B".into(), "ROOT".into()]);
    Mock::given(method("GET")).and(path("/drive/v3/files")).and(query_param("q", batch.as_str())).and(query_param_is_missing("pageToken"))
        .respond_with(ok(json!({ "files": [file("f1", "A", "R1")], "nextPageToken": "p2" })))
        .mount(server).await;
    Mock::given(method("GET")).and(path("/drive/v3/files")).and(query_param("q", batch.as_str())).and(query_param("pageToken", "p2"))
        .respond_with(ok(json!({ "files": [file("f2", "ROOT", "R1")] })))
        .mount(server).await;
    Mock::given(method("GET")).and(path("/drive/v3/changes")).and(query_param("pageToken", "100")).and(query_param("restrictToMyDrive", "true"))
        .respond_with(ok(json!({ "changes": [{ "changeType": "file", "fileId": "f3", "file": file("f3", "B", "R1") }], "newStartPageToken": "101" })))
        .mount(server).await;
}

#[tokio::test]
async fn a_full_listing_walks_my_drive_then_reads_the_changes_made_meanwhile() {
    let server = MockServer::start().await;
    mount_my_drive(&server).await;
    let drive = drive(&server);
    let first = drive.read_changes(&ChangeFeedFrom::Beginning).await.unwrap();
    assert_eq!(names(&first), ["root", "B", "A"], "the shared folder is not My Drive's");
    assert_eq!(cursor_of(&first), ("next", "walk:0:100:".into()));
    let mut cursor = first.end;
    let mut pages = Vec::new();
    while let ChangePageEnd::NextPage(next) = cursor {
        let page = drive.read_changes(&ChangeFeedFrom::Cursor(next)).await.unwrap();
        pages.push((names(&page), cursor_of(&page)));
        cursor = page.end;
    }
    assert_eq!(pages, [
        (vec!["f1.txt".to_owned()], ("next", "walk:1:100:".to_owned())),
        (vec!["f2.txt".to_owned()], ("next", "changes:100".to_owned())),
        (vec!["f3.txt".to_owned()], ("up to date", "changes:101".to_owned())),
    ]);
}

/// My Drive with the folders A and B, whose batch with the root Google answers with nothing,
/// and each of the three alone with its files in `files_of`.
async fn mount_batch_answered_with_nothing(server: &MockServer, files_of: [(&str, Vec<Value>); 3]) {
    mount_root(server).await;
    Mock::given(method("GET")).and(path("/drive/v3/changes/startPageToken")).respond_with(ok(json!({ "startPageToken": "100" }))).mount(server).await;
    Mock::given(method("GET")).and(path("/drive/v3/files")).and(query_param("q", folders_query()))
        .respond_with(ok(json!({ "files": [folder("A", "ROOT"), folder("B", "ROOT")] })))
        .mount(server).await;
    let batch = files_of_query(&["A".into(), "B".into(), "ROOT".into()]);
    Mock::given(method("GET")).and(path("/drive/v3/files")).and(query_param("q", batch.as_str())).respond_with(ok(json!({ "files": [] }))).mount(server).await;
    for (folder, files) in files_of {
        Mock::given(method("GET")).and(path("/drive/v3/files")).and(query_param("q", files_of_query(&[folder.into()]).as_str()))
            .respond_with(ok(json!({ "files": files })))
            .mount(server).await;
    }
    Mock::given(method("GET")).and(path("/drive/v3/changes")).and(query_param("pageToken", "100"))
        .respond_with(ok(json!({ "changes": [], "newStartPageToken": "101" })))
        .mount(server).await;
}

/// The pages of a full listing of `drive` after its first, each with its cursor.
async fn walk_pages(drive: &GoogleDrive) -> Vec<(Vec<String>, (&'static str, String))> {
    let mut cursor = drive.read_changes(&ChangeFeedFrom::Beginning).await.unwrap().end;
    let mut pages = Vec::new();
    while let ChangePageEnd::NextPage(next) = cursor {
        let page = drive.read_changes(&ChangeFeedFrom::Cursor(next)).await.unwrap();
        pages.push((names(&page), cursor_of(&page)));
        cursor = page.end;
    }
    pages
}

#[tokio::test]
async fn a_batch_google_answers_with_nothing_is_read_again_folder_by_folder() {
    let server = MockServer::start().await;
    mount_batch_answered_with_nothing(&server, [("A", vec![file("f1", "A", "R1")]), ("B", Vec::new()), ("ROOT", vec![file("f2", "ROOT", "R1")])]).await;
    let page = |names: &[&str], end: &'static str, cursor: &str| (names.iter().map(|name| name.to_string()).collect::<Vec<_>>(), (end, cursor.to_owned()));
    assert_eq!(walk_pages(&drive(&server)).await, [
        page(&[], "next", "walk:0:100::ROOT"),
        page(&["f1.txt"], "next", "walk:0:100:A:ROOT"),
        page(&[], "next", "walk:0:100:B:ROOT"),
        page(&["f2.txt"], "next", "changes:100"),
        page(&[], "up to date", "changes:101"),
    ]);
}

#[tokio::test]
async fn a_batch_of_folders_with_no_files_is_read_folder_by_folder_and_the_walk_goes_on() {
    let server = MockServer::start().await;
    mount_batch_answered_with_nothing(&server, [("A", Vec::new()), ("B", Vec::new()), ("ROOT", Vec::new())]).await;
    let pages = walk_pages(&drive(&server)).await;
    assert!(pages.iter().all(|(names, _)| names.is_empty()), "{pages:?}");
    assert_eq!(pages.last().map(|(_, cursor)| cursor.clone()), Some(("up to date", "changes:101".to_owned())));
    assert_eq!(requests(&server, "GET", "/drive/v3/files").await.len(), 5, "the folders, the batch, and its three folders alone");
}

#[tokio::test]
async fn a_walk_stopped_mid_batch_begins_the_batch_again() {
    let server = MockServer::start().await;
    mount_my_drive(&server).await;
    let page = drive(&server).read_changes(&ChangeFeedFrom::Cursor(ChangeCursor::new("walk:1:100:"))).await.unwrap();
    assert_eq!((names(&page), cursor_of(&page)), (vec!["f1.txt".to_owned()], ("next", "walk:1:100:".to_owned())), "the first page of the batch again");
    assert_eq!(requests(&server, "GET", "/drive/v3/changes/startPageToken").await.len(), 0, "the walk's own token kept");
}

#[tokio::test]
async fn a_page_of_the_feed_is_its_changes_and_an_unknown_cursor_is_expired() {
    let server = MockServer::start().await;
    mount_root(&server).await;
    let trashed = json!({ "id": "Y", "name": "y", "mimeType": "text/plain", "parents": ["ROOT"], "trashed": true, "md5Checksum": "x" });
    Mock::given(method("GET")).and(path("/drive/v3/changes")).and(query_param("pageToken", "5"))
        .respond_with(ok(json!({ "nextPageToken": "6", "changes": [
            { "changeType": "file", "fileId": "X", "removed": true },
            { "changeType": "file", "fileId": "Y", "file": trashed },
            { "changeType": "drive", "driveId": "SD" },
            { "changeType": "file", "fileId": "Z", "file": file("Z", "ROOT", "R1") }
        ] })))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/drive/v3/changes")).and(query_param("pageToken", "7")).respond_with(ResponseTemplate::new(400).set_body_json(json!({ "error": { "message": "bad token" } }))).mount(&server).await;
    let drive = drive(&server);
    let page = drive.read_changes(&ChangeFeedFrom::Cursor(ChangeCursor::new("changes:5"))).await.unwrap();
    assert_eq!((names(&page), cursor_of(&page)), (vec!["-X".to_owned(), "-Y".to_owned(), "Z.txt".to_owned()], ("next", "changes:6".to_owned())));
    assert_eq!(drive.read_changes(&ChangeFeedFrom::Cursor(ChangeCursor::new("changes:7"))).await.unwrap_err(), CloudError::ChangeFeedExpired);
    let onedrives = ChangeCursor::new("https://graph.microsoft.com/v1.0/me/drive/root/delta?token=x");
    assert_eq!(drive.read_changes(&ChangeFeedFrom::Cursor(onedrives)).await.unwrap_err(), CloudError::ChangeFeedExpired);
}

#[tokio::test]
async fn an_item_is_read_by_its_id_and_by_its_name_and_a_trashed_one_is_not_there() {
    let server = MockServer::start().await;
    mount_root(&server).await;
    mount_file(&server, "F", file("F", "P", "R1")).await;
    mount_file(&server, "T", json!({ "id": "T", "name": "t", "trashed": true })).await;
    Mock::given(method("GET")).and(path("/drive/v3/files")).and(query_param("q", "'P' in parents and name = 'it\\'s' and trashed = false")).and(query_param("orderBy", "createdTime"))
        .respond_with(ok(json!({ "files": [file("F", "P", "R1")] })))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/drive/v3/files")).and(query_param("q", "'P' in parents and name = 'none' and trashed = false")).respond_with(ok(json!({ "files": [] }))).mount(&server).await;
    let drive = drive(&server);
    let found = drive.read_item(&id("F")).await.unwrap();
    assert_eq!((found.name.as_str(), found.parent.unwrap().item_id), ("F.txt", id("P")));
    assert_eq!(drive.read_item(&id("T")).await.unwrap_err(), CloudError::NotFound);
    assert_eq!(drive.read_child(&id("P"), "it's").await.unwrap().unwrap().item.item_id, id("F"));
    assert_eq!(drive.read_child(&id("P"), "none").await.unwrap(), None);
}

#[tokio::test]
async fn a_content_is_read_with_its_hash_and_a_web_links_is_made_here() {
    let server = MockServer::start().await;
    mount_root(&server).await;
    mount_file(&server, "F", file("F", "ROOT", "R1")).await;
    mount_file(&server, "S", sheet("S")).await;
    Mock::given(method("GET")).and(path("/drive/v3/files/F")).and(query_param("alt", "media")).and(header("range", "bytes=1-"))
        .respond_with(ResponseTemplate::new(206).insert_header("content-range", "bytes 1-2/3").set_body_bytes(b"bc".to_vec()))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/drive/v3/files/S")).and(query_param("alt", "media"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({ "error": { "message": "Only files with binary content can be downloaded.", "errors": [{ "reason": "fileNotDownloadable" }] } })))
        .mount(&server).await;
    let drive = drive(&server);
    let read = drive.read_content(&id("F"), ByteRange { from: 1, end: None }).await.unwrap();
    assert_eq!((read.served_from, read.size, read.content_tag.clone(), read.hash.clone()), (1, Some(3), Some(ContentTag::new("R1")), Some(ContentHash::new("900150983cd24fb0d6963f7d28e17f72"))));
    assert_eq!(read_all(read).await, b"bc");
    let page = k1drive_cloud::web_link::bytes_of("https://docs.google.com/spreadsheets/d/S/edit");
    let link = drive.read_content(&id("S"), ByteRange { from: 0, end: None }).await.unwrap();
    assert_eq!((link.size, link.hash.clone()), (Some(page.len() as u64), Some(Md5Hasher::of(&page))));
    assert_eq!(read_all(link).await, page);
    let range = drive.read_content_range(&id("S"), ByteRange { from: 10, end: Some(20) }).await.unwrap();
    assert_eq!(range.served_from, 10);
    assert_eq!(read_all(range).await, &page[10..20]);
    assert_eq!(requests(&server, "GET", "/drive/v3/files/S").await.len(), 3, "one read of the page, one refused download and one read");
}

#[tokio::test]
async fn ids_are_asked_in_tens_and_a_create_answered_409_is_read_by_its_id() {
    let server = MockServer::start().await;
    mount_root(&server).await;
    let ids: Vec<String> = (0..10).map(|n| format!("i{n}")).collect();
    Mock::given(method("GET")).and(path("/drive/v3/files/generateIds")).and(query_param("count", "10")).respond_with(ok(json!({ "ids": ids }))).mount(&server).await;
    Mock::given(method("POST")).and(path("/drive/v3/files")).and(body_json(json!({ "name": "D", "mimeType": FOLDER_MIME_TYPE, "parents": ["ROOT"], "id": "N" })))
        .respond_with(ResponseTemplate::new(409).set_body_json(json!({ "error": { "message": "A file already exists with the provided ID.", "errors": [{ "reason": "duplicate" }] } })))
        .mount(&server).await;
    Mock::given(method("POST")).and(path("/drive/v3/files")).and(body_json(json!({ "name": "E", "mimeType": FOLDER_MIME_TYPE, "parents": ["ROOT"] })))
        .respond_with(ok(folder("E1", "ROOT")))
        .mount(&server).await;
    mount_file(&server, "N", folder("N", "ROOT")).await;
    let drive = drive(&server);
    let mut handed = Vec::new();
    for _ in 0..11 {
        handed.push(drive.request_item_id().await.unwrap().unwrap());
    }
    assert_eq!(requests(&server, "GET", "/drive/v3/files/generateIds").await.len(), 2);
    assert_eq!(handed.iter().collect::<std::collections::HashSet<_>>().len(), 10, "each id of a request handed out once");
    let made = drive.make_directory(&id("ROOT"), "D", Some(&id("N"))).await.unwrap();
    assert_eq!((made.item.item_id, made.kind), (id("N"), CloudItemKind::Directory));
    assert_eq!(drive.make_directory(&id("ROOT"), "E", None).await.unwrap().item.item_id, id("E1"));
}

#[tokio::test]
async fn a_write_is_refused_when_the_item_is_no_longer_what_the_step_planned_from() {
    let server = MockServer::start().await;
    mount_root(&server).await;
    let now = file("F", "ROOT", "R1");
    mount_file(&server, "F", now.clone()).await;
    Mock::given(method("PATCH")).and(path("/drive/v3/files/F")).and(body_json(json!({ "trashed": true }))).respond_with(ok(json!({ "id": "F", "trashed": true }))).mount(&server).await;
    let drive = drive(&server);
    let renamed_since = precondition(&json!({ "id": "F", "name": "old.txt", "parents": ["ROOT"], "headRevisionId": "R1" }), None);
    assert_eq!(drive.remove_item(&id("F"), &renamed_since).await.unwrap_err(), CloudError::ItemChanged);
    assert!(requests(&server, "PATCH", "/drive/v3/files/F").await.is_empty());
    let target = UploadTarget::Existing { item: id("F"), precondition: precondition(&now, Some("R0")) };
    assert_eq!(drive.open_upload(&target, 6, 0).await.unwrap_err(), CloudError::ItemChanged, "a content written since");
    drive.remove_item(&id("F"), &precondition(&now, Some("R1"))).await.unwrap();
    assert_eq!(requests(&server, "PATCH", "/drive/v3/files/F").await.len(), 1);
}

#[tokio::test]
async fn a_web_links_move_sends_the_name_as_given_and_answers_the_web_link() {
    let server = MockServer::start().await;
    mount_root(&server).await;
    mount_file(&server, "S", sheet("S")).await;
    Mock::given(method("PATCH")).and(path("/drive/v3/files/S")).and(query_param("addParents", "P")).and(query_param("removeParents", "ROOT")).and(body_json(json!({ "name": "Budget.gsheet.html" })))
        .respond_with(ok(json!({ "id": "S", "name": "Budget.gsheet.html", "mimeType": SHEET, "parents": ["P"], "webViewLink": "https://docs.google.com/spreadsheets/d/S/edit" })))
        .mount(&server).await;
    let moved = drive(&server)
        .move_item(&id("S"), &ItemMove { name: Some("Budget.gsheet.html".into()), parent: Some(id("P")), mtime: None }, &precondition(&sheet("S"), None))
        .await
        .unwrap();
    assert_eq!((moved.name.as_str(), moved.web_link_extension.as_deref(), moved.placement), ("Budget.gsheet.html", Some(".gsheet.html"), Placement::Placed), "the caller took the extension off, once");
}

/// An upload into `F` of 6 bytes, opened while `F` is at revision `R1` and its first 3 bytes
/// sent; its last part, `def`, answered with `F` at revision `R2`. `F` reads as `later` after
/// its first read. Answers the target and the session.
async fn mount_upload_after_first_part(server: &MockServer, later: Value) -> (UploadTarget, UploadSession) {
    Mock::given(method("GET")).and(path("/drive/v3/files/F")).and(query_param("fields", FILE_FIELDS)).respond_with(ok(file("F", "ROOT", "R1"))).up_to_n_times(1).mount(server).await;
    Mock::given(method("GET")).and(path("/drive/v3/files/F")).and(query_param("fields", FILE_FIELDS)).respond_with(ok(later)).mount(server).await;
    let address = format!("{}/upload/drive/v3/files/F?uploadType=resumable&upload_id=U", server.uri());
    Mock::given(method("PATCH")).and(path("/upload/drive/v3/files/F")).and(query_param("uploadType", "resumable")).and(header("x-upload-content-length", "6"))
        .respond_with(ResponseTemplate::new(200).insert_header("location", address.as_str()))
        .mount(server).await;
    Mock::given(method("PUT")).and(path("/upload/drive/v3/files/F")).and(query_param("upload_id", "U")).and(header("content-range", "bytes 0-2/6"))
        .respond_with(ResponseTemplate::new(308).insert_header("range", "bytes=0-2"))
        .mount(server).await;
    Mock::given(method("PUT")).and(path("/upload/drive/v3/files/F")).and(query_param("upload_id", "U")).and(header("content-range", "bytes 3-5/6"))
        .respond_with(ok(file("F", "ROOT", "R2")))
        .mount(server).await;
    let target = UploadTarget::Existing { item: id("F"), precondition: precondition(&file("F", "ROOT", "R1"), Some("R1")) };
    let opened = drive(server).open_upload(&target, 6, 0).await.unwrap();
    assert_eq!((opened.address.as_str(), opened.size), (address.as_str(), 6));
    assert!(matches!(drive(server).send_upload_part(&target, &opened, &part_of_abcdef(0, 3)).await.unwrap(), UploadPartAnswer::More(UploadProgress { next_offset: 3, .. })));
    (target, opened)
}

/// The part of `length` bytes from `offset` of the content `abcdef`.
fn part_of_abcdef(offset: u64, length: u64) -> UploadPart {
    UploadPart::new(Arc::new(bytes::Bytes::from_static(b"abcdef")), offset, length).unwrap()
}

/// The requests that sent the last part.
async fn last_parts(server: &MockServer) -> usize {
    requests(server, "PUT", "/upload/drive/v3/files/F").await.iter().filter(|request| request.headers.get("content-range").is_some_and(|range| range == "bytes 3-5/6")).count()
}

#[tokio::test]
async fn an_upload_gone_on_with_after_a_restart_reads_the_item_again_before_its_last_part() {
    let server = MockServer::start().await;
    mount_root(&server).await;
    let (target, opened) = mount_upload_after_first_part(&server, file("F", "ROOT", "R2")).await;
    let restarted = drive(&server);
    assert_eq!(restarted.send_upload_part(&target, &opened, &part_of_abcdef(3, 3)).await.unwrap_err(), CloudError::ItemChanged, "a content written meanwhile");
    assert_eq!(requests(&server, "GET", "/drive/v3/files/F").await.len(), 2, "at the opening and before the last part");
    assert_eq!(last_parts(&server).await, 0, "the last part is not sent");
}

#[tokio::test]
async fn an_upload_gone_on_with_after_a_restart_ends_when_the_item_did_not_change() {
    let server = MockServer::start().await;
    mount_root(&server).await;
    let (target, opened) = mount_upload_after_first_part(&server, file("F", "ROOT", "R1")).await;
    let restarted = drive(&server);
    let UploadPartAnswer::Done(written) = restarted.send_upload_part(&target, &opened, &part_of_abcdef(3, 3)).await.unwrap() else { panic!("the last part ends the upload") };
    assert_eq!((written.item.item_id.as_str(), written.content.and_then(|content| content.content_tag)), ("F", Some(ContentTag::new("R2"))));
    assert_eq!(requests(&server, "GET", "/drive/v3/files/F").await.len(), 2, "at the opening and before the last part");
    assert_eq!(last_parts(&server).await, 1);
}

#[tokio::test]
async fn a_content_written_into_a_google_document_is_refused() {
    let server = MockServer::start().await;
    mount_root(&server).await;
    mount_file(&server, "S", sheet("S")).await;
    let drive = drive(&server);
    let target = UploadTarget::Existing { item: id("S"), precondition: precondition(&sheet("S"), None) };
    assert!(matches!(drive.send_empty_file(&target, 0).await.unwrap_err(), CloudError::Refused(_)));
    assert!(matches!(drive.open_upload(&target, 6, 0).await.unwrap_err(), CloudError::Refused(_)));
    assert!(server.received_requests().await.unwrap().iter().all(|request| request.method.as_str() == "GET"), "nothing sent");
}

#[tokio::test]
async fn a_thumbnail_is_fetched_with_the_token_at_the_size_asked() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/drive/v3/files/F")).and(query_param("fields", "id,thumbnailLink"))
        .respond_with(ok(json!({ "id": "F", "thumbnailLink": format!("{}/thumb/abc=s220", server.uri()) })))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/drive/v3/files/G")).and(query_param("fields", "id,thumbnailLink")).respond_with(ok(json!({ "id": "G" }))).mount(&server).await;
    Mock::given(method("GET")).and(path("/thumb/abc=s512")).and(header("authorization", "Bearer T")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"png".to_vec())).mount(&server).await;
    let drive = drive(&server);
    assert_eq!(drive.read_thumbnail(&id("F"), ThumbnailSize { pixels: 512 }).await.unwrap(), Thumbnail::Image(b"png".to_vec()));
    assert_eq!(drive.read_thumbnail(&id("G"), ThumbnailSize { pixels: 512 }).await.unwrap(), Thumbnail::None);
    assert_eq!(sized("https://lh3.googleusercontent.com/x", 64), "https://lh3.googleusercontent.com/x=s64");
}

#[tokio::test]
async fn a_web_page_is_read_with_the_items_id_as_google_answers_only_the_fields_asked() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/drive/v3/files/F")).and(query_param("fields", "id,webViewLink"))
        .respond_with(ok(json!({ "id": "F", "webViewLink": "https://drive.google.com/file/d/F/view" })))
        .mount(&server).await;
    let page = drive(&server).read_web_page(&id("F")).await.unwrap();
    assert_eq!(page.map(String::from), Some("https://drive.google.com/file/d/F/view".to_owned()));
}

