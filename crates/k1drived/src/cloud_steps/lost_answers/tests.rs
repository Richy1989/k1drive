use std::ffi::OsStr;

use k1drive_cloud::CloudContent;
use k1drive_tree::{CloudItemId, ContentVersion, ItemPlace, LocalItemId};

use super::*;
use crate::cloud_steps::confirmed_item::tests::{answered_content, answered_item, versions};
use crate::cloud_steps::tests::StepsFolder;
use crate::fake_onedrive::{qx, unreached_drive};
use crate::mount::item_fixture::ItemFixture;

fn drive() -> DriveId {
    DriveId::new("d1").expect("a drive id")
}

fn reference(id: &str) -> CloudItemReference {
    CloudItemReference { drive_id: drive(), item_id: CloudItemId::new(id) }
}

fn found(item: CloudItemState, is_bound: bool, is_held_by_upload_session: bool) -> FoundItem {
    FoundItem { item, is_bound, is_held_by_upload_session }
}

fn file(hash: Option<&str>, size: u64, item_tag: &str, content_tag: &str, parent: &str, name: &str) -> CloudItemState {
    answered_item("F", Some(parent), name, Some(answered_content(size, hash, Some(content_tag))), Some(item_tag))
}

fn directory(child_count: Option<u64>) -> CloudItemState {
    CloudItemState { child_count, ..answered_item("D", Some("P"), "New", None, Some("e-d")) }
}

