use std::sync::Arc;

use bytes::Bytes;
use k1drive_cloud::{ChangeFeedFrom, CloudChange, CloudDrive, ContentTag, ItemTag, UploadContent};
use wiremock::ResponseTemplate;

use super::*;
use crate::cloud_drive::tests::Rows;
use crate::fake_nextcloud::FakeNextcloud;

async fn filled() -> (FakeNextcloud, NextcloudDrive) {
    let fake = FakeNextcloud::start().await;
    fake.change(|files| {
        files.folder("a");
        files.file("a/one", "known");
        files.folder("b");
    });
    let drive = NextcloudDrive::new(fake.client());
    (fake, drive)
}

fn id(fake: &FakeNextcloud, path: &str) -> CloudItemId {
    CloudItemId::new(fake.id(path))
}

fn new_file(fake: &FakeNextcloud, folder: &str, name: &str) -> UploadTarget {
    UploadTarget::NewFile { parent: id(fake, folder), name: name.into(), requested_id: None }
}

/// What the folder knows of the item at `path` now.
async fn known(fake: &FakeNextcloud, drive: &NextcloudDrive, path: &str) -> WritePrecondition {
    let state = drive.read_item(&id(fake, path)).await.unwrap();
    let content_tag = state.content.and_then(|content| content.content_tag);
    WritePrecondition { item_tag: state.item_tag, cloud_content_tag: content_tag.clone(), synced_content_tag: content_tag }
}

async fn existing(fake: &FakeNextcloud, drive: &NextcloudDrive, path: &str) -> UploadTarget {
    UploadTarget::Existing { item: id(fake, path), precondition: known(fake, drive, path).await }
}

/// The parts of `content` from `from` on, as the step sends them.
fn parts(content: &Bytes, from: u64) -> Vec<UploadPart> {
    let (size, content) = (content.len() as u64, Arc::new(content.clone()) as Arc<dyn UploadContent>);
    (from..size).step_by(PART_SIZE as usize).map(|at| UploadPart::new(Arc::clone(&content), at, (size - at).min(PART_SIZE)).unwrap()).collect()
}

/// `content` sent whole to `target`.
async fn send(drive: &NextcloudDrive, target: &UploadTarget, content: &Bytes) -> Result<CloudItemState, CloudError> {
    let session = drive.open_upload(target, content.len() as u64, 1_700_000_000).await?;
    for part in parts(content, 0) {
        if let UploadPartAnswer::Done(state) = drive.send_upload_part(target, &session, &part).await? {
            return Ok(*state);
        }
    }
    panic!("the last part ended nothing");
}

fn sha1(content: &[u8]) -> ContentHash {
    let mut hasher = Sha1Hasher::new();
    hasher.update(content);
    hasher.finish()
}

/// Two whole parts and a rest, each of its own bytes.
fn large() -> Bytes {
    let mut content = vec![1u8; PART_SIZE as usize];
    content.extend(vec![2u8; PART_SIZE as usize]);
    content.extend(b"rest");
    content.into()
}

#[tokio::test]
async fn a_new_file_is_sent_with_its_time_and_hash() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    for content in ["hello", ""] {
        let name = format!("ü #{}%", content.len());
        let target = new_file(&fake, "a", &name);
        let state = match content {
            "" => drive.send_empty_file(&target, 1_700_000_000).await.unwrap(),
            _ => send(&drive, &target, &Bytes::from(content)).await.unwrap(),
        };
        assert_eq!(fake.change(|files| files.text(&format!("a/{name}"))).as_deref(), Some(content));
        assert_eq!((state.name.as_str(), state.parent.as_ref().unwrap().item_id.clone()), (name.as_str(), id(&fake, "a")));
        let sent = state.content.clone().unwrap();
        assert_eq!((sent.size, sent.mtime, sent.hash), (Some(content.len() as u64), 1_700_000_000, Some(sha1(content.as_bytes()))));
        // A lost answer is settled after checking the stored bytes.
        assert_eq!(drive.confirm_content(drive.read_item(&state.item.item_id).await.unwrap()).await.unwrap(), state);
    }
}

