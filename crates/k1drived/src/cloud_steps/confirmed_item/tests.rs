use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use k1drive_cloud::{CloudContent, CloudItemReference, ItemTag, Placement};
use k1drive_tree::{CloudItemId, ContentPresence, ContentVersion, DriveId, ItemPlace, ItemVersion, LocalItemId};

use super::*;

fn drive() -> DriveId {
    DriveId::new("d1").expect("a drive id")
}

/// The item `id` of the drive `drive`.
fn reference_in(drive: &str, id: &str) -> CloudItemReference {
    CloudItemReference { drive_id: DriveId::new(drive).expect("a drive id"), item_id: CloudItemId::new(id) }
}

/// An item as the cloud answers it, in the drive `d1`: in `parent` (none for the root)
/// under `name`, of `kind`, with `content` for a file and the item tag `item_tag`.
pub(in crate::cloud_steps) fn answered_item(id: &str, parent: Option<&str>, name: &str, content: Option<CloudContent>, item_tag: Option<&str>) -> CloudItemState {
    CloudItemState {
        item: reference_in("d1", id),
        parent: parent.map(|parent| reference_in("d1", parent)),
        name: name.to_owned(),
        kind: if content.is_some() { CloudItemKind::File } else { CloudItemKind::Directory },
        content,
        item_tag: item_tag.map(ItemTag::new),
        placement: Placement::Placed,
        child_count: None,
        created_at: None,
        web_link_extension: None,
        shortcut_target: None,
    }
}

/// A file's content as the cloud answers it: `size` bytes of `hash`, with the content tag
/// `content_tag`.
pub(in crate::cloud_steps) fn answered_content(size: u64, hash: Option<&str>, content_tag: Option<&str>) -> CloudContent {
    CloudContent { size: Some(size), mtime: 1_714_557_600, hash: hash.map(Into::into), content_tag: content_tag.map(Into::into), mime: None }
}

fn answered_file() -> CloudItemState {
    answered_item("F1", Some("P1"), "Report.TXT", Some(answered_content(12, Some("hash-1"), Some("c-1"))), Some("e-1"))
}

/// Versions with only what a precondition is decided from.
pub(in crate::cloud_steps) fn versions(cloud_item_tag: Option<&str>, synced_content: Option<ContentVersion>) -> ItemVersions {
    ItemVersions {
        local_item_id: LocalItemId::new(7),
        cloud_item: None,
        local: Some(ItemVersion { place: Some(ItemPlace { parent_local_item_id: LocalItemId::ROOT, name: "a".into() }), content: None }),
        cloud: None,
        cloud_item_tag: cloud_item_tag.map(ItemTag::new),
        synced_place: None,
        synced_content,
        content_presence: ContentPresence::NotOnDisk,
        unsent_since: None,
    }
}

#[test]
fn an_answer_is_confirmed_with_the_name_the_cloud_stored() {
    let confirmed = to_confirmed_item(&answered_file(), &drive(), KnownContent::Nothing).expect("readable");
    assert_eq!(confirmed.name, OsStr::new("Report.TXT"));
    assert_eq!((confirmed.item.item_id.as_str(), confirmed.parent.item_id.as_str(), confirmed.item_tag.as_str()), ("F1", "P1", "e-1"));
}

#[test]
fn a_files_answer_carries_its_content_as_hashed_and_a_directorys_none() {
    let file = to_confirmed_item(&answered_file(), &drive(), KnownContent::Nothing).expect("readable");
    assert_eq!(file.content, Some(ContentVersion::Hashed { size: 12, mtime: 1_714_557_600, mtime_nsec: 0, hash: Some("hash-1".into()), content_tag: Some("c-1".into()) }));

    let directory = answered_item("D2", Some("P1"), "docs", None, Some("e-2"));
    assert_eq!(to_confirmed_item(&directory, &drive(), KnownContent::Nothing).expect("readable").content, None);
}

/// The root has no parent: an answer of it is no answer of a step.
#[test]
fn an_answer_with_no_id_no_parent_no_name_or_no_item_tag_is_unreadable() {
    let unreadable = [
        CloudItemState { item: reference_in("d1", ""), ..answered_file() },
        CloudItemState { parent: None, ..answered_file() },
        CloudItemState { parent: Some(reference_in("d1", "")), ..answered_file() },
        CloudItemState { name: String::new(), ..answered_file() },
        CloudItemState { item_tag: None, ..answered_file() },
        CloudItemState { item_tag: Some(ItemTag::new("")), ..answered_file() },
    ];
    for answer in unreadable {
        let read = to_confirmed_item(&answer, &drive(), KnownContent::Sent { size: 12, hash: &"hash-1".into() });
        assert!(matches!(read, Err(StepFailure::AnswerUnreadable { .. })), "{answer:?}: {read:?}");
    }
}

