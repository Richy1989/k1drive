//! The fake against Google Drive's implementation: what the daemon's tests and the VM suite
//! rely on it answering.

use std::sync::Arc;

use bytes::Bytes;
use k1drive_cloud::{
    ByteRange, ChangeFeedFrom, ChangePageEnd, CloudChange, CloudDrive, CloudError, CloudItemId, CloudItemState, ItemMove, QuotaState, UploadPart, UploadPartAnswer, UploadTarget, WritePrecondition,
};
use tokio::io::AsyncReadExt;

use super::*;

/// The part of `content` from `offset` to its end.
fn part_of(content: &'static [u8], offset: u64) -> UploadPart {
    UploadPart::new(Arc::new(Bytes::from_static(content)), offset, content.len() as u64 - offset).unwrap()
}

fn id(text: &str) -> CloudItemId {
    CloudItemId::new(text)
}

/// Every page of the feed from `from` on, to the page that says it is up to date: the
/// changes, and the cursor after them.
async fn read_feed(drive: &dyn CloudDrive, from: ChangeFeedFrom) -> (Vec<CloudChange>, ChangeFeedFrom) {
    let (mut changes, mut from) = (Vec::new(), from);
    loop {
        let page = drive.read_changes(&from).await.expect("a page of the feed");
        changes.extend(page.changes);
        match page.end {
            ChangePageEnd::NextPage(cursor) => from = ChangeFeedFrom::Cursor(cursor),
            ChangePageEnd::UpToDate(cursor) => return (changes, ChangeFeedFrom::Cursor(cursor)),
        }
    }
}

/// The names the changes say are there, sorted; a removal as `-<id>`.
fn names(changes: &[CloudChange]) -> Vec<String> {
    let mut names: Vec<String> = changes
        .iter()
        .filter_map(|change| match change {
            CloudChange::Root(_) => None,
            CloudChange::Present(state) => Some(state.name.clone()),
            CloudChange::Removed(item) | CloudChange::Unread(item) | CloudChange::Listed { folder: item, .. } => Some(format!("-{}", item.as_str())),
        })
        .collect();
    names.sort();
    names
}

/// The precondition of a write to the item as `state` says it is.
fn as_read(state: &CloudItemState) -> WritePrecondition {
    WritePrecondition { item_tag: state.item_tag.clone(), cloud_content_tag: None, synced_content_tag: None }
}

async fn content_of(drive: &dyn CloudDrive, item: &CloudItemId, range: ByteRange) -> Vec<u8> {
    let mut bytes = Vec::new();
    drive.read_content(item, range).await.expect("the content").stream.read_to_end(&mut bytes).await.expect("its bytes");
    bytes
}

#[tokio::test]
async fn a_full_listing_walks_my_drive_and_the_feed_then_brings_each_change() {
    let fake = FakeGoogleDrive::start().await;
    fake.with(|drive| {
        drive.add_folder("D", ROOT, "Docs");
        drive.add_file("A", "D", "a.txt", b"one");
        drive.add_file("B", ROOT, "b.txt", b"two");
        drive.add_file("T", ROOT, "gone.txt", b"three");
        drive.set_trashed("T", true);
    });
    let drive = fake.drive();
    let (changes, cursor) = read_feed(drive.as_ref(), ChangeFeedFrom::Beginning).await;
    assert!(matches!(changes.first(), Some(CloudChange::Root(_))), "the walk begins at the root");
    assert_eq!(names(&changes), ["Docs", "a.txt", "b.txt"], "nothing of the trash");

    fake.with(|drive| {
        drive.edit("A", b"one more");
        drive.rename("B", "D", "b2.txt");
    });
    let (changes, cursor) = read_feed(drive.as_ref(), cursor).await;
    assert_eq!(names(&changes), ["a.txt", "b2.txt"]);
    let edited = changes.iter().find_map(|change| match change {
        CloudChange::Present(state) if state.name == "a.txt" => state.content.clone(),
        _ => None,
    });
    assert_eq!(edited.map(|content| (content.size, content.hash)), Some((Some(8), Some(Md5Hasher::of(b"one more")))));

    fake.with(|drive| {
        drive.set_trashed("D", true);
        drive.add_file("C", ROOT, "c.txt", b"new");
        drive.delete("C");
    });
    let (changes, _) = read_feed(drive.as_ref(), cursor).await;
    // A folder trashed takes what is in it; a trashed item is a removal to the daemon, and
    // one gone for good is said removed.
    assert_eq!(names(&changes), ["-A", "-B", "-C", "-D"]);
}

