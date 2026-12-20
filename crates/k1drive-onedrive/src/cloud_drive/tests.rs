use std::sync::Arc;

use k1drive_cloud::{CloudChange, CloudItemKind, ContentHash, ItemTag, UploadProgress};
use k1drive_oauth::token::StaticToken;
use k1drive_proxy::http_client::HttpClient;
use serde_json::{json, Value};
use tokio::io::AsyncReadExt;
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;
use crate::drive::RetryPolicy;

fn drive(server: &MockServer) -> OneDrive {
    let base = Url::parse(&format!("{}/", server.uri())).unwrap();
    let client = DriveClient::new(base, Arc::new(StaticToken::new("T")), &HttpClient::direct())
        .with_retry(RetryPolicy { attempts: 3, default_wait: Duration::from_millis(10), max_wait: Duration::from_millis(50) });
    OneDrive::new(client)
}

/// A drive by its id, `b!D1`, on the same server.
fn other_drive(server: &MockServer) -> OneDrive {
    let base = Url::parse(&format!("{}/", server.uri())).unwrap();
    let client = DriveClient::new(base, Arc::new(StaticToken::new("T")), &HttpClient::direct())
        .with_retry(RetryPolicy { attempts: 3, default_wait: Duration::from_millis(10), max_wait: Duration::from_millis(50) })
        .with_drive(DriveId::new("b!D1").unwrap());
    OneDrive::new(client)
}

fn id(text: &str) -> CloudItemId {
    CloudItemId::new(text)
}

fn file(id: &str, etag: &str, ctag: &str) -> Value {
    json!({ "id": id, "name": format!("{id}.txt"), "size": 3, "eTag": etag, "cTag": ctag, "parentReference": {"id": "R", "driveId": "d0"}, "file": {} })
}

fn precondition(item: &str, cloud: &str, synced: &str) -> WritePrecondition {
    WritePrecondition { item_tag: Some(ItemTag::new(item)), cloud_content_tag: Some(ContentTag::new(cloud)), synced_content_tag: Some(ContentTag::new(synced)) }
}

async fn read_all(read: ContentRead) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut stream = read.stream;
    stream.read_to_end(&mut bytes).await.unwrap();
    bytes
}

/// Graph says the token reaches the drive `D0`.
async fn mount_drive(server: &MockServer) {
    Mock::given(method("GET")).and(path("/me/drive")).and(query_param("$select", "id"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "D0" })))
        .mount(server).await;
}

async fn count(server: &MockServer, method_name: &str, request_path: &str) -> usize {
    server.received_requests().await.unwrap().iter().filter(|request| request.method.as_str() == method_name && request.url.path() == request_path).count()
}

#[tokio::test]
async fn the_drive_and_who_signed_in_are_read_from_graph() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/me/drive")).and(query_param("$select", "id"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "ABC1" })))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/me/drive")).and(query_param("$select", "quota"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "quota": { "total": 10, "used": 4, "remaining": 6, "state": "nearing", "deleted": 1 } })))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/me/drive")).and(query_param("$select", "driveType"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "driveType": "personal" })))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/me")).and(header("authorization", "Bearer T"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "displayName": "Ann", "mail": "", "userPrincipalName": "ann@example.com" })))
        .mount(&server).await;
    let drive = drive(&server);
    assert_eq!(drive.read_drive_id().await.unwrap().as_str(), "abc1", "a personal drive's id in one letter case");
    assert_eq!(drive.read_identity().await.unwrap(), CloudIdentity { display_name: "Ann".into(), address: "ann@example.com".into(), kind: Some(AccountKind::Personal) });
    assert_eq!(drive.read_quota().await.unwrap(), Quota { total: 10, used: 4, remaining: Some(6), state: QuotaState::Nearing, in_recycle_bin: Some(1), in_other_services: None });
}