/// A request that went through is confirmed though its answer gives the file no valid size: with the
/// size that was sent, of the hash that was sent and of no other nor of none, and, of a move, with the
/// row's, of the content the row knows and of no other.
/// A size the answer gives is never put aside for one the step knows.
#[test]
fn an_answer_with_no_valid_size_is_confirmed_with_the_size_the_step_knows() {
    let answer = CloudItemState { content: Some(CloudContent { size: None, ..answered_content(0, Some("hash-1"), Some("c-1")) }), ..answered_file() };
    let confirmed_size = |answer: &CloudItemState, known: KnownContent<'_>| to_confirmed_item(answer, &drive(), known).ok().map(|confirmed| confirmed.content.expect("a file's").size());
    let of_row = |content_tag: Option<&str>| ContentVersion::Hashed { size: 34, mtime: 1, mtime_nsec: 0, hash: None, content_tag: content_tag.map(Into::into) };
    let changed_here = ContentVersion::ChangedHere { size: 34, mtime: 1, mtime_nsec: 0, change_count: 1 };
    let (same, other, untagged) = (of_row(Some("c-1")), of_row(Some("c-0")), of_row(None));
    let (sent, not_sent) = ("hash-1".into(), "hash-0".into());
    for (known, size) in [
        (KnownContent::Sent { size: 12, hash: &sent }, Some(12)),
        (KnownContent::Sent { size: 0, hash: &sent }, Some(0)),
        (KnownContent::Sent { size: 12, hash: &not_sent }, None),
        (KnownContent::OfRow(Some(&same)), Some(34)),
        (KnownContent::OfRow(Some(&other)), None),
        (KnownContent::OfRow(Some(&untagged)), None),
        (KnownContent::OfRow(Some(&changed_here)), None),
        (KnownContent::OfRow(None), None),
        (KnownContent::Nothing, None),
    ] {
        assert_eq!(confirmed_size(&answer, known), size, "{known:?}");
        assert_eq!(confirmed_size(&answered_file(), known), Some(12), "{known:?}");
    }
    let untagged_answer = CloudItemState { content: Some(CloudContent { size: None, ..answered_content(0, Some("hash-1"), None) }), ..answered_file() };
    assert_eq!(confirmed_size(&untagged_answer, KnownContent::OfRow(Some(&untagged))), None, "no tag on either is not one tag on both");
    let unhashed_answer = CloudItemState { content: Some(CloudContent { size: None, ..answered_content(0, None, Some("c-1")) }), ..answered_file() };
    assert_eq!(confirmed_size(&unhashed_answer, KnownContent::Sent { size: 12, hash: &sent }), None, "an answer with no hash does not say whose size it is");
}

/// The cloud spells one drive's id in more than one case; an answer of another drive keeps
/// that drive.
#[test]
fn a_drive_id_spelt_in_another_case_is_the_folders_drive() {
    let same = to_confirmed_item(&answered_file(), &drive(), KnownContent::Nothing).expect("readable");
    assert_eq!((same.item.drive_id.as_str(), same.parent.drive_id.as_str()), ("d1", "d1"));

    let in_capitals = CloudItemState { item: reference_in("D1", "F1"), parent: Some(reference_in("D1", "P1")), ..answered_file() };
    let in_capitals = to_confirmed_item(&in_capitals, &drive(), KnownContent::Nothing).expect("readable");
    assert_eq!((in_capitals.item.drive_id.as_str(), in_capitals.parent.drive_id.as_str()), ("d1", "d1"));

    let other = CloudItemState { item: reference_in("another", "F1"), parent: Some(reference_in("another", "P1")), ..answered_file() };
    let other = to_confirmed_item(&other, &drive(), KnownContent::Nothing).expect("readable");
    assert_eq!((other.item.drive_id.as_str(), other.parent.drive_id.as_str()), ("another", "another"));
}

/// A Business answer in another case names another drive, not this folder's drive.
#[test]
fn an_opaque_drive_id_is_not_matched_by_ignoring_case() {
    let own = DriveId::new("b!AbC9D1E2_Gh-Jk").unwrap();
    for answered in ["b!AbC9D1E2_Gh-Jk", "b!abc9d1e2_gh-jk"] {
        let answer = CloudItemState { item: reference_in(answered, "F1"), parent: Some(reference_in(answered, "P1")), ..answered_file() };
        let found = to_confirmed_item(&answer, &own, KnownContent::Nothing).expect("readable");
        assert_eq!(found.item.drive_id.as_str(), answered);
        assert_eq!(found.parent.drive_id.as_str(), answered);
    }
}

fn hashed(content_tag: Option<&str>) -> Option<ContentVersion> {
    Some(ContentVersion::Hashed { size: 1, mtime: 1, mtime_nsec: 0, hash: None, content_tag: content_tag.map(Into::into) })
}

/// Versions planned with the item tag `item_tag`, a cloud content of `cloud_tag` and a
/// synced content of `synced_tag`.
fn planned(item_tag: Option<&str>, cloud_tag: Option<&str>, synced_tag: Option<&str>) -> ItemVersions {
    ItemVersions { cloud: Some(ItemVersion { place: None, content: hashed(cloud_tag) }), ..versions(item_tag, hashed(synced_tag)) }
}

fn precondition(item_tag: Option<&str>, cloud_tag: Option<&str>, synced_tag: Option<&str>) -> WritePrecondition {
    WritePrecondition { item_tag: item_tag.map(ItemTag::new), cloud_content_tag: cloud_tag.map(Into::into), synced_content_tag: synced_tag.map(Into::into) }
}