/// The fate, as a word: what a table compares. The drive is the cloud's: what is as
/// planned is what its `If-Match` would still match.
fn fate(request: &SentRequest<'_>, item: &ItemVersions, found: Option<&FoundItem>) -> &'static str {
    match decide_lost_answer_fate(request, item, found, &drive(), unreached_drive().as_ref()) {
        Ok(LostAnswerFate::WentThrough(Some(_))) => "went through",
        Ok(LostAnswerFate::WentThrough(None)) => "went through, gone",
        Ok(LostAnswerFate::DidNotGoThrough) => "did not go through",
        Ok(LostAnswerFate::ItemChanged) => "item changed",
        Ok(LostAnswerFate::NameHeld { .. }) => "name held",
        Err(_) => "unreadable",
    }
}

#[test]
fn a_directory_of_the_name_is_the_steps_own_only_when_it_is_empty_and_no_row_is_bound_to_it() {
    let (parent, item) = (reference("P"), versions(None, None));
    let request = SentRequest::MakeDirectory { requested_id: None, parent: &parent, name: OsStr::new("new") };
    let cases = [
        (None, "did not go through"),
        (Some(found(directory(Some(0)), false, false)), "went through"),
        (Some(found(directory(Some(0)), true, false)), "name held"),
        (Some(found(directory(Some(2)), false, false)), "name held"),
        // A count that is not given counts as not empty.
        (Some(found(directory(None), false, false)), "name held"),
        (Some(found(file(Some("h"), 1, "e", "c", "P", "new"), false, false)), "name held"),
    ];
    for (found, expected) in cases {
        assert_eq!(fate(&request, &item, found.as_ref()), expected, "{found:?}");
    }
    let held = decide_lost_answer_fate(&request, &item, Some(&found(directory(Some(2)), false, false)), &drive(), unreached_drive().as_ref());
    assert_eq!(held, Ok(LostAnswerFate::NameHeld { holder_name: "New".into() }), "spelt as the cloud has it");
}

/// A new item made with an id the step asked for is read by that id: whatever has it is
/// the step's own, bound or not; nothing with it, and the request did not go through. A file
/// of another content than was sent, changed since by another client, holds the name.
#[test]
fn a_new_item_made_with_a_requested_id_is_told_by_that_id() {
    let (parent, item, asked) = (reference("P"), versions(None, None), CloudItemId::new("D"));
    let sent_hash = ContentHash::new("h");
    let made = SentRequest::MakeDirectory { requested_id: Some(&asked), parent: &parent, name: OsStr::new("new") };
    let sent = SentRequest::SendNewFile { requested_id: Some(&asked), parent: &parent, name: OsStr::new("a.txt"), sent_hash: &sent_hash, sent_size: 5 };
    let cases = [
        (made, None, "did not go through"),
        (made, Some(found(directory(Some(2)), true, false)), "went through"),
        (sent, None, "did not go through"),
        (sent, Some(found(file(Some("h"), 5, "e", "c", "P", "a.txt"), true, false)), "went through"),
        (sent, Some(found(file(Some("other"), 5, "e", "c", "P", "a.txt"), true, false)), "name held"),
    ];
    for (request, found, expected) in cases {
        assert_eq!(fate(&request, &item, found.as_ref()), expected, "{request:?} {found:?}");
    }
}

#[test]
fn a_file_of_the_name_is_the_steps_own_only_with_the_hash_sent_unbound_and_no_sessions_empty_file() {
    let (parent, item) = (reference("P"), versions(None, None));
    let (sent_hash, empty_hash) = (ContentHash::new("h"), ContentHash::new(qx(b"")));
    let request = SentRequest::SendNewFile { requested_id: None, parent: &parent, name: OsStr::new("a.txt"), sent_hash: &sent_hash, sent_size: 5 };
    let empty_request = SentRequest::SendNewFile { requested_id: None, parent: &parent, name: OsStr::new("a.txt"), sent_hash: &empty_hash, sent_size: 0 };
    let cases = [
        (request, None, "did not go through"),
        (request, Some(found(file(Some("h"), 5, "e", "c", "P", "a.txt"), false, false)), "went through"),
        (request, Some(found(file(Some("h"), 5, "e", "c", "P", "a.txt"), true, false)), "name held"),
        (request, Some(found(file(Some("other"), 5, "e", "c", "P", "a.txt"), false, false)), "name held"),
        (request, Some(found(directory(Some(0)), false, false)), "name held"),
        // An empty file with no hash holds the empty content.
        (empty_request, Some(found(file(None, 0, "e", "c", "P", "a.txt"), false, false)), "went through"),
        (empty_request, Some(found(file(Some(empty_hash.as_str()), 0, "e", "c", "P", "a.txt"), false, false)), "went through"),
        // The empty file of an upload session of this folder is never adopted.
        (empty_request, Some(found(file(None, 0, "e", "c", "P", "a.txt"), false, true)), "name held"),
        (request, Some(found(file(None, 0, "e", "c", "P", "a.txt"), false, false)), "name held"),
    ];
    for (request, found, expected) in cases {
        assert_eq!(fate(&request, &item, found.as_ref()), expected, "{request:?} {found:?}");
    }
}

#[test]
fn a_request_about_an_item_is_told_by_what_the_item_is_now() {
    let parent = reference("P2");
    let planned = versions(Some("e-planned"), None);
    let by_content_tag = versions(None, Some(ContentVersion::Hashed { size: 1, mtime: 1, mtime_nsec: 0, hash: None, content_tag: Some("c-planned".into()) }));
    let unguarded = versions(None, None);
    let sent_hash = ContentHash::new("h");
    let content = SentRequest::SendContent { sent_hash: &sent_hash, sent_size: 5 };
    let moved = SentRequest::SendMove { parent: &parent, name: OsStr::new("b.txt") };
    let at = |hash: &str, item_tag: &str, content_tag: &str, parent: &str, name: &str| Some(found(file(Some(hash), 5, item_tag, content_tag, parent, name), true, false));
    let cases = [
        (content, &planned, None, "item changed"),
        (content, &planned, at("h", "e-new", "c-new", "P", "a.txt"), "went through"),
        (content, &planned, at("old", "e-planned", "c", "P", "a.txt"), "did not go through"),
        (content, &planned, at("another", "e-other", "c", "P", "a.txt"), "item changed"),
        (moved, &planned, None, "item changed"),
        (moved, &planned, at("old", "e-new", "c", "P2", "b.txt"), "went through"),
        // The cloud spells an item's id in more than one case.
        (moved, &planned, at("old", "e-new", "c", "p2", "b.txt"), "went through"),
        (moved, &planned, at("old", "e-planned", "c", "P", "a.txt"), "did not go through"),
        (moved, &planned, at("old", "e-other", "c", "P", "elsewhere"), "item changed"),
        (moved, &planned, at("old", "e-other", "c", "P2", "B.TXT"), "item changed"),
        // Guarded by the content tag of the synced content: as planned while it has that tag.
        (moved, &by_content_tag, at("old", "e-any", "c-planned", "P", "a.txt"), "did not go through"),
        (moved, &by_content_tag, at("old", "e-any", "c-other", "P", "a.txt"), "item changed"),
        (moved, &unguarded, at("old", "e", "c", "P", "a.txt"), "item changed"),
        (SentRequest::SendRemoval, &planned, None, "went through, gone"),
        (SentRequest::SendRemoval, &planned, at("old", "e-planned", "c", "P", "a.txt"), "did not go through"),
        (SentRequest::SendRemoval, &planned, at("old", "e-other", "c", "P", "a.txt"), "item changed"),
    ];
    for (request, item, found, expected) in cases {
        assert_eq!(fate(&request, item, found.as_ref()), expected, "{request:?} {found:?}");
    }
    // A web link is named by the cloud without the extension the folder shows it under.
    let link_moved = SentRequest::SendMove { parent: &parent, name: OsStr::new("Plans.onenote.html") };
    let mut link = file(Some("old"), 5, "e-new", "c", "P2", "Plans");
    link.web_link_extension = Some(".onenote.html".to_owned());
    assert_eq!(fate(&link_moved, &planned, Some(&found(link, true, false))), "went through", "a web link");
}

/// A request that went through is told so though the cloud gives the file no valid size, with the size
/// its step knows: the one sent, or, for a move, the row's, of the content the row knows.
#[test]
fn a_request_that_went_through_is_confirmed_though_the_file_has_no_valid_size() {
    let (parent, sent_hash) = (reference("P2"), ContentHash::new("h"));
    let in_cloud = |content_tag: &str| Some(k1drive_tree::ItemVersion { place: None, content: Some(ContentVersion::Hashed { size: 34, mtime: 1, mtime_nsec: 0, hash: None, content_tag: Some(content_tag.into()) }) });
    let item = ItemVersions { cloud: in_cloud("c"), ..versions(Some("e-planned"), None) };
    let sizeless = |is_bound: bool| {
        let file = file(Some("h"), 5, "e-new", "c", "P2", "b.txt");
        let content = file.content.clone().map(|content| CloudContent { size: None, ..content });
        found(CloudItemState { content, ..file }, is_bound, false)
    };
    let confirmed_size = |request: SentRequest<'_>, item: &ItemVersions, is_bound: bool| match decide_lost_answer_fate(&request, item, Some(&sizeless(is_bound)), &drive(), unreached_drive().as_ref()) {
        Ok(LostAnswerFate::WentThrough(Some(confirmed))) => confirmed.content.map(|content| content.size()),
        _ => None,
    };
    let moved = SentRequest::SendMove { parent: &parent, name: OsStr::new("b.txt") };
    let new_file = SentRequest::SendNewFile { requested_id: None, parent: &parent, name: OsStr::new("b.txt"), sent_hash: &sent_hash, sent_size: 5 };
    assert_eq!(confirmed_size(SentRequest::SendContent { sent_hash: &sent_hash, sent_size: 5 }, &item, true), Some(5));
    assert_eq!(confirmed_size(new_file, &versions(None, None), false), Some(5));
    assert_eq!(confirmed_size(moved, &item, true), Some(34));
    let of_another_content = ItemVersions { cloud: in_cloud("c-before"), ..item };
    assert_eq!(confirmed_size(moved, &of_another_content, true), None, "changed by another client since: its size is not known");
}