#[tokio::test]
async fn a_content_never_replaces_one_the_folder_did_not_know() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let content = Bytes::from("mine");
    // A new file under a name that is taken.
    assert!(matches!(send(&drive, &new_file(&fake, "a", "one"), &content).await, Err(CloudError::NameTaken)));
    assert!(matches!(drive.send_empty_file(&new_file(&fake, "a", "one"), 0).await, Err(CloudError::NameTaken)));
    assert_eq!(fake.change(|files| files.text("a/one")).unwrap(), "known");
    // What is known is replaced.
    let target = existing(&fake, &drive, "a/one").await;
    send(&drive, &target, &content).await.unwrap();
    assert_eq!(fake.change(|files| files.text("a/one")).unwrap(), "mine");
    // By now it is another content than the target knew of.
    fake.change(|files| files.file("a/one", "theirs"));
    assert!(matches!(send(&drive, &target, &content).await, Err(CloudError::ItemChanged)));
    assert!(matches!(drive.send_empty_file(&target, 0).await, Err(CloudError::ItemChanged)));
    // It changes as the content goes, after it was read.
    let target = existing(&fake, &drive, "a/one").await;
    fake.on_request(|files, method, _| {
        if method == "PUT" {
            files.file("a/one", "theirs, later");
        }
    });
    assert!(matches!(send(&drive, &target, &content).await, Err(CloudError::ItemChanged)));
    assert_eq!(fake.change(|files| files.text("a/one")).unwrap(), "theirs, later");
    // It is gone: it is not made again.
    fake.on_request(|_, _, _| {});
    fake.change(|files| files.remove("a/one"));
    assert!(matches!(send(&drive, &target, &content).await, Err(CloudError::NotFound)));
    assert_eq!(fake.change(|files| files.text("a/one")), None);
    // A precondition that says nothing guards nothing.
    fake.change(|files| files.file("a/one", "again"));
    let unguarded = UploadTarget::Existing { item: id(&fake, "a/one"), precondition: WritePrecondition::default() };
    assert!(matches!(send(&drive, &unguarded, &content).await, Err(CloudError::ItemChanged)));
}

#[tokio::test]
async fn a_large_file_goes_in_chunks_and_takes_its_place_at_once() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let content = large();
    fake.on_request(|files, method, _| assert!(method != "PUT" || files.content_len("b/big").is_none(), "seen before it is whole"));
    let state = send(&drive, &new_file(&fake, "b", "big"), &content).await.unwrap();
    let sent = state.content.clone().unwrap();
    assert_eq!((sent.size, sent.mtime, sent.hash), (Some(content.len() as u64), 1_700_000_000, Some(sha1(&content))));
    assert_eq!(drive.confirm_content(drive.read_item(&state.item.item_id).await.unwrap()).await.unwrap(), state);
    assert!(fake.change(|files| files.uploads.is_empty()));
    fake.on_request(|_, _, _| {});
    let target = existing(&fake, &drive, "b/big").await;
    let shorter = content.slice(1..);
    assert_eq!(send(&drive, &target, &shorter).await.unwrap().item, state.item);
    assert_eq!(fake.change(|files| files.content_len("b/big")), Some(shorter.len()));
}

#[tokio::test]
async fn a_large_file_never_replaces_one_the_folder_did_not_know() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let content = large();
    assert!(matches!(drive.open_upload(&new_file(&fake, "a", "one"), content.len() as u64, 0).await, Err(CloudError::NameTaken)));
    // The name is taken, or the file changed, as the chunks are put together.
    let known_one = existing(&fake, &drive, "a/one").await;
    for (target, path, refused) in [(new_file(&fake, "b", "big"), "b/big", "taken"), (known_one, "a/one", "changed")] {
        fake.on_request(move |files, method, at| {
            if method == "MOVE" && at.ends_with(".file") {
                files.file(path, "theirs");
            }
        });
        let error = send(&drive, &target, &content).await.unwrap_err();
        assert!(matches!((&error, refused), (CloudError::NameTaken, "taken") | (CloudError::ItemChanged, "changed")), "{error:?}");
        assert_eq!(fake.change(|files| files.text(path)).unwrap(), "theirs");
    }
}

#[tokio::test]
async fn an_upload_goes_on_after_the_chunks_the_server_has() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let content = large();
    let target = new_file(&fake, "b", "big");
    let session = drive.open_upload(&target, content.len() as u64, 5).await.unwrap();
    let next = async |drive: &NextcloudDrive| match drive.read_upload_progress(&session).await.unwrap() {
        UploadPartAnswer::More(progress) => progress.next_offset,
        UploadPartAnswer::Done(_) => panic!("nothing is whole yet"),
    };
    assert_eq!(next(&drive).await, 0);
    drive.send_upload_part(&target, &session, &parts(&content, 0)[0]).await.unwrap();
    // After a restart: another drive, with the session the step kept, and the folder's rows.
    let drive = NextcloudDrive::new(fake.client());
    let _rows = Rows::of(&drive).await;
    assert_eq!(next(&drive).await, PART_SIZE);
    // A chunk cut short is sent again, and so is all after it.
    let name = fake.change(|files| files.uploads.keys().next().unwrap().clone());
    fake.change(|files| files.uploads.get_mut(&name).unwrap().insert("00002".into(), b"cut".to_vec()));
    assert_eq!(next(&drive).await, PART_SIZE);
    let mut done = None;
    for part in parts(&content, PART_SIZE) {
        if let UploadPartAnswer::Done(state) = drive.send_upload_part(&target, &session, &part).await.unwrap() {
            done = Some(state);
        }
    }
    assert_eq!(done.unwrap().content.unwrap().hash, Some(sha1(&content)));
}