/// Which of them the service checks is the drive's (`CloudDrive::meets_precondition`).
#[test]
fn a_precondition_says_every_tag_the_versions_were_planned_from() {
    let item = planned(Some("e-9"), Some("c-cloud"), Some("c-synced"));
    for kind in [WriteKind::Item, WriteKind::Content] {
        assert_eq!(decide_precondition(&item, kind), Some(precondition(Some("e-9"), Some("c-cloud"), Some("c-synced"))), "{kind:?}");
    }
}

/// The cloud's content tag alone says nothing of the item's place: a move is not guarded
/// by it.
#[test]
fn a_write_of_the_item_has_no_precondition_without_its_tag_or_the_synced_contents() {
    assert_eq!(decide_precondition(&planned(None, None, Some("c-9")), WriteKind::Item), Some(precondition(None, None, Some("c-9"))));
    let changed_here = Some(ContentVersion::ChangedHere { size: 1, mtime: 1, mtime_nsec: 0, change_count: 1 });
    let no_tag = Some(ContentVersion::Hashed { size: 1, mtime: 1, mtime_nsec: 0, hash: Some("h".into()), content_tag: None });
    for synced_content in [None, changed_here, no_tag] {
        assert_eq!(decide_precondition(&versions(None, synced_content.clone()), WriteKind::Item), None, "{synced_content:?}");
    }
    assert_eq!(decide_precondition(&planned(None, Some("c-cloud"), None), WriteKind::Item), None);
}

#[test]
fn a_write_of_a_content_has_one_with_any_tag() {
    assert_eq!(decide_precondition(&planned(None, Some("c-cloud"), None), WriteKind::Content), Some(precondition(None, Some("c-cloud"), None)));
    assert_eq!(decide_precondition(&planned(None, None, Some("c-synced")), WriteKind::Content), Some(precondition(None, None, Some("c-synced"))));
    assert_eq!(decide_precondition(&planned(Some("e-9"), None, None), WriteKind::Content), Some(precondition(Some("e-9"), None, None)));
    assert_eq!(decide_precondition(&versions(None, None), WriteKind::Content), None);
}

/// A request that follows a read is guarded by the tags just read: a removal by the item tag,
/// else by the content tag.
#[test]
fn the_precondition_of_an_answer_is_its_tags() {
    assert_eq!(to_precondition_of_answer(&answered_file()), precondition(Some("e-1"), Some("c-1"), Some("c-1")));
    let content_tag_alone = answered_item("F2", Some("P1"), "b.txt", Some(answered_content(1, None, Some("c-2"))), None);
    assert_eq!(to_precondition_of_answer(&content_tag_alone), precondition(None, Some("c-2"), Some("c-2")), "the synced content tag is what a removal falls back to");
    let untagged = answered_item("D", Some("P"), "docs", None, None);
    assert_eq!(to_precondition_of_answer(&untagged), precondition(None, None, None));
}

#[test]
fn a_file_holds_a_content_by_its_hash_and_an_empty_one_with_no_hash_the_empty_content() {
    let (sent, empty) = (ContentHash::new("hash-1"), ContentHash::new("empty"));
    assert!(holds_content(&answered_file(), &sent, &empty));
    assert!(!holds_content(&answered_file(), &ContentHash::new("hash-2"), &empty));

    let unhashed = |size| answered_item("F", Some("P"), "a.txt", Some(answered_content(size, None, Some("c"))), Some("e"));
    assert!(holds_content(&unhashed(0), &empty, &empty), "an empty file the cloud gives no hash of");
    assert!(!holds_content(&unhashed(0), &sent, &empty));
    assert!(!holds_content(&unhashed(3), &empty, &empty));
    assert!(!holds_content(&answered_item("D", Some("P"), "a.txt", None, Some("e")), &empty, &empty), "a directory holds no content");
}

#[test]
fn a_file_is_empty_by_its_size_or_with_none_by_its_hash() {
    let empty = ContentHash::new("empty");
    let file = |size: Option<u64>, hash: Option<&str>| answered_item("F", Some("P"), "a.txt", Some(CloudContent { size, ..answered_content(0, hash, Some("c")) }), Some("e"));
    for (size, hash, is_empty) in [(Some(0), None, true), (Some(3), None, false), (None, Some("empty"), true), (None, Some("hash-1"), false), (None, None, false)] {
        assert_eq!(is_empty_file(&file(size, hash), &empty), is_empty, "{size:?} {hash:?}");
    }
    assert!(!is_empty_file(&answered_item("D", Some("P"), "a", None, Some("e")), &empty), "a directory is no file");
}

#[test]
fn a_name_that_is_not_utf8_is_refused_for_good_and_any_other_is_given_as_it_is() {
    assert_eq!(to_sent_name(OsStr::new("Отчёт.txt")), Ok("Отчёт.txt"));
    assert!(matches!(to_sent_name(OsStr::from_bytes(&[b'a', 0xff])), Err(StepRefusal::RefusedForGood { .. })));
}