#[test]
fn an_item_that_went_through_and_cannot_be_read_as_one_is_the_failure() {
    let item = versions(Some("e"), None);
    let content = CloudContent { hash: Some("h".into()), ..answered_content(5, None, None) };
    let untagged = found(answered_item("F", Some("P"), "a.txt", Some(content), None), true, false);
    let sent_hash = ContentHash::new("h");
    assert_eq!(fate(&SentRequest::SendContent { sent_hash: &sent_hash, sent_size: 5 }, &item, Some(&untagged)), "unreadable");
}

/// A read that failed is certain only where the cloud answered and refused: a refusal for
/// anything else — a network, a timeout, a server's failure, an expired token, a wait —
/// says nothing of the item.
#[test]
fn a_failed_read_is_certain_when_the_cloud_answered_so() {
    assert!(matches!(decide_failed_read(CloudError::Failed("x".to_owned())), FailedRead::RefusedForCertain(_)));
    for error in [CloudError::Transient("x".to_owned()), CloudError::Throttled { retry_after: None }] {
        assert!(matches!(decide_failed_read(error.clone()), FailedRead::NothingCertain(_)), "{error:?}");
    }
    assert!(matches!(decide_failed_read(CloudError::SignedOut), FailedRead::NothingCertain(StepOutcome::Refused(StepRefusal::SignedOut))));
    assert_eq!(FailedRead::RefusedForCertain(StepOutcome::Refused(StepRefusal::Forbidden)).into_outcome(), StepOutcome::Refused(StepRefusal::Forbidden));
}