#[tokio::test]
async fn an_upload_whose_place_moved_or_that_is_gone_has_ended() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let content = large();
    let target = new_file(&fake, "b", "big");
    let session = drive.open_upload(&target, content.len() as u64, 5).await.unwrap();
    let sent = parts(&content, 0);
    fake.change(|files| files.rename("b", "c"));
    assert!(matches!(drive.send_upload_part(&target, &session, &sent[2]).await, Err(CloudError::UploadSessionEnded)));
    fake.change(|files| files.uploads.clear());
    assert!(matches!(drive.send_upload_part(&target, &session, &sent[0]).await, Err(CloudError::UploadSessionEnded)));
    assert!(matches!(drive.read_upload_progress(&session).await, Err(CloudError::UploadSessionEnded)));
    // One request is no session at the server; an address not made here is none at all.
    let small = drive.open_upload(&target, 5, 5).await.unwrap();
    assert!(matches!(drive.read_upload_progress(&small).await, Err(CloudError::UploadSessionEnded)));
    for address in ["", "chunks:../files:1:x", "chunks:k1drive-:1:x", "whole:k1drive-ab:x"] {
        assert_eq!(Session::read(address), None, "{address}");
    }
}

#[tokio::test]
async fn an_upload_given_up_leaves_nothing() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let session = drive.open_upload(&new_file(&fake, "b", "a:b"), PART_SIZE + 1, 5).await.unwrap();
    assert!(!fake.change(|files| files.uploads.is_empty()));
    for _ in 0..2 {
        drive.cancel_upload(&session.address).await.unwrap();
        assert!(fake.change(|files| files.uploads.is_empty()));
    }
    fake.requests().await;
    drive.cancel_upload("chunks:../files/the user:1:x").await.unwrap();
    assert_eq!(fake.requests().await, Vec::<String>::new());
}

#[tokio::test]
async fn a_content_damaged_on_its_way_is_told_by_its_hash() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    for content in [Bytes::from("hello"), large()] {
        let target = new_file(&fake, "b", &format!("f{}", content.len()));
        let session = drive.open_upload(&target, content.len() as u64, 5).await.unwrap();
        let mut hash = None;
        for part in parts(&content, 0) {
            fake.change(|files| files.damages = part.end() == content.len() as u64);
            if let UploadPartAnswer::Done(state) = drive.send_upload_part(&target, &session, &part).await.unwrap() {
                hash = state.content.unwrap().hash;
            }
        }
        assert!(hash.is_some_and(|hash| hash != sha1(&content)));
    }
}

#[tokio::test]
async fn a_content_changed_right_after_it_was_sent_is_read_again() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let target = existing(&fake, &drive, "a/one").await;
    let mut was_sent = false;
    fake.on_request(move |files, method, path| {
        if was_sent && method == "PROPFIND" && path == "a/one" {
            files.file("a/one", "theirs");
        }
        was_sent |= method == "PUT";
    });
    // Were theirs taken for what was sent, it would never be downloaded.
    assert!(matches!(send(&drive, &target, &Bytes::from("mine")).await, Err(CloudError::Transient(_))));
}

#[tokio::test]
async fn a_folder_is_made_once() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let made = drive.make_directory(&id(&fake, "a"), "new", None).await.unwrap();
    assert_eq!((made.kind, made.item.item_id, made.parent.unwrap().item_id), (CloudItemKind::Directory, id(&fake, "a/new"), id(&fake, "a")));
    assert!(matches!(drive.make_directory(&id(&fake, "a"), "new", None).await, Err(CloudError::NameTaken)));
    assert!(matches!(drive.make_directory(&id(&fake, "a/one"), "new", None).await, Err(CloudError::NotFound)));
    for name in ["", ".", "..", "x/y"] {
        assert!(matches!(drive.make_directory(&id(&fake, "a"), name, None).await, Err(CloudError::Refused(_))), "{name}");
    }
}

#[tokio::test]
async fn an_item_moves_only_while_it_is_what_was_known_and_to_a_free_name() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let one = id(&fake, "a/one");
    let to = |name: &str, parent: Option<&str>| ItemMove { name: Some(name.into()), parent: parent.map(|parent| id(&fake, parent)), mtime: None };
    let before = known(&fake, &drive, "a/one").await;
    let moved = drive.move_item(&one, &to("two", Some("b")), &before).await.unwrap();
    assert_eq!((moved.name.as_str(), moved.item.item_id, moved.parent.unwrap().item_id), ("two", one.clone(), id(&fake, "b")));
    // It is elsewhere than was known.
    assert!(matches!(drive.move_item(&one, &to("three", None), &before).await, Err(CloudError::ItemChanged)));
    // The name is taken.
    fake.change(|files| files.file("b/taken", "theirs"));
    assert!(matches!(drive.move_item(&one, &to("taken", None), &known(&fake, &drive, "b/two").await).await, Err(CloudError::NameTaken)));
    assert_eq!(fake.change(|files| (files.text("b/taken"), files.text("b/two"))), (Some("theirs".into()), Some("known".into())));
    // It changes as it moves.
    let before = known(&fake, &drive, "b/two").await;
    fake.on_request(|files, method, _| {
        if method == "MOVE" {
            files.file("b/two", "theirs");
        }
    });
    assert!(matches!(drive.move_item(&one, &to("three", None), &before).await, Err(CloudError::ItemChanged)));
    // A folder moves with what is in it, whatever changed there.
    fake.on_request(|_, _, _| {});
    let folder = known(&fake, &drive, "b").await;
    fake.change(|files| files.file("b/new", "n"));
    drive.move_item(&id(&fake, "b"), &to("c", Some("a")), &folder).await.unwrap();
    assert_eq!(fake.change(|files| files.text("a/c/new")).as_deref(), Some("n"));
}