#[tokio::test]
async fn a_page_of_the_feed_is_its_changes_and_where_it_goes_on() {
    let server = MockServer::start().await;
    mount_drive(&server).await;
    let next = format!("{}/me/drive/root/delta?token=p2", server.uri());
    let done = format!("{}/me/drive/root/delta?token=d1", server.uri());
    Mock::given(method("GET")).and(path("/me/drive/root/delta")).and(query_param("token", "p2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": [{ "id": "X", "deleted": {} }], "@odata.deltaLink": done })))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/me/drive/root/delta"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": [{ "id": "R", "root": {}, "folder": {} }, file("F", "e", "c")], "@odata.nextLink": next })))
        .mount(&server).await;
    let drive = drive(&server);
    let first = drive.read_changes(&ChangeFeedFrom::Beginning).await.unwrap();
    assert!(matches!(&first.changes[..], [CloudChange::Root(_), CloudChange::Present(state)] if state.name == "F.txt"), "{:?}", first.changes);
    let ChangePageEnd::NextPage(cursor) = first.end else { panic!("{:?}", first.end) };
    let second = drive.read_changes(&ChangeFeedFrom::Cursor(cursor)).await.unwrap();
    assert_eq!(second.changes, vec![CloudChange::Removed(id("X"))]);
    assert_eq!(second.end, ChangePageEnd::UpToDate(ChangeCursor::new(done)));
    let CloudChange::Root(root) = &first.changes[0] else { unreachable!() };
    assert_eq!(root.item.drive_id.as_str(), "d0", "the root names no drive: it is the token's");
    assert_eq!(count(&server, "GET", "/me/drive").await, 1, "the drive is read once, when an answer first needs it");
}

#[tokio::test]
async fn an_item_is_read_by_its_id_and_by_its_name_and_none_is_nothing_there() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/me/drive/items/F")).respond_with(ResponseTemplate::new(200).set_body_json(file("F", "e", "c"))).mount(&server).await;
    Mock::given(method("GET")).and(path("/me/drive/items/G")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "G", "deleted": {} }))).mount(&server).await;
    Mock::given(method("GET")).and(path("/me/drive/items/R:/F.txt")).respond_with(ResponseTemplate::new(200).set_body_json(file("F", "e", "c"))).mount(&server).await;
    Mock::given(method("GET")).and(path("/me/drive/items/R:/none.txt")).respond_with(ResponseTemplate::new(404).set_body_json(json!({ "error": { "code": "itemNotFound" } }))).mount(&server).await;
    let drive = drive(&server);
    let read = drive.read_item(&id("F")).await.unwrap();
    assert_eq!((read.kind, read.item_tag), (CloudItemKind::File, Some(ItemTag::new("e"))));
    assert_eq!(drive.read_item(&id("G")).await, Err(CloudError::NotFound), "a removed item is not there");
    assert_eq!(drive.read_child(&id("R"), "F.txt").await.unwrap().map(|state| state.item.item_id), Some(id("F")));
    assert_eq!(drive.read_child(&id("R"), "none.txt").await, Ok(None));
}

#[tokio::test]
async fn a_content_is_read_with_its_tag_and_hash_and_an_expired_address_is_asked_again() {
    let server = MockServer::start().await;
    let hash = QuickXor::new().finish_base64();
    let with_address = |address: &str| {
        let mut item = file("F", "e", "c");
        item["@microsoft.graph.downloadUrl"] = json!(format!("{}{address}", server.uri()));
        item["file"] = json!({ "hashes": { "quickXorHash": hash } });
        item
    };
    Mock::given(method("GET")).and(path("/me/drive/items/F")).respond_with(ResponseTemplate::new(200).set_body_json(with_address("/dl/old"))).up_to_n_times(1).with_priority(1).mount(&server).await;
    Mock::given(method("GET")).and(path("/me/drive/items/F")).respond_with(ResponseTemplate::new(200).set_body_json(with_address("/dl/new"))).with_priority(2).mount(&server).await;
    Mock::given(method("GET")).and(path("/dl/old")).respond_with(ResponseTemplate::new(403)).mount(&server).await;
    Mock::given(method("GET")).and(path("/dl/new")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"abc".to_vec())).mount(&server).await;
    let read = drive(&server).read_content(&id("F"), ByteRange::WHOLE).await.unwrap();
    assert_eq!((read.served_from, read.size, read.content_tag.clone(), read.hash.clone()), (0, Some(3), Some(ContentTag::new("c")), Some(ContentHash::new(hash))));
    assert_eq!(read_all(read).await, b"abc");
    assert_eq!(count(&server, "GET", "/me/drive/items/F").await, 2, "the item read again for a fresh address");
}