#[tokio::test]
async fn a_new_item_is_made_with_a_requested_id_and_a_create_again_with_it_answers_the_item() {
    let fake = FakeGoogleDrive::start().await;
    let drive = fake.drive();
    let asked = drive.request_item_id().await.unwrap().expect("Google takes a requested id");
    let made = drive.make_directory(&id(ROOT), "New", Some(&asked)).await.expect("the folder is made");
    assert_eq!(made.item.item_id, asked);
    let again = drive.make_directory(&id(ROOT), "New", Some(&asked)).await.expect("a lost answer's retry answers the item");
    assert_eq!(again.item.item_id, asked);
    assert_eq!(fake.with(|drive| drive.paths()), ["New"], "no second folder");

    let file_id = drive.request_item_id().await.unwrap().unwrap();
    let target = UploadTarget::NewFile { parent: asked.clone(), name: "empty.txt".into(), requested_id: Some(file_id.clone()) };
    let sent = drive.send_empty_file(&target, 1_700_000_500).await.expect("the empty file is made");
    assert_eq!((sent.item.item_id.clone(), sent.content.as_ref().map(|content| content.size)), (file_id, Some(Some(0))));
    assert_eq!(sent.content.and_then(|content| content.hash), Some(Md5Hasher::of(b"")), "an empty file has the hash of no bytes");
    let refused = drive.make_directory(&id(ROOT), "x", Some(&id("never-asked"))).await;
    assert!(matches!(refused, Err(CloudError::Refused(_))), "an id Google did not give: {refused:?}");
}

#[tokio::test]
async fn an_upload_session_makes_its_file_at_the_last_part_and_answers_a_status_query_after_it() {
    let fake = FakeGoogleDrive::start().await;
    let drive = fake.drive();
    let target = UploadTarget::NewFile { parent: id(ROOT), name: "big.bin".into(), requested_id: None };
    let session = drive.open_upload(&target, 6, 1_700_000_600).await.expect("a session");
    let first = drive.send_upload_part(&target, &session, &UploadPart::new(Arc::new(Bytes::from_static(b"abcdef")), 0, 3).unwrap()).await.unwrap();
    assert!(matches!(first, UploadPartAnswer::More(progress) if progress.next_offset == 3));
    assert_eq!(fake.with(|drive| drive.paths()), Vec::<String>::new(), "no file before the last part");
    assert!(matches!(drive.read_upload_progress(&session).await.unwrap(), UploadPartAnswer::More(progress) if progress.next_offset == 3));

    let UploadPartAnswer::Done(made) = drive.send_upload_part(&target, &session, &part_of(b"abcdef", 3)).await.unwrap() else { panic!("the last part makes the file") };
    assert_eq!((made.name.as_str(), made.content.as_ref().map(|content| content.mtime)), ("big.bin", Some(1_700_000_600)));
    assert_eq!(drive.read_upload_progress(&session).await.unwrap(), UploadPartAnswer::Done(made.clone()), "a lost answer of the last part is read from the session");
    assert_eq!(content_of(drive.as_ref(), &made.item.item_id, ByteRange::WHOLE).await, b"abcdef");

    fake.with(|drive| drive.expire_sessions());
    let ended = drive.open_upload(&target, 4, 0).await.unwrap();
    fake.with(|drive| drive.expire_sessions());
    let answer = drive.send_upload_part(&target, &ended, &part_of(b"wxyz", 0)).await;
    assert!(matches!(answer, Err(CloudError::UploadSessionEnded)), "{answer:?}");
}

#[tokio::test]
async fn a_download_is_ranged_and_a_document_reads_as_its_page() {
    let fake = FakeGoogleDrive::start().await;
    fake.with(|drive| {
        drive.add_file("F", ROOT, "f.txt", b"0123456789");
        drive.add_document("S", ROOT, "Budget", SHEET);
    });
    let drive = fake.drive();
    assert_eq!(content_of(drive.as_ref(), &id("F"), ByteRange { from: 2, end: Some(5) }).await, b"234");
    assert_eq!(content_of(drive.as_ref(), &id("F"), ByteRange { from: 7, end: None }).await, b"789");
    let sheet = drive.read_item(&id("S")).await.unwrap();
    assert_eq!(sheet.web_link_extension.as_deref(), Some(".gsheet.html"));
    let page = String::from_utf8(content_of(drive.as_ref(), &id("S"), ByteRange::WHOLE).await).unwrap();
    assert!(page.contains("https://docs.google.com/spreadsheets/d/S/edit"), "{page}");
    let range = drive.read_content_range(&id("S"), ByteRange { from: 0, end: Some(15) }).await;
    assert!(range.is_ok(), "a range of a document is read from its page after Google's refusal: {:?}", range.err());
}