#[tokio::test]
async fn a_new_time_keeps_the_hash() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let sent = send(&drive, &new_file(&fake, "a", "timed"), &Bytes::from("x")).await.unwrap();
    for (name, path) in [(None, "a/timed"), (Some("renamed".to_owned()), "a/renamed")] {
        let from = if name.is_some() { "a/timed" } else { path };
        let mtime = 1_600_000_000 + path.len() as i64;
        let state = drive.move_item(&sent.item.item_id, &ItemMove { name, parent: None, mtime: Some(mtime) }, &known(&fake, &drive, from).await).await;
        let content = state.unwrap().content.unwrap();
        assert_eq!(content.mtime, mtime);
        if path == "a/timed" {
            assert_eq!(content.hash, Some(sha1(b"x")));
        }
    }
}

#[tokio::test]
async fn a_file_is_removed_only_while_it_is_what_was_known() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let one = id(&fake, "a/one");
    let before = known(&fake, &drive, "a/one").await;
    fake.change(|files| files.file("a/one", "theirs"));
    assert!(matches!(drive.remove_item(&one, &before).await, Err(CloudError::ItemChanged)));
    let before = known(&fake, &drive, "a/one").await;
    fake.on_request(|files, method, _| {
        if method == "DELETE" {
            files.file("a/one", "theirs, later");
        }
    });
    assert!(matches!(drive.remove_item(&one, &before).await, Err(CloudError::ItemChanged)));
    assert_eq!(fake.change(|files| files.text("a/one")).unwrap(), "theirs, later");
    // Another file of the same tag stands at its path: a server may make a tag of the content.
    fake.on_request(|_, _, _| {});
    let other = WritePrecondition { item_tag: Some(ItemTag::new("x")), cloud_content_tag: Some(ContentTag::new("x")), synced_content_tag: None };
    assert!(matches!(drive.remove_item(&one, &other).await, Err(CloudError::ItemChanged)));
    drive.remove_item(&one, &known(&fake, &drive, "a/one").await).await.unwrap();
    assert!(matches!(drive.remove_item(&one, &before).await, Err(CloudError::NotFound)));
}

#[tokio::test]
async fn a_folder_is_removed_only_with_what_was_listed_in_it() {
    let (fake, drive) = filled().await;
    let a = id(&fake, "a");
    // With no rows to hold the server to, nothing is written.
    assert!(matches!(drive.remove_directory(&a).await, Err(CloudError::Failed(_))));
    let mut rows = Rows::of(&drive).await;
    // Never listed, and not empty.
    fake.change(|files| {
        files.folder("c");
        files.file("c/x", "x");
    });
    assert!(matches!(drive.remove_directory(&id(&fake, "c")).await, Err(CloudError::ItemChanged)));
    assert_eq!(fake.change(|files| files.text("c/x")).unwrap(), "x");
    fake.change(|files| {
        files.folder("a/deep");
        files.file("a/deep/new", "theirs");
    });
    for precondition in [None, Some(known(&fake, &drive, "a").await)] {
        let removed = match precondition {
            Some(precondition) => drive.remove_item(&a, &precondition).await,
            None => drive.remove_directory(&a).await,
        };
        assert!(matches!(removed, Err(CloudError::ItemChanged)));
    }
    assert_eq!(fake.change(|files| files.text("a/deep/new")).unwrap(), "theirs");
    rows.list(&drive).await;
    drive.remove_directory(&a).await.unwrap();
    assert_eq!(fake.change(|files| files.text("a/one")), None);
    // One made just now was not listed, and is empty.
    let made = drive.make_directory(&id(&fake, "b"), "new", None).await.unwrap();
    drive.remove_directory(&made.item.item_id).await.unwrap();
}

#[tokio::test]
async fn the_root_is_never_removed_or_moved() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let root = id(&fake, "");
    let precondition = known(&fake, &drive, "").await;
    assert!(matches!(drive.remove_directory(&root).await, Err(CloudError::Failed(_))));
    assert!(matches!(drive.remove_item(&root, &precondition).await, Err(CloudError::Failed(_))));
    let to = ItemMove { name: Some("x".into()), parent: None, mtime: None };
    assert!(matches!(drive.move_item(&root, &to, &precondition).await, Err(CloudError::Failed(_))));
    assert_eq!(fake.change(|files| files.text("a/one")).unwrap(), "known");
}

