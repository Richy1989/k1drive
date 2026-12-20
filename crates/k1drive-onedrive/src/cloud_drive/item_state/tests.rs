use serde_json::json;

use super::*;
use crate::quickxor::QuickXor;

fn item(value: serde_json::Value) -> DriveItem {
    serde_json::from_value(value).unwrap()
}

fn own() -> DriveId {
    DriveId::new("d0").unwrap()
}

fn present(value: serde_json::Value) -> CloudItemState {
    match to_change(&item(value.clone()), Some(&own())).unwrap() {
        CloudChange::Present(state) => state,
        other => panic!("{value}: {other:?}"),
    }
}

#[test]
fn a_file_item_becomes_a_placed_file_state() {
    let hash = QuickXor::new().finish_base64();
    let state = present(json!({
        "id": "F", "name": "a.jpg", "size": 7, "eTag": "e", "cTag": "c",
        "parentReference": {"id": "R", "driveId": "d0"},
        "file": {"mimeType": "image/jpeg", "hashes": {"quickXorHash": hash}},
        "fileSystemInfo": {"lastModifiedDateTime": "2024-05-01T10:00:00Z"}
    }));
    assert_eq!((state.kind, state.placement, state.name.as_str()), (CloudItemKind::File, Placement::Placed, "a.jpg"));
    assert_eq!(state.parent.map(|parent| parent.item_id), Some(CloudItemId::new("R")));
    assert_eq!(state.item_tag, Some(ItemTag::new("e")));
    let content = state.content.unwrap();
    assert_eq!((content.size, content.mtime, content.mime.as_deref()), (Some(7), 1_714_557_600, Some("image/jpeg")));
    assert_eq!((content.hash, content.content_tag), (Some(ContentHash::new(hash)), Some(ContentTag::new("c"))));
}

#[test]
fn the_root_removals_and_directories_are_told_apart() {
    let root = to_change(&item(json!({"id": "R", "name": "root", "root": {}, "folder": {}})), Some(&own())).unwrap();
    let CloudChange::Root(root) = root else { panic!("{root:?}") };
    assert_eq!((root.parent, root.name.as_str(), root.kind, root.placement), (None, "", CloudItemKind::Directory, Placement::Placed));
    assert_eq!(to_change(&item(json!({"id": "X", "deleted": {"state": "deleted"}})), None).unwrap(), CloudChange::Removed(CloudItemId::new("X")));
    let directory = present(json!({"id": "D", "name": "d", "size": 999, "folder": {"childCount": 0}, "parentReference": {"id": "R"}}));
    assert_eq!((directory.kind, directory.content, directory.child_count), (CloudItemKind::Directory, None, Some(0)), "a directory's size is its content's, not a file's");
}

#[test]
fn an_item_of_onedrives_own_kinds_is_not_placed() {
    let cases = [
        (json!({"id": "2", "name": "Personal Vault", "folder": {}, "specialFolder": {"name": "vault"}, "parentReference": {"id": "R"}}), SkipReason::PersonalVault),
        (json!({"id": "3", "name": "shared", "folder": {}, "remoteItem": {"id": "x"}, "parentReference": {"id": "R"}}), SkipReason::Shared),
        (json!({"id": "4", "name": "Shared", "package": {"type": "oneNote"}, "remoteItem": {"id": "x"}, "parentReference": {"id": "R"}}), SkipReason::Shared),
        (json!({"id": "5", "name": "Album", "package": {"type": "album"}, "folder": {}, "parentReference": {"id": "R"}}), SkipReason::Unsupported),
        (json!({"id": "6", "name": "odd", "parentReference": {"id": "R"}}), SkipReason::Unsupported),
    ];
    for (value, reason) in cases {
        assert_eq!(present(value.clone()).placement, Placement::Skipped(reason), "{value}");
    }
    let album = present(json!({"id": "5", "name": "Album", "package": {"type": "album"}, "parentReference": {"id": "R"}}));
    assert_eq!((album.kind, album.content), (CloudItemKind::Directory, None), "a package of another type is no file");
    for name in ["..", ".k1drive-new-1", &"я".repeat(128)] {
        assert_eq!(present(json!({"id": "7", "name": name, "file": {}, "parentReference": {"id": "R"}})).placement, Placement::Placed, "the folder's own reasons are the listing's: {name}");
    }
}