#[tokio::test]
async fn two_items_of_one_name_are_both_listed_and_a_read_by_name_finds_the_first_made() {
    let fake = FakeGoogleDrive::start().await;
    fake.with(|drive| {
        drive.add_file("A", ROOT, "Report.docx", b"first");
        drive.add_file("B", ROOT, "Report.docx", b"second");
        drive.add_file("Q", ROOT, "it's.txt", b"quoted");
    });
    let drive = fake.drive();
    let (changes, _) = read_feed(drive.as_ref(), ChangeFeedFrom::Beginning).await;
    assert_eq!(names(&changes), ["Report.docx", "Report.docx", "it's.txt"]);
    let found = drive.read_child(&id(ROOT), "Report.docx").await.unwrap().expect("one of the two");
    assert_eq!(found.item.item_id, id("A"));
    assert_eq!(fake.with(|drive| drive.at("Report.docx").map(|file| file.id.clone())), Some("A".into()), "the fake's own lookup agrees");
    let quoted = drive.read_child(&id(ROOT), "it's.txt").await.unwrap().expect("a name with a quote");
    assert_eq!(quoted.item.item_id, id("Q"));
    assert_eq!(drive.read_child(&id(ROOT), "none").await.unwrap(), None);
}

#[tokio::test]
async fn a_move_renames_and_moves_and_a_removal_trashes() {
    let fake = FakeGoogleDrive::start().await;
    fake.with(|drive| {
        drive.add_folder("D", ROOT, "Docs");
        drive.add_file("F", ROOT, "f.txt", b"x");
    });
    let drive = fake.drive();
    let read = drive.read_item(&id("F")).await.unwrap();
    let to = ItemMove { name: Some("g.txt".into()), parent: Some(id("D")), mtime: Some(1_700_000_700) };
    let moved = drive.move_item(&id("F"), &to, &as_read(&read)).await.expect("moved");
    assert_eq!((moved.name.as_str(), moved.parent.as_ref().map(|parent| parent.item_id.clone())), ("g.txt", Some(id("D"))));
    assert_eq!(fake.with(|drive| drive.paths()), ["Docs", "Docs/g.txt"]);
    let stale = drive.move_item(&id("F"), &ItemMove { name: Some("h.txt".into()), ..ItemMove::default() }, &as_read(&read)).await;
    assert!(matches!(stale, Err(CloudError::ItemChanged)), "the item is read before the write: {stale:?}");

    drive.remove_item(&id("F"), &as_read(&moved)).await.expect("trashed");
    assert!(matches!(drive.read_item(&id("F")).await, Err(CloudError::NotFound)));
    assert!(fake.with(|drive| drive.file("F").is_some_and(|file| file.trashed)), "in the trash, not gone");
    assert_eq!(fake.with(|drive| (drive.trashed(), drive.at("Docs/g.txt").is_none())), (vec!["F".to_owned()], true));
}

#[tokio::test]
async fn the_quota_is_the_drives_limit_or_none() {
    let fake = FakeGoogleDrive::start().await;
    fake.with(|drive| drive.add_file("F", ROOT, "f.txt", b"12345"));
    let drive = fake.drive();
    let unlimited = drive.read_quota().await.unwrap();
    assert_eq!((unlimited.used, unlimited.state), (5, QuotaState::Unlimited));
    fake.with(|drive| drive.limit = Some(8));
    let limited = drive.read_quota().await.unwrap();
    assert_eq!((limited.total, limited.remaining), (8, Some(3)));
    let target = UploadTarget::NewFile { parent: id(ROOT), name: "big.bin".into(), requested_id: None };
    let session = drive.open_upload(&target, 4, 0).await.unwrap();
    let full = drive.send_upload_part(&target, &session, &part_of(b"wxyz", 0)).await;
    assert!(matches!(full, Err(CloudError::NoSpace)), "{full:?}");
    assert_eq!(drive.read_identity().await.unwrap().address, "ann@example.com");
}