#[tokio::test]
async fn a_range_is_read_from_the_address_kept_and_one_that_fails_is_asked_afresh() {
    let server = MockServer::start().await;
    let mut item = file("F", "e", "c");
    item["@microsoft.graph.downloadUrl"] = json!(format!("{}/dl/f", server.uri()));
    Mock::given(method("GET")).and(path("/me/drive/items/F")).respond_with(ResponseTemplate::new(200).set_body_json(item)).mount(&server).await;
    Mock::given(method("GET")).and(path("/dl/f")).and(header("range", "bytes=1-2")).respond_with(ResponseTemplate::new(206).insert_header("content-range", "bytes 1-2/3").set_body_bytes(b"bc".to_vec())).mount(&server).await;
    let drive = drive(&server);
    let range = ByteRange { from: 1, end: Some(3) };
    for _ in 0..2 {
        let read = drive.read_content_range(&id("F"), range).await.unwrap();
        assert_eq!((read.served_from, read.size, read.content_tag.clone()), (1, None, None), "a range says nothing of the content");
        assert_eq!(read_all(read).await, b"bc");
    }
    assert_eq!(count(&server, "GET", "/me/drive/items/F").await, 1, "the address is kept");
    drive.forget_content_range(&id("F"));
    drive.read_content_range(&id("F"), range).await.unwrap();
    assert_eq!(count(&server, "GET", "/me/drive/items/F").await, 2, "a forgotten address is asked afresh");
}