#[test]
fn the_request_of_a_record_is_the_request_that_was_sent() {
    let (parent, name, sent_hash) = (reference("P"), std::ffi::OsString::from("n"), ContentHash::new("h"));
    let cases = [
        (RecordedRequest::MakeDirectory { requested_id: None, parent: parent.clone(), name: name.clone() }, SentRequest::MakeDirectory { requested_id: None, parent: &parent, name: &name }),
        (RecordedRequest::SendNewFile { requested_id: None, parent: parent.clone(), name: name.clone(), sent_hash: "h".into() }, SentRequest::SendNewFile { requested_id: None, parent: &parent, name: &name, sent_hash: &sent_hash, sent_size: 0 }),
        (RecordedRequest::SendContent { sent_hash: "h".into() }, SentRequest::SendContent { sent_hash: &sent_hash, sent_size: 0 }),
        (RecordedRequest::SendMove { parent: parent.clone(), name: name.clone() }, SentRequest::SendMove { parent: &parent, name: &name }),
        (RecordedRequest::SendFileRemoval, SentRequest::SendRemoval),
        (RecordedRequest::SendDirectoryRemoval, SentRequest::SendRemoval),
    ];
    for (recorded, expected) in &cases {
        assert_eq!(SentRequest::of_record(recorded), *expected);
    }
}

/// A folder with a file the cloud has, moved here, and the record of its move's request.
async fn folder_with_a_standing_move() -> (StepsFolder, RequestRecord, LocalItemId) {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("a.txt", b"old");
    let item = fixture.move_here(shown.local_item_id, "b.txt").local_item_id;
    let folder = StepsFolder::start(fixture).await;
    let record = RequestRecord { item, cloud_item: Some(ItemFixture::cloud_reference_of("a.txt")), request: RecordedRequest::SendMove { parent: StepsFolder::root(), name: "b.txt".into() }, sent_at: 5 };
    let written = record.clone();
    folder.fixture.write_rows(move |store| store.step_memory().remember_request_record(&written));
    (folder, record, item)
}