#[tokio::test]
async fn an_item_written_here_is_told_by_the_next_listing() {
    let (fake, drive) = filled().await;
    let mut rows = Rows::of(&drive).await;
    let state = send(&drive, &new_file(&fake, "a", "new"), &Bytes::from("new")).await.unwrap();
    // The step may have ended before the store had the answer.
    let told = rows.list(&drive).await;
    assert!(matches!(&told[..], [CloudChange::Present(told)] if told.item == state.item), "{told:?}");
    assert_eq!(rows.list(&drive).await, []);
}

#[tokio::test]
async fn a_hash_is_not_kept_for_a_content_that_came_as_the_item_moved() {
    for mtime in [None, Some(1_600_000_000), Some(784_111_777)] {
        let (fake, drive) = filled().await;
        let _rows = Rows::of(&drive).await;
        let sent = send(&drive, &new_file(&fake, "a", "mine"), &Bytes::from("mine")).await.unwrap();
        let before = known(&fake, &drive, "a/mine").await;
        let mut is_moved = false;
        fake.on_request(move |files, method, path| {
            if is_moved && method == "PROPFIND" && path == "b/moved" {
                // As long as the other, and with no hash.
                files.file("b/moved", "ours");
                is_moved = false;
            }
            is_moved |= method == if mtime.is_some() { "PROPPATCH" } else { "MOVE" };
        });
        let to = ItemMove { name: Some("moved".into()), parent: Some(id(&fake, "b")), mtime };
        let moved = drive.move_item(&sent.item.item_id, &to, &before).await.unwrap();
        assert_eq!(moved.content.unwrap().hash, (mtime == Some(784_111_777)).then(|| sha1(b"ours")), "{mtime:?}");
    }
}

#[tokio::test]
async fn a_write_done_in_part_is_not_done() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let failed = |inside: &str| ResponseTemplate::new(207).set_body_string(format!(r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/x</d:href>{inside}</d:response></d:multistatus>"#));
    let answers = [
        failed("<d:status>HTTP/1.1 423 Locked</d:status>"),
        failed("<d:propstat><d:prop/><d:status>HTTP/1.1 200 OK</d:status></d:propstat><d:propstat><d:prop/><d:status>HTTP/1.1 403 Forbidden</d:status></d:propstat>"),
        failed(""),
        ResponseTemplate::new(207),
    ];
    for answer in answers {
        let before = known(&fake, &drive, "a/one").await;
        fake.on_request(move |files, method, _| files.fail_with(matches!(method, "DELETE" | "PROPPATCH").then(|| answer.clone())));
        assert!(matches!(drive.remove_item(&id(&fake, "a/one"), &before).await, Err(CloudError::Transient(_))));
        let to = ItemMove { name: None, parent: None, mtime: Some(5) };
        assert!(matches!(drive.move_item(&id(&fake, "a/one"), &to, &before).await, Err(CloudError::Transient(_))));
        fake.on_request(|files, _, _| files.fail_with(None));
    }
}

/// The server keeps the hash a client told it, whatever bytes it has.
#[tokio::test]
async fn a_hash_the_server_was_told_is_taken_of_its_bytes_where_that_counts() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let (content, target) = (Bytes::from("mine"), new_file(&fake, "b", "f"));
    fake.change(|files| files.damages = true);
    send(&drive, &target, &content).await.unwrap();
    let told = drive.read_item(&id(&fake, "b/f")).await.unwrap();
    assert_eq!(told.content.as_ref().unwrap().hash, None);
    let damaged = fake.change(|files| files.content("b/f").unwrap().to_vec());
    let confirmed = drive.confirm_content(told.clone()).await.unwrap();
    assert_eq!(confirmed.content.unwrap().hash, Some(sha1(&damaged)));
    // It is another content by now.
    fake.change(|files| files.file("b/f", "ours"));
    assert!(matches!(drive.confirm_content(told).await, Err(CloudError::Transient(_))));
}

#[tokio::test]
async fn a_missing_upload_hash_requires_proof_of_the_bytes() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let sent = send(&drive, &new_file(&fake, "a", "mine"), &Bytes::from("mine")).await.unwrap();
    let tag = sent.content.unwrap().content_tag.unwrap();
    let result = || drive.sent_state("a/mine".into(), TakenContent { item: None, etag: Some(tag.as_str().into()), sha1: None });
    for status in [202, 207] {
        fake.on_request(move |files, method, _| {
            let response = ResponseTemplate::new(status).insert_header("oc-checksum", "SHA1:0000000000000000000000000000000000000000");
            files.fail_with((method == "PATCH").then_some(response));
        });
        assert!(matches!(result().await, Err(CloudError::Transient(_))));
    }
    fake.on_request(|files, method, _| files.fail_with((method == "PATCH").then(|| ResponseTemplate::new(405))));
    assert_eq!(result().await.unwrap().content.unwrap().hash, Some(sha1(b"mine")));
    fake.on_request(|files, method, _| files.fail_with(match method {
        "PATCH" => Some(ResponseTemplate::new(204)),
        "GET" => Some(ResponseTemplate::new(200).insert_header("etag", "\"stale\"").set_body_string("mine")),
        _ => None,
    }));
    assert!(matches!(result().await, Err(CloudError::Transient(_))));
}