#[tokio::test]
async fn each_write_is_guarded_as_its_kind_says_and_answers_the_items_state() {
    let server = MockServer::start().await;
    mount_drive(&server).await;
    Mock::given(method("PATCH")).and(path("/me/drive/items/F")).and(header("if-match", "e1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(file("F", "e2", "c1"))).mount(&server).await;
    Mock::given(method("DELETE")).and(path("/me/drive/items/F")).and(header("if-match", "e1")).respond_with(ResponseTemplate::new(204)).mount(&server).await;
    Mock::given(method("PUT")).and(path("/me/drive/items/F/content")).and(header("if-match", "c-cloud"))
        .respond_with(ResponseTemplate::new(200).set_body_json(file("F", "e3", "c3"))).mount(&server).await;
    Mock::given(method("PATCH")).and(path("/me/drive/items/F")).and(header("if-match", "e3"))
        .respond_with(ResponseTemplate::new(200).set_body_json(file("F", "e4", "c3"))).mount(&server).await;
    Mock::given(method("POST")).and(path("/me/drive/items/R/children"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": "D", "name": "d", "eTag": "e", "folder": { "childCount": 0 }, "parentReference": { "id": "R" } }))).mount(&server).await;
    let drive = drive(&server);
    let planned = precondition("e1", "c-cloud", "c-synced");
    let to = ItemMove { name: Some("b.txt".into()), parent: None, mtime: None };
    assert_eq!(drive.move_item(&id("F"), &to, &planned).await.unwrap().item_tag, Some(ItemTag::new("e2")));
    drive.remove_item(&id("F"), &planned).await.unwrap();
    let emptied = drive.send_empty_file(&UploadTarget::Existing { item: id("F"), precondition: planned }, 0).await.unwrap();
    assert_eq!(emptied.item_tag, Some(ItemTag::new("e4")), "the content by the cloud's cTag, then its time by the new eTag");
    let made = drive.make_directory(&id("R"), "d", None).await.unwrap();
    assert_eq!((made.kind, made.child_count, made.item.drive_id.as_str()), (CloudItemKind::Directory, Some(0), "d0"));
}

#[tokio::test]
async fn a_write_whose_drive_cannot_be_read_after_it_is_uncertain() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/me/drive")).respond_with(ResponseTemplate::new(403).set_body_json(json!({ "error": { "code": "accessDenied" } }))).mount(&server).await;
    Mock::given(method("POST")).and(path("/me/drive/items/R/children"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": "D", "name": "d", "folder": {}, "parentReference": { "id": "R" } }))).mount(&server).await;
    let made = drive(&server).make_directory(&id("R"), "d", None).await;
    assert!(matches!(made, Err(CloudError::Transient(_))), "the directory is made; only its drive is not known: {made:?}");
}

#[tokio::test]
async fn an_upload_goes_by_parts_and_says_where_the_session_stands() {
    let server = MockServer::start().await;
    let session = format!("{}/up/s1", server.uri());
    let unit = crate::drive::FRAGMENT_UNIT;
    let size = unit + 1;
    Mock::given(method("POST")).and(path("/me/drive/items/R:/a.bin:/createUploadSession"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "uploadUrl": session, "expirationDateTime": "2099-01-01T00:00:00Z" }))).mount(&server).await;
    Mock::given(method("PUT")).and(path("/up/s1")).and(header("content-range", format!("bytes 0-{}/{size}", unit - 1).as_str()))
        .respond_with(ResponseTemplate::new(202).set_body_json(json!({ "nextExpectedRanges": [format!("{unit}-")], "expirationDateTime": "2099-01-02T00:00:00Z" }))).mount(&server).await;
    Mock::given(method("GET")).and(path("/up/s1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "nextExpectedRanges": [format!("{unit}-{unit}")] }))).mount(&server).await;
    Mock::given(method("PUT")).and(path("/up/s1")).and(header("content-range", format!("bytes {unit}-{unit}/{size}").as_str()))
        .respond_with(ResponseTemplate::new(201).set_body_json(file("A", "e", "c"))).mount(&server).await;
    let drive = drive(&server);
    let target = UploadTarget::NewFile { parent: id("R"), name: "a.bin".into(), requested_id: None };
    let opened = drive.open_upload(&target, size, 0).await.unwrap();
    assert_eq!(opened.address, session);
    let content: Arc<dyn k1drive_cloud::UploadContent> = Arc::new(bytes::Bytes::from([vec![7; unit as usize], b"c".to_vec()].concat()));
    let first = drive.send_upload_part(&target, &opened, &UploadPart::new(Arc::clone(&content), 0, unit).unwrap()).await.unwrap();
    assert_eq!(first, UploadPartAnswer::More(UploadProgress { next_offset: unit, expires_at: Some(4_070_995_200) }));
    assert_eq!(drive.read_upload_progress(&opened).await.unwrap(), UploadPartAnswer::More(UploadProgress { next_offset: unit, expires_at: None }));
    let UploadPartAnswer::Done(state) = drive.send_upload_part(&target, &opened, &UploadPart::new(content, unit, 1).unwrap()).await.unwrap() else { panic!("not done") };
    assert_eq!(state.item.item_id, id("A"));
}

#[tokio::test]
async fn a_refused_write_is_its_cloud_error() {
    let server = MockServer::start().await;
    let refused = |status: u16, code: &str| ResponseTemplate::new(status).set_body_json(json!({ "error": { "code": code, "message": "no" } }));
    Mock::given(method("PATCH")).and(path("/me/drive/items/F")).respond_with(refused(412, "resourceModified")).mount(&server).await;
    Mock::given(method("POST")).and(path("/me/drive/items/R/children")).respond_with(refused(409, "nameAlreadyExists")).mount(&server).await;
    Mock::given(method("DELETE")).and(path("/me/drive/items/F")).respond_with(refused(423, "resourceLocked")).mount(&server).await;
    Mock::given(method("DELETE")).and(path("/me/drive/items/D")).respond_with(refused(507, "quotaLimitReached")).mount(&server).await;
    let drive = drive(&server);
    let planned = precondition("e", "c", "c");
    assert_eq!(drive.move_item(&id("F"), &ItemMove::default(), &planned).await, Err(CloudError::ItemChanged));
    assert_eq!(drive.make_directory(&id("R"), "d", None).await, Err(CloudError::NameTaken));
    assert_eq!(drive.remove_item(&id("F"), &planned).await, Err(CloudError::Locked));
    assert_eq!(drive.remove_directory(&id("D")).await, Err(CloudError::NoSpace));
}

#[tokio::test]
async fn a_thumbnail_refused_at_512_pixels_is_asked_at_graphs_large_size() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/me/drive/items/F/thumbnails/0/c512x512/content")).respond_with(ResponseTemplate::new(406)).mount(&server).await;
    Mock::given(method("GET")).and(path("/me/drive/items/F/thumbnails/0/large/content")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"jpeg".to_vec())).mount(&server).await;
    Mock::given(method("GET")).and(path("/me/drive/items/G/thumbnails/0/c512x512/content")).respond_with(ResponseTemplate::new(400)).mount(&server).await;
    let drive = drive(&server);
    assert_eq!(drive.read_thumbnail(&id("F"), ThumbnailSize { pixels: 512 }).await, Ok(Thumbnail::Image(b"jpeg".to_vec())));
    assert!(matches!(drive.read_thumbnail(&id("G"), ThumbnailSize { pixels: 512 }).await, Ok(Thumbnail::Refused(status)) if status.starts_with("400")));
}

#[tokio::test]
async fn a_files_revisions_are_listed_and_one_is_restored_guarded() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/me/drive/items/F/versions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": [{ "id": "2.0", "size": 3, "lastModifiedDateTime": "2024-05-01T10:00:00Z", "lastModifiedBy": { "user": { "displayName": "Ann" } } }] })))
        .mount(&server).await;
    Mock::given(method("POST")).and(path("/me/drive/items/F/versions/1.0/restoreVersion")).and(header("if-match", "e1")).respond_with(ResponseTemplate::new(204)).mount(&server).await;
    let drive = drive(&server);
    let revisions = drive.list_revisions(&id("F")).await.unwrap();
    assert_eq!(revisions, vec![FileRevision { id: RevisionId::new("2.0"), modified_at: Some(1_714_557_600), modified_by: Some("Ann".into()), size: Some(3) }]);
    drive.restore_revision(&id("F"), &RevisionId::new("1.0"), &precondition("e1", "c", "c")).await.unwrap();
}

#[tokio::test]
async fn an_items_page_and_the_roots_are_each_one_request() {
    let server = MockServer::start().await;
    for (route, answer) in [
        ("/me/drive/items/F", json!({ "id": "F", "webUrl": "https://onedrive.example/f" })),
        ("/me/drive/root", json!({ "id": "R", "webUrl": "https://onedrive.example/root" })),
        ("/me/drive/items/E", json!({ "id": "E", "webUrl": "" })),
    ] {
        Mock::given(method("GET")).and(path(route)).respond_with(ResponseTemplate::new(200).set_body_json(answer)).mount(&server).await;
    }
    let drive = drive(&server);
    assert_eq!(drive.read_web_page(&id("F")).await.unwrap().map(String::from).as_deref(), Some("https://onedrive.example/f"));
    assert_eq!(drive.read_root_web_page().await.unwrap().map(String::from).as_deref(), Some("https://onedrive.example/root"));
    assert_eq!(drive.read_web_page(&id("E")).await, Ok(None), "an empty address is none");
    assert_eq!(server.received_requests().await.unwrap().len(), 3, "the root's page is asked of the root itself, not by its id");
}

const NOTEBOOK_PAGE: &str = "https://onedrive.live.com/personal/d0/_layouts/15/doc.aspx?resid=N&cid=d0";

/// The OneNote notebook `N`, `name`, under the tag `etag`, as Graph answers it.
fn notebook(name: &str, etag: &str) -> Value {
    json!({
        "id": "N", "name": name, "eTag": etag, "size": 22522, "package": { "type": "oneNote" }, "folder": { "childCount": 2 },
        "parentReference": { "id": "R", "driveId": "d0" }, "webUrl": NOTEBOOK_PAGE,
        "fileSystemInfo": { "lastModifiedDateTime": "2026-12-18T16:15:08Z" }
    })
}

#[tokio::test]
async fn a_notebook_is_read_as_the_file_that_opens_it_and_moved_and_removed_as_any_item() {
    let server = MockServer::start().await;
    mount_drive(&server).await;
    Mock::given(method("GET")).and(path("/me/drive/items/N")).respond_with(ResponseTemplate::new(200).set_body_json(notebook("Notes", "e1"))).mount(&server).await;
    Mock::given(method("GET")).and(path("/me/drive/items/G")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "G", "deleted": {}, "package": { "type": "oneNote" }, "webUrl": NOTEBOOK_PAGE }))).mount(&server).await;
    Mock::given(method("GET")).and(path("/me/drive/items/D")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "D", "name": "d", "folder": {}, "webUrl": "https://onedrive.example/d" }))).mount(&server).await;
    Mock::given(method("PATCH")).and(path("/me/drive/items/N")).and(header("if-match", "e1")).and(body_partial_json(json!({ "name": "Plans", "parentReference": { "id": "P" } })))
        .respond_with(ResponseTemplate::new(200).set_body_json(notebook("Plans", "e2"))).mount(&server).await;
    Mock::given(method("DELETE")).and(path("/me/drive/items/N")).and(header("if-match", "e2")).respond_with(ResponseTemplate::new(204)).mount(&server).await;
    let drive = drive(&server);
    let bytes = k1drive_cloud::web_link::bytes_of(NOTEBOOK_PAGE);
    let mut hasher = QuickXor::new();
    ContentHasher::update(&mut hasher, &bytes);
    let hash = ContentHasher::finish(&hasher);

    let read = drive.read_item(&id("N")).await.unwrap();
    assert_eq!((read.item.item_id.as_str(), read.kind, read.name.as_str(), read.web_link_extension.as_deref()), ("N", CloudItemKind::File, "Notes", Some(".onenote.html")));
    assert_eq!(read.content.unwrap().hash, Some(hash.clone()));
    let whole = drive.read_content(&id("N"), ByteRange::WHOLE).await.unwrap();
    assert_eq!((whole.size, whole.hash.clone(), whole.content_tag.clone()), (Some(bytes.len() as u64), Some(hash), None));
    assert_eq!(read_all(whole).await, bytes, "the link to its page, not the notebook's files");
    let part = drive.read_content_range(&id("N"), ByteRange { from: 10, end: Some(20) }).await.unwrap();
    assert_eq!(part.served_from, 10);
    assert_eq!(read_all(part).await, bytes[10..20]);
    assert_eq!(drive.read_web_page(&id("N")).await.unwrap().map(String::from).as_deref(), Some(NOTEBOOK_PAGE));
    for none in ["G", "D"] {
        assert_eq!(drive.read_content(&id(none), ByteRange::WHOLE).await.err(), Some(CloudError::NotFound), "a notebook removed, and a directory: {none}");
        assert_eq!(drive.read_content_range(&id(none), ByteRange::WHOLE).await.err(), Some(CloudError::NotFound), "{none}");
    }

    let to = ItemMove { name: Some("Plans".into()), parent: Some(id("P")), mtime: None };
    let moved = drive.move_item(&id("N"), &to, &precondition("e1", "c", "c")).await.unwrap();
    assert_eq!((moved.item.item_id.as_str(), moved.name.as_str(), moved.kind, moved.web_link_extension.as_deref()), ("N", "Plans", CloudItemKind::File, Some(".onenote.html")));
    drive.remove_item(&id("N"), &precondition("e2", "c", "c")).await.unwrap();
    assert_eq!(count(&server, "DELETE", "/me/drive/items/N").await, 1, "the notebook, with all it holds, to the recycle bin");
}