#[tokio::test]
async fn a_record_whose_item_cannot_be_read_now_stands() {
    let (folder, record, _) = folder_with_a_standing_move().await;
    for (status, times) in [(500, 1), (503, 2), (401, 2), (408, 1)] {
        folder.refuse("GET", "items/a.txt", status, times);
        let settled = folder.lost_answers.settle_lost_answer(&record).await;
        assert!(settled.is_err(), "a read answered {status}: {settled:?}");
        assert_eq!(folder.records(), [record.clone()], "a read answered {status}");
    }
}

#[tokio::test]
async fn a_record_whose_read_is_refused_for_certain_goes_and_is_left_to_a_listing() {
    for status in [403, 400] {
        let (folder, record, item) = folder_with_a_standing_move().await;
        let row_before = folder.fixture.find_item(item);
        folder.refuse("GET", "items/a.txt", status, 1);
        assert_eq!(folder.lost_answers.settle_lost_answer(&record).await, Ok(SettledRecord::LeftToListing), "{status}");
        assert_eq!((folder.records(), folder.fixture.find_item(item)), (vec![], row_before), "{status}");
    }
}

#[tokio::test]
async fn a_record_whose_row_went_or_lost_its_binding_goes() {
    // The row that had the binding is gone: nothing is read.
    let (folder, record, _) = folder_with_a_standing_move().await;
    let no_longer_bound = RequestRecord { cloud_item: Some(ItemFixture::cloud_reference_of("nowhere")), ..record.clone() };
    let written = no_longer_bound.clone();
    folder.fixture.write_rows(move |store| store.step_memory().remember_request_record(&written));
    assert_eq!(folder.lost_answers.settle_lost_answer(&no_longer_bound).await, Ok(SettledRecord::Settled));
    assert_eq!((folder.records(), folder.count("GET", "items")), (vec![], 0));
}

/// A step of the item ran while the record was being settled, and wrote its own: the
/// settling forgets the record it read and no later one, and commits nothing.
#[tokio::test]
async fn a_record_a_step_wrote_since_the_settling_began_is_not_forgotten() {
    let (folder, read, item) = folder_with_a_standing_move().await;
    // The request the read record was of went through.
    folder.graph.with(|cloud| cloud.rename("a.txt", "R", "b.txt"));
    let later = RequestRecord { sent_at: read.sent_at + 100, ..read.clone() };
    let written = later.clone();
    folder.fixture.write_rows(move |store| store.step_memory().remember_request_record(&written));
    let row_before = folder.fixture.find_item(item);

    assert_eq!(folder.lost_answers.settle_lost_answer(&read).await, Ok(SettledRecord::Settled));
    assert_eq!((folder.records(), folder.fixture.find_item(item)), (vec![later], row_before));
}

/// After the lost answer of an empty new file, an empty file found where the step memory
/// keeps an opening of this folder is that session's, not the step's.
#[tokio::test]
async fn an_empty_file_found_where_a_session_or_an_opening_is_kept_is_not_the_steps_own() {
    let fixture = ItemFixture::new();
    let (empty, other) = (fixture.make_own_file("a.txt", b""), fixture.make_own_file("other.txt", b"x"));
    let versions = fixture.versions_of(empty.local_item_id);
    let folder = StepsFolder::start(fixture).await;
    folder.graph.with(|cloud| cloud.open_elsewhere("R", "a.txt", 0));
    let (root, empty_hash) = (StepsFolder::root(), ContentHash::new(qx(b"")));
    let request = SentRequest::SendNewFile { requested_id: None, parent: &root, name: OsStr::new("a.txt"), sent_hash: &empty_hash, sent_size: 0 };

    // Nothing of this folder explains the empty file: it holds the content sent.
    let unexplained = folder.lost_answers.read_request_outcome(&versions, request).await;
    assert!(matches!(unexplained, Ok(LostAnswerFate::WentThrough(Some(_)))), "{unexplained:?}");

    let (other, place) = (other.local_item_id, ItemPlace { parent_local_item_id: LocalItemId::ROOT, name: "a.txt".into() });
    folder.fixture.write_rows(move |store| store.step_memory().remember_upload_session_opening(other, &place, 1));
    assert_eq!(folder.lost_answers.read_request_outcome(&versions, request).await, Ok(LostAnswerFate::NameHeld { holder_name: "a.txt".into() }));
}