#[test]
fn an_item_is_in_the_drive_its_answer_names_else_in_the_drives_own() {
    let named = present(json!({"id": "F", "name": "a", "file": {}, "parentReference": {"id": "P", "driveId": "D1"}}));
    assert_eq!((named.item.drive_id.as_str(), named.parent.unwrap().drive_id.as_str()), ("d1", "d1"));
    let unnamed = present(json!({"id": "F", "name": "a", "file": {}, "parentReference": {"id": "P"}}));
    assert_eq!(unnamed.item.drive_id, own());
    assert!(to_item_state(&item(json!({"id": "F", "name": "a", "file": {}, "parentReference": {"id": "P"}})), None).is_err(), "no drive is known");
}

#[test]
fn a_hash_is_kept_as_its_kind_writes_it_and_one_that_cannot_be_read_is_none() {
    let mut hasher = QuickXor::new();
    hasher.update(b"abc");
    let hash = hasher.finish_base64();
    let with = |text: &str| present(json!({"id": "F", "name": "a", "file": {"hashes": {"quickXorHash": text}}, "parentReference": {"id": "R"}})).content.unwrap().hash;
    assert_eq!(with(&hash), Some(ContentHash::new(hash.clone())));
    assert_eq!(with("not a hash"), None);
    assert_eq!(with("AAAA"), None, "too short for a QuickXorHash");
}

#[test]
fn an_item_whose_answer_names_no_parent_is_never_the_root() {
    let unplaced = present(json!({"id": "D", "name": "d", "folder": {}, "parentReference": {"driveId": "d1"}}));
    assert_eq!(unplaced.parent.map(|parent| parent.item_id), Some(CloudItemId::new("")), "a parent of no id, which the store refuses");
    let root = to_item_state(&item(json!({"id": "R", "root": {}, "folder": {}})), Some(&own())).unwrap();
    assert_eq!(root.parent, None, "no parent is the root's alone");
}

/// A shortcut to a folder of another drive, as Graph lists it in the person's drive: no
/// `folder` of its own, the target's id, drive and kind in `remoteItem`. It is a directory the
/// folder shows, under the shortcut's own name and id, with its target; the target's drive
/// is spelled as `DriveId` spells it.
#[test]
fn a_shortcut_to_a_folder_of_another_drive_is_a_directory_with_its_target() {
    let shortcut = present(json!({
        "id": "d0!s1", "name": "shared_test", "eTag": "e",
        "parentReference": {"id": "R", "driveId": "d0"},
        "remoteItem": {"id": "F3C0!s2", "folder": {"childCount": 1}, "parentReference": {"driveId": "F3C0", "driveType": "personal"}}
    }));
    assert_eq!((shortcut.kind, shortcut.placement, shortcut.content), (CloudItemKind::Directory, Placement::Placed, None));
    assert_eq!((shortcut.item.item_id.as_str(), shortcut.name.as_str()), ("d0!s1", "shared_test"));
    let target = shortcut.shortcut_target.expect("a target");
    assert_eq!((target.drive_id.as_str(), target.item_id.as_str()), ("f3c0", "F3C0!s2"));
    let plain = present(json!({"id": "D", "name": "d", "folder": {}, "parentReference": {"id": "R"}}));
    assert_eq!(plain.shortcut_target, None, "an item that is itself has none");
}

/// A shortcut whose `remoteItem` names the owner's personal drive with its leading zero dropped,
/// and an item of that folder's listing that names it whole, are of one drive: the listing of
/// the shortcut writes what is in it.
#[test]
fn a_shared_folders_drive_named_without_its_leading_zero_is_the_drive_its_items_name() {
    let shortcut = present(json!({
        "id": "d0!s1", "name": "shared_test", "parentReference": {"id": "R", "driveId": "d0"},
        "remoteItem": {"id": "T", "folder": {"childCount": 1}, "parentReference": {"driveId": "24470056F5C3E43", "driveType": "personal"}}
    }));
    let inside = present(json!({"id": "X", "name": "x.txt", "file": {}, "parentReference": {"id": "T", "driveId": "024470056f5c3e43"}}));
    let target = shortcut.shortcut_target.expect("a target");
    assert_eq!(target.drive_id, inside.item.drive_id);
    assert_eq!(target.drive_id.as_str(), "024470056f5c3e43");
}