/// The kind of account is its own drive's type: `business` is an organization's; another type,
/// one Graph leaves out and one that cannot be read say none, and who signed in is read all the
/// same.
#[tokio::test]
async fn the_kind_of_account_is_its_own_drives_type() {
    for (answer, kind) in [(Some("business"), Some(AccountKind::Organization)), (Some("documentLibrary"), None), (Some(""), None), (None, None)] {
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/me"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "displayName": "Ann", "mail": "ann@contoso.com" })))
            .mount(&server).await;
        if let Some(drive_type) = answer {
            Mock::given(method("GET")).and(path("/me/drive")).and(query_param("$select", "driveType"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "driveType": drive_type })))
                .mount(&server).await;
        }
        let identity = other_drive(&server).read_identity().await.unwrap();
        assert_eq!(identity, CloudIdentity { display_name: "Ann".into(), address: "ann@contoso.com".into(), kind }, "{answer:?}");
    }
}

/// A drive by its id sends every request under `drives/{id}/`, knows its drive without asking,
/// and its quota and root are its own; a drive the token does not reach is a refusal.
#[tokio::test]
async fn a_drive_by_its_id_is_asked_under_its_own_address() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/drives/b!D1/items/I!1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "I!1", "name": "a.txt", "size": 3, "eTag": "e", "cTag": "c", "file": {}, "parentReference": { "id": "P" } })))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/drives/b!D1/items/P:/b.txt"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({ "error": { "code": "itemNotFound" } })))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/drives/b!D1/root/delta"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": [{ "id": "R", "root": {}, "folder": {} }], "@odata.deltaLink": format!("{}/drives/b!D1/root/delta?token=d", server.uri()) })))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/drives/b!D1")).and(query_param("$select", "quota"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "quota": { "total": 10, "used": 1, "state": "normal" } })))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/drives/b!D1/root"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "R", "root": {}, "folder": {}, "webUrl": "https://contoso.sharepoint.com/sites/s/Shared%20Documents" })))
        .mount(&server).await;
    Mock::given(method("DELETE")).and(path("/drives/b!D1/items/I!1"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server).await;
    let drive = other_drive(&server);
    let item = drive.read_item(&id("I!1")).await.unwrap();
    assert_eq!(item.item.drive_id.as_str(), "b!D1", "an answer that names no drive is of this one");
    assert!(drive.read_child(&id("P"), "b.txt").await.unwrap().is_none());
    let page = drive.read_changes(&ChangeFeedFrom::Beginning).await.unwrap();
    assert!(matches!(page.changes.as_slice(), [CloudChange::Root(root)] if root.item.drive_id.as_str() == "b!D1"));
    assert_eq!(drive.read_quota().await.unwrap().total, 10);
    assert!(drive.read_root_web_page().await.unwrap().is_some());
    drive.remove_item(&id("I!1"), &precondition("e", "c", "c")).await.unwrap();
    // What the mocks do not answer is answered 404: only where it was asked matters.
    let _ = drive.read_content(&id("I!1"), ByteRange { from: 0, end: None }).await;
    let _ = drive.move_item(&id("I!1"), &ItemMove { name: Some("c.txt".into()), parent: None, mtime: None }, &precondition("e", "c", "c")).await;
    let _ = drive.open_upload(&UploadTarget::NewFile { parent: id("P"), name: "d.bin".into(), requested_id: None }, 10, 0).await;
    let _ = drive.read_thumbnail(&id("I!1"), ThumbnailSize { pixels: 512 }).await;
    let _ = drive.list_revisions(&id("I!1")).await;
    let _ = drive.read_web_page(&id("I!1")).await;
    let _ = DriveClient::new(Url::parse(&format!("{}/", server.uri())).unwrap(), Arc::new(StaticToken::new("T")), &HttpClient::direct()).with_drive(DriveId::new("b!D1").unwrap()).socket_endpoint().await;
    let asked: Vec<(String, String)> = server.received_requests().await.unwrap().iter().map(|request| (request.method.to_string(), request.url.path().to_owned())).collect();
    assert!(asked.iter().all(|(_, path)| path.starts_with("/drives/b!D1/") || path == "/drives/b!D1"), "nothing is asked of the account's own drive: {asked:?}");
    for (verb, end) in [("PATCH", "/items/I!1"), ("POST", "/items/P:/d.bin:/createUploadSession"), ("GET", "/items/I!1/thumbnails"), ("GET", "/items/I!1/versions"), ("GET", "/root/subscriptions/socketIo")] {
        assert!(asked.iter().any(|(method, path)| method == verb && path.contains(end)), "{verb} {end} under the drive's own address: {asked:?}");
    }

    let refused = MockServer::start().await;
    Mock::given(method("GET")).and(path("/drives/b!D1")).and(query_param("$select", "id"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({ "error": { "code": "accessDenied" } })))
        .mount(&refused).await;
    assert!(matches!(other_drive(&refused).read_drive_id().await, Err(CloudError::Failed(_))), "a drive the token does not reach is refused, as any read");
}