/// The answer of a directory's removal was lost, and the directory held a OneNote notebook: what
/// is in the notebook, which the folder never showed, does not keep the removal from being
/// confirmed, and goes with it.
#[tokio::test]
async fn the_settled_removal_of_a_directory_with_a_notebook_in_it_takes_the_notebooks_inside() {
    let fixture = ItemFixture::new();
    let docs = fixture.show_cloud_directory("docs").local_item_id;
    let notebook = fixture.show_cloud_notebook("docs/Notes").local_item_id;
    for item in [notebook, docs] {
        fixture.remove_here(item);
    }
    let folder = StepsFolder::start(fixture).await;
    folder.graph.with(|cloud| cloud.trash("docs"));
    let record = RequestRecord { item: docs, cloud_item: Some(ItemFixture::cloud_reference_of("docs")), request: RecordedRequest::SendDirectoryRemoval, sent_at: 5 };
    let written = record.clone();
    folder.fixture.write_rows(move |store| store.step_memory().remember_request_record(&written));
    assert_eq!(folder.lost_answers.settle_lost_answer(&record).await, Ok(SettledRecord::Settled));
    assert_eq!(folder.records(), []);
    for path in ["docs", "docs/Notes", "docs/Notes/Untitled Section.one"] {
        let item = ItemFixture::cloud_reference_of(path);
        let row = folder.fixture.read_rows(move |reader| reader.find_bound_item(&item));
        assert!(row.as_ref().is_none_or(|row| row.cloud.is_none() && row.synced_place.is_none()), "{path}: {row:?}");
    }
}

/// Nextcloud keeps the hash a client told it, whatever bytes it has: the copy here is the only one of
/// the content until the server took the hash itself.
#[tokio::test]
async fn a_content_that_arrived_damaged_is_not_the_one_sent_whatever_hash_the_server_was_told() {
    use k1drive_cloud::{CloudDrive, UploadPart, UploadTarget};
    let fake = k1drive_nextcloud::fake_nextcloud::FakeNextcloud::start().await;
    let nextcloud = Arc::new(k1drive_nextcloud::NextcloudDrive::new(fake.client()));
    let root = CloudItemReference { drive_id: nextcloud.read_drive_id().await.unwrap(), item_id: CloudItemId::new(fake.id("")) };
    let fixture = ItemFixture::new();
    // As a step's drive, which the folder's listing cycle gave its rows.
    let known: Arc<dyn k1drive_cloud::KnownFolders> = Arc::new(k1drive_tree::RowsOfStore::new(fixture.store.clone()));
    nextcloud.compare_with(Arc::downgrade(&known));
    let cloud = CloudAccess {
        drives: crate::cloud_drives::CloudDrives::new(Arc::clone(&nextcloud) as Arc<dyn CloudDrive>),
        drive_id: root.drive_id.clone(),
        pool: k1drive_cloud::transfer_pool::TransferPool::new(4),
        store: fixture.store.clone(),
        clock: fixture.clock(),
    };
    let lost_answers = LostAnswers::new(cloud, Arc::clone(&fixture.tree_lock));
    let content = bytes::Bytes::from("the only copy");
    let mut hasher = nextcloud.content_hasher();
    hasher.update(&content);
    let sent_hash = hasher.finish();
    for is_damaged in [false, true] {
        let name = if is_damaged { "damaged.txt" } else { "whole.txt" };
        fake.change(|files| {
            files.damages = is_damaged;
            files.lose_answers("PUT", 1);
        });
        let target = UploadTarget::NewFile { parent: root.item_id.clone(), name: name.into(), requested_id: None };
        let size = content.len() as u64;
        let session = nextcloud.open_upload(&target, size, 5).await.unwrap();
        let part = UploadPart::new(Arc::new(content.clone()), 0, size).unwrap();
        assert!(matches!(nextcloud.send_upload_part(&target, &session, &part).await, Err(CloudError::Transient(_))));
        let request = SentRequest::SendNewFile { parent: &root, name: OsStr::new(name), sent_hash: &sent_hash, sent_size: size, requested_id: None };
        let fate = lost_answers.read_request_outcome(&versions(None, None), request).await.unwrap();
        match is_damaged {
            false => assert!(matches!(fate, LostAnswerFate::WentThrough(Some(_))), "{fate:?}"),
            true => assert_eq!(fate, LostAnswerFate::NameHeld { holder_name: name.into() }),
        }
    }
}