/// What a shortcut points to decides whether the folder shows it: a file or a OneNote notebook,
/// which is a file to the folder, is `shared`, a SharePoint library `library` whatever it is, and
/// a target in the drive's own items, or one whose id or drive the answer leaves out, `shared`.
/// None of them has a target.
#[test]
fn a_shortcut_to_a_file_a_library_or_the_own_drive_is_skipped() {
    let shortcut = |remote: serde_json::Value| present(json!({"id": "S", "name": "s", "parentReference": {"id": "R", "driveId": "d0"}, "remoteItem": remote}));
    let cases = [
        (json!({"id": "x", "file": {}, "parentReference": {"driveId": "d9", "driveType": "personal"}}), SkipReason::Shared),
        (json!({"id": "x", "folder": {}, "parentReference": {"driveId": "b!lib", "driveType": "documentLibrary"}}), SkipReason::Library),
        (json!({"id": "x", "folder": {}, "parentReference": {"driveId": "D0", "driveType": "personal"}}), SkipReason::Shared),
        (json!({"folder": {}, "parentReference": {"driveId": "d9"}}), SkipReason::Shared),
        (json!({"id": "x", "folder": {}}), SkipReason::Shared),
        (json!({"id": "x", "folder": {"childCount": 2}, "package": {"type": "oneNote"}, "parentReference": {"driveId": "d9", "driveType": "personal"}}), SkipReason::Shared),
    ];
    for (remote, reason) in cases {
        let state = shortcut(remote.clone());
        assert_eq!((state.placement, state.shortcut_target), (Placement::Skipped(reason), None), "{remote}");
    }
}

#[test]
fn a_notebook_is_one_change_a_file_that_opens_it() {
    let notebook = present(json!({
        "id": "N", "name": "Notes", "eTag": "e", "package": {"type": "oneNote"}, "folder": {"childCount": 2},
        "parentReference": {"id": "R"}, "webUrl": "https://onedrive.live.com/personal/d0/_layouts/15/doc.aspx?resid=N&cid=d0"
    }));
    assert_eq!((notebook.item.item_id.as_str(), notebook.kind, notebook.placement), ("N", CloudItemKind::File, Placement::Placed));
    assert_eq!((notebook.name.as_str(), notebook.web_link_extension.as_deref(), notebook.child_count), ("Notes", Some(".onenote.html"), None));

    // What is in it says nothing of it: an ordinary file, in the notebook.
    let section = present(json!({"id": "S", "name": "Untitled Section.one", "size": 5, "file": {"mimeType": "application/msonenote"}, "parentReference": {"id": "N"}}));
    assert_eq!((section.kind, section.placement, section.parent.unwrap().item_id), (CloudItemKind::File, Placement::Placed, CloudItemId::new("N")));
}

/// Graph gives sizes below 0 now and then, to work accounts. A file's is told as none, never as 0,
/// which is an empty file, and so is one Graph leaves out; a directory and a notebook have no size of
/// Graph's to be wrong.
#[test]
fn a_size_below_0_or_left_out_is_no_size_of_a_file_and_nothing_to_a_directory_or_a_notebook() {
    let size = |value: serde_json::Value| present(value).content.map(|content| content.size);
    assert_eq!(size(json!({"id": "F", "name": "Open Notebook.onetoc2", "size": -4783, "file": {}, "parentReference": {"id": "N"}})), Some(None));
    assert_eq!(size(json!({"id": "F", "name": "a", "file": {}, "parentReference": {"id": "R"}})), Some(None), "left out");
    assert_eq!(size(json!({"id": "F", "name": "a", "size": 0, "file": {}, "parentReference": {"id": "R"}})), Some(Some(0)), "an empty file");
    let directory = present(json!({"id": "D", "name": "d", "size": -13572, "folder": {"childCount": 1}, "parentReference": {"id": "R"}}));
    assert_eq!((directory.kind, directory.content, directory.placement), (CloudItemKind::Directory, None, Placement::Placed));
    let notebook = json!({"id": "N", "name": "Notes", "size": -1, "package": {"type": "oneNote"}, "folder": {}, "webUrl": "https://example.com/notes", "parentReference": {"id": "R"}});
    assert_eq!(present(notebook.clone()).placement, Placement::Placed);
    assert!(matches!(size(notebook), Some(Some(1..))), "the page's bytes");
}