#[tokio::test]
async fn the_stored_digest_checks_downloads_without_proving_uploads() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    fake.change(|files| files.damages = true);
    let sent = send(&drive, &new_file(&fake, "b", "damaged"), &Bytes::from("mine")).await.unwrap();
    let item = &sent.item.item_id;
    assert_eq!(drive.read_item(item).await.unwrap().content.unwrap().hash, None);
    let read = drive.read_content(item, k1drive_cloud::ByteRange::WHOLE).await.unwrap();
    assert_eq!(read.hash, Some(sha1(b"mine")));
    assert_ne!(sent.content.unwrap().hash, read.hash);
}

#[tokio::test]
async fn a_lost_assembly_answer_is_checked_against_the_stored_bytes() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let content = large();
    fake.change(|files| {
        files.damages = true;
        files.lose_answers("MOVE", 1);
    });
    let target = new_file(&fake, "b", "big");
    assert!(matches!(send(&drive, &target, &content).await, Err(CloudError::Transient(_))));
    let found = drive.read_item(&id(&fake, "b/big")).await.unwrap();
    assert!(found.content.as_ref().unwrap().hash.is_none());
    let verified = drive.confirm_content(found).await.unwrap().content.unwrap();
    assert_eq!(verified.size, Some(content.len() as u64));
    assert_eq!(verified.hash, Some(fake.change(|files| sha1(files.content("b/big").unwrap()))));
    assert_ne!(verified.hash, Some(sha1(&content)));
}

/// A listing that lacks a file the server has is taken for whole: the folder's tag says nothing of it.
#[tokio::test]
async fn a_folder_with_something_no_listing_told_of_is_not_removed() {
    for path in ["a/new", "a/deep/new"] {
        let (fake, drive) = filled().await;
        fake.change(|files| files.folder("a/deep"));
        let mut rows = Rows::of(&drive).await;
        fake.change(|files| {
            files.file(path, "theirs");
            files.hide(Some(path));
        });
        rows.list(&drive).await;
        fake.change(|files| files.hide(None));
        let a = id(&fake, "a");
        assert!(matches!(drive.remove_directory(&a).await, Err(CloudError::ItemChanged)), "{path}");
        assert_eq!(fake.change(|files| files.text(path)).as_deref(), Some("theirs"));
        // Its folder is listed again, though its tag is the one it was listed at.
        let mut told = rows.list(&drive).await;
        told.extend(rows.list(&drive).await);
        assert!(told.iter().any(|change| change.item_id() == &id(&fake, path)), "{path}: {told:?}");
        drive.remove_directory(&a).await.unwrap();
        assert!(!fake.change(|files| files.has(path)));
    }
}

/// A folder that changed since it was listed is not taken for empty on one answer, which may
/// lack what came: it is listed again first.
#[tokio::test]
async fn a_changed_folder_is_not_removed_for_one_answer_that_says_it_is_empty() {
    let (fake, drive) = filled().await;
    let mut rows = Rows::of(&drive).await;
    fake.change(|files| {
        files.remove("a/one");
        files.file("a/new", "theirs");
        files.hide(Some("a/new"));
    });
    let a = id(&fake, "a");
    assert!(matches!(drive.remove_directory(&a).await, Err(CloudError::ItemChanged)));
    assert_eq!(fake.change(|files| files.text("a/new")).as_deref(), Some("theirs"));
    fake.change(|files| files.hide(None));
    let told = rows.list(&drive).await;
    assert!(told.iter().any(|change| change.item_id() == &id(&fake, "a/new")), "{told:?}");
}

#[tokio::test]
async fn a_folder_that_changes_while_it_is_looked_through_is_not_removed() {
    let (fake, drive) = filled().await;
    fake.change(|files| files.folder("a/deep"));
    let _rows = Rows::of(&drive).await;
    let a = id(&fake, "a");
    let mut is_done = false;
    fake.on_request(move |files, method, path| {
        // After "a" itself was listed.
        if !is_done && method == "PROPFIND" && path == "a/deep" {
            is_done = true;
            files.file("a/late", "theirs");
        }
    });
    assert!(matches!(drive.remove_directory(&a).await, Err(CloudError::ItemChanged)));
    assert_eq!(fake.change(|files| files.text("a/late")).as_deref(), Some("theirs"));
}