/// A shared folder's feed is Graph's delta of that folder in its own drive, asked with the
/// header that has a listing name shortcuts, as the drive's own feed is.
#[tokio::test]
async fn a_folders_feed_is_its_delta_with_the_shortcuts_header() {
    let server = MockServer::start().await;
    let done = format!("{}/drives/b!D1/items/T!1/delta?token=d", server.uri());
    Mock::given(method("GET")).and(path("/drives/b!D1/items/T!1/delta")).and(header("prefer", "Include-Feature=AddToOneDrive"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": [
            { "id": "T!1", "name": "shared_test", "folder": {}, "parentReference": { "id": "O!root", "driveId": "B!D1" } },
            { "id": "T!2", "name": "a.txt", "size": 3, "file": {}, "parentReference": { "id": "T!1", "driveId": "b!D1" } },
            { "id": "T!3", "deleted": {} }
        ], "@odata.deltaLink": done })))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/me/drive/root/delta")).and(header("prefer", "Include-Feature=AddToOneDrive"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": [], "@odata.deltaLink": format!("{}/me/drive/root/delta?token=d", server.uri()) })))
        .mount(&server).await;
    let page = other_drive(&server).read_folder_changes(&id("T!1"), &ChangeFeedFrom::Beginning).await.unwrap();
    let [CloudChange::Present(folder), CloudChange::Present(file), CloudChange::Removed(gone)] = page.changes.as_slice() else { panic!("{:?}", page.changes) };
    assert_eq!((folder.item.item_id.as_str(), folder.parent.as_ref().map(|parent| parent.item_id.as_str())), ("T!1", Some("O!root")), "the folder's own entry, its parent outside");
    assert_eq!((file.parent.as_ref().unwrap().item_id.as_str(), gone.as_str()), ("T!1", "T!3"));
    assert_eq!(page.end, ChangePageEnd::UpToDate(ChangeCursor::new(done)));
    drive(&server).read_changes(&ChangeFeedFrom::Beginning).await.unwrap();
}