/// The answer of an empty content was lost, and a program wrote the file again before the
/// record was settled: the cloud holding the empty file says nothing of the later content,
/// which stays to be sent and is not taken for the empty one.
#[tokio::test]
async fn a_content_written_after_a_lost_empty_upload_is_not_taken_for_the_sent_one() {
    let fixture = ItemFixture::new();
    let item = fixture.show_cloud_file("a.txt", b"old").local_item_id;
    fixture.land_copy(item, b"old");
    fixture.change_file_here(item, b"");
    let folder = StepsFolder::start(fixture).await;
    let empty_hash = ContentHash::new(qx(b""));
    let record = RequestRecord { item, cloud_item: Some(ItemFixture::cloud_reference_of("a.txt")), request: RecordedRequest::SendContent { sent_hash: empty_hash }, sent_at: 5 };
    let written = record.clone();
    folder.fixture.write_rows(move |store| store.step_memory().remember_request_record(&written));
    // The empty content went through; then a program wrote the only copy of a later one.
    folder.graph.with(|cloud| cloud.edit("a.txt", b""));
    let later = folder.fixture.change_file_here(item, b"only copy").local.unwrap().content.unwrap();

    assert_eq!(folder.lost_answers.settle_lost_answer(&record).await, Ok(SettledRecord::Settled));
    let row = folder.fixture.find_item(item).unwrap();
    assert_eq!(row.local.as_ref().unwrap().content.as_ref(), Some(&later));
    assert_eq!(row.synced_content.as_ref().map(ContentVersion::size), Some(0));
    assert_eq!(row.file_sync_state(), Some(k1drive_tree::FileSyncState::ModifiedHere));
}

/// As for a content, so for a new file: what was written after its empty file was sent is not
/// taken for the empty one.
#[tokio::test]
async fn a_new_file_written_after_its_lost_empty_upload_is_not_taken_for_the_sent_one() {
    let fixture = ItemFixture::new();
    let item = fixture.make_own_file("n.txt", b"").local_item_id;
    let folder = StepsFolder::start(fixture).await;
    let empty_hash = ContentHash::new(qx(b""));
    let request = RecordedRequest::SendNewFile { parent: StepsFolder::root(), name: "n.txt".into(), sent_hash: empty_hash, requested_id: None };
    let record = RequestRecord { item, cloud_item: None, request, sent_at: 5 };
    let written = record.clone();
    folder.fixture.write_rows(move |store| store.step_memory().remember_request_record(&written));
    folder.graph.with(|cloud| cloud.add_file("n.txt", "R", "n.txt", b""));
    let later = folder.fixture.change_file_here(item, b"only copy").local.unwrap().content.unwrap();

    assert_eq!(folder.lost_answers.settle_lost_answer(&record).await, Ok(SettledRecord::Settled));
    let row = folder.fixture.find_item(item).unwrap();
    assert!(row.cloud_item.is_some(), "{row:?}");
    assert_eq!(row.local.as_ref().unwrap().content.as_ref(), Some(&later));
    assert_eq!(row.file_sync_state(), Some(k1drive_tree::FileSyncState::ModifiedHere));
}