/// A server put back from a backup while a folder is looked through before its removal has it
/// as the backup has it, which says nothing of what was listed: it is not removed.
#[tokio::test]
async fn a_folder_is_not_removed_from_a_server_put_back_while_it_is_looked_through() {
    let (fake, drive) = filled().await;
    fake.change(|files| files.folder("a/deep"));
    let _rows = Rows::of(&drive).await;
    let a = id(&fake, "a");
    let mut is_done = false;
    fake.on_request(move |files, method, path| {
        if !is_done && method == "PROPFIND" && path == "a/deep" {
            is_done = true;
            files.say_restored("after the backup");
        }
    });
    assert!(matches!(drive.remove_directory(&a).await, Err(CloudError::ServerRestored)));
    assert!(fake.change(|files| files.has("a/one")));
}

/// Whoever put the server back may not be done: nothing is written to it, whether a listing met
/// the restore before or not.
#[tokio::test]
async fn nothing_is_written_to_a_server_put_back_from_a_backup() {
    for is_listed in [false, true] {
        let (fake, drive) = filled().await;
        fake.change(|files| files.file("a/gone", "x"));
        let _rows = Rows::of(&drive).await;
        let (one, one_known) = (existing(&fake, &drive, "a/one").await, known(&fake, &drive, "a/one").await);
        let (a, one_id, gone, gone_known) = (id(&fake, "a"), id(&fake, "a/one"), id(&fake, "a/gone"), known(&fake, &drive, "a/gone").await);
        let (new, large_new) = (new_file(&fake, "b", "new"), new_file(&fake, "b", "big"));
        let begun = drive.open_upload(&large_new, large().len() as u64, 5).await.unwrap();
        fake.change(|files| {
            files.remove("a/gone");
            files.say_restored("after the backup");
        });
        if is_listed {
            assert!(matches!(drive.read_changes(&ChangeFeedFrom::Beginning).await, Err(CloudError::ServerRestored)));
        }
        let before = fake.change(|files| files.paths());
        let writes_before = writes(&fake);
        let content = Bytes::from("mine");
        let to = ItemMove { name: Some("moved".into()), parent: None, mtime: None };
        let mut chunks = Ok(());
        for part in parts(&large(), 0) {
            chunks = chunks.and(drive.send_upload_part(&large_new, &begun, &part).await.map(drop));
        }
        let refused = [
            send(&drive, &one, &content).await.map(drop),
            send(&drive, &new, &content).await.map(drop),
            drive.send_empty_file(&new, 0).await.map(drop),
            drive.open_upload(&large_new, large().len() as u64, 5).await.map(drop),
            chunks,
            drive.make_directory(&id(&fake, "b"), "folder", None).await.map(drop),
            drive.move_item(&one_id, &to, &one_known).await.map(drop),
            drive.remove_item(&one_id, &one_known).await,
            drive.remove_directory(&a).await,
            // What the backup lacks is not gone.
            drive.remove_item(&gone, &gone_known).await,
            drive.remove_directory(&gone).await,
        ];
        for (index, answer) in refused.into_iter().enumerate() {
            assert!(matches!(answer, Err(CloudError::ServerRestored)), "{index} {is_listed}: {answer:?}");
        }
        assert_eq!(fake.change(|files| (files.paths(), files.text("a/one"))), (before, Some("known".into())));
        // Not even a part to where the parts of an upload wait, nor a hash or a time.
        assert_eq!(writes(&fake), writes_before, "{is_listed}");
    }
}

/// How many requests that write the server had.
fn writes(fake: &FakeNextcloud) -> usize {
    fake.change(|files| ["PUT", "MKCOL", "MOVE", "DELETE", "PROPPATCH", "PATCH"].iter().map(|method| files.count(method, "")).sum())
}

/// The server is put back from a backup as an item is moved, or as its hash is asked for: the write
/// that follows is not sent.
#[tokio::test]
async fn a_second_write_is_not_sent_to_a_server_put_back_after_the_first() {
    let (fake, drive) = filled().await;
    let mut rows = Rows::of(&drive).await;
    let (one, before) = (id(&fake, "a/one"), known(&fake, &drive, "a/one").await);
    fake.on_request(|files, method, _| {
        if method == "MOVE" {
            files.say_restored("after the backup");
        }
    });
    let to = ItemMove { name: Some("moved".into()), parent: None, mtime: Some(1) };
    assert!(drive.move_item(&one, &to, &before).await.is_err());
    assert_eq!(fake.change(|files| files.count("PROPPATCH", "")), 0);
    fake.on_request(|_, _, _| {});
    // The server's state again: a listing lifts the hold.
    fake.change(|files| files.say_restored(""));
    rows.list(&drive).await;
    let state = drive.read_item(&one).await.unwrap();
    fake.change(|files| files.say_restored("after the backup"));
    assert!(matches!(drive.with_own_hash(state, HashBy::Server).await, Err(CloudError::ServerRestored)));
    assert_eq!(fake.change(|files| files.count("PATCH", "")), 0);
}