/// The person's rights are those of the permissions that name their address, in any case:
/// `write` or `owner` to change, else `read`; none naming them is unknown. The owner is the name
/// the permission `owner` gives. `/me` is read once.
#[tokio::test]
async fn an_items_access_is_what_the_permissions_naming_the_person_allow() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "displayName": "K", "userPrincipalName": "KartasDrive@outlook.com" })))
        .mount(&server).await;
    let entries = |roles: &str, email: Option<&str>| match email {
        Some(email) => json!({ "roles": [roles], "grantedToIdentitiesV2": [{ "siteUser": { "email": email } }] }),
        None => json!({ "roles": [roles], "link": { "scope": "anonymous" } }),
    };
    let owner = json!({ "roles": ["owner"], "grantedToV2": { "siteUser": { "email": "owner@outlook.com", "displayName": "Owner" } } });
    for (item, permissions, access) in [
        ("W", vec![entries("write", Some("kartasdrive@outlook.com")), owner.clone()], ItemAccess::Write),
        ("R", vec![entries("read", Some("kartasdrive@outlook.com")), owner.clone()], ItemAccess::Read),
        ("U", vec![entries("read", None), owner.clone()], ItemAccess::Unknown),
    ] {
        Mock::given(method("GET")).and(path(format!("/drives/b!D1/items/{item}/permissions")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": permissions })))
            .mount(&server).await;
        let drive = other_drive(&server);
        assert_eq!(drive.read_access(&id(item)).await.unwrap(), ItemShare { access, owner: Some("Owner".into()) }, "{item}");
    }
    let drive = other_drive(&server);
    drive.read_access(&id("W")).await.unwrap();
    drive.read_access(&id("R")).await.unwrap();
    assert_eq!(count(&server, "GET", "/me").await, 4, "once per drive: three drives, then one asked twice");
}