#[tokio::test]
async fn a_file_that_took_the_place_of_a_made_folder_is_not_taken_for_it() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let mut is_made = false;
    fake.on_request(move |files, method, _| {
        if is_made && files.has("b/new") {
            is_made = false;
            files.remove("b/new");
            files.file("b/new", "theirs");
        }
        is_made |= method == "MKCOL";
    });
    assert!(matches!(drive.make_directory(&id(&fake, "b"), "new", None).await, Err(CloudError::Transient(_))));
    assert_eq!(fake.change(|files| files.text("b/new")).as_deref(), Some("theirs"));
}

/// Another client moves what was just made away and puts its own in its place, as the write's
/// answer is read: a folder or a file of the same content and tag. What was made is the item the
/// server named, where it went, and the other is never taken for it.
#[tokio::test]
async fn an_item_that_took_the_place_of_one_just_made_is_not_taken_for_it() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let mut is_replaced = false;
    fake.on_request(move |files, method, path| {
        if method == "PROPFIND" && !is_replaced && ["b/new", "b/new.txt"].contains(&path) {
            is_replaced = true;
            let content = files.text(path);
            files.rename(path, &path.replace("b/", "a/"));
            match content {
                Some(content) => files.file(path, &content),
                None => files.folder(path),
            }
        }
    });
    let made = drive.make_directory(&id(&fake, "b"), "new", None).await.unwrap();
    assert_eq!(made.item.item_id, id(&fake, "a/new"));
    assert_ne!(made.item.item_id, id(&fake, "b/new"));
    let mut is_replaced = false;
    fake.on_request(move |files, method, path| {
        if method == "PROPFIND" && !is_replaced && path == "b/new.txt" {
            is_replaced = true;
            files.rename(path, "a/new.txt");
            files.file(path, "sent");
        }
    });
    let sent = send(&drive, &new_file(&fake, "b", "new.txt"), &Bytes::from("sent")).await.unwrap();
    assert_eq!(sent.item.item_id, id(&fake, "a/new.txt"));
    assert_ne!(sent.item.item_id, id(&fake, "b/new.txt"));
}

/// A path where nothing is tells nothing of the item: one that moved away just before its removal
/// is not taken for removed, a file or a folder, nor a folder never listed that moved before it
/// was looked into.
#[tokio::test]
async fn an_item_moved_away_as_it_is_removed_is_not_taken_for_removed() {
    for status in [404, 409] {
        let (fake, drive) = filled().await;
        fake.change(|files| files.folder("a/inner"));
        let _rows = Rows::of(&drive).await;
        let before = known(&fake, &drive, "a/one").await;
        fake.on_request(move |files, method, path| {
            if method == "DELETE" {
                for (from, to) in [("a/one", "b/one"), ("a/inner", "b/inner")] {
                    if path == from {
                        files.rename(from, to);
                    }
                }
            }
            files.fail_with((method == "DELETE").then(|| ResponseTemplate::new(status)));
        });
        let (file, folder) = (id(&fake, "a/one"), id(&fake, "a/inner"));
        assert!(matches!(drive.remove_item(&file, &before).await, Err(CloudError::ItemChanged)), "{status}");
        assert!(matches!(drive.remove_directory(&folder).await, Err(CloudError::ItemChanged)), "{status}");
        assert!(fake.change(|files| files.has("b/one") && files.has("b/inner")));
    }
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    fake.change(|files| files.folder("new"));
    let mut asked = 0;
    fake.on_request(move |files, method, path| {
        if method == "PROPFIND" && path == "new" {
            asked += 1;
            if asked == 2 {
                files.rename("new", "b/new");
            }
        }
    });
    assert!(matches!(drive.remove_directory(&id(&fake, "new")).await, Err(CloudError::ItemChanged)));
    assert!(fake.change(|files| files.has("b/new")));
    assert_eq!(fake.change(|files| files.count("DELETE", "")), 0);
}

#[tokio::test]
async fn a_removal_the_server_refuses_is_not_one_that_is_done() {
    for status in [404, 409] {
        let (fake, drive) = filled().await;
        let _rows = Rows::of(&drive).await;
        let before = known(&fake, &drive, "a/one").await;
        fake.on_request(move |files, method, _| files.fail_with((method == "DELETE").then(|| ResponseTemplate::new(status))));
        assert!(matches!(drive.remove_item(&id(&fake, "a/one"), &before).await, Err(CloudError::Transient(_))), "{status}");
        assert!(matches!(drive.remove_directory(&id(&fake, "a")).await, Err(CloudError::Transient(_))), "{status}");
        // It went as it was asked for.
        fake.on_request(move |files, method, _| {
            let is_removal = method == "DELETE";
            if is_removal {
                files.remove("a/one");
            }
            files.fail_with(is_removal.then(|| ResponseTemplate::new(status)));
        });
        assert!(matches!(drive.remove_item(&id(&fake, "a/one"), &before).await, Err(CloudError::NotFound)), "{status}");
    }
}
