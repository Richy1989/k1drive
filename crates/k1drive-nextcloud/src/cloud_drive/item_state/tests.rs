use super::*;

fn drive() -> DriveId {
    DriveId::new("example.org/me").unwrap()
}

fn folder(etag: &str, is_encrypted: bool) -> DavEntry {
    DavEntry { path: "/x".into(), id: "5".into(), etag: etag.into(), mtime: 0, kind: DavKind::Folder { is_encrypted }, data_fingerprint: None }
}

#[test]
fn a_files_state_holds_its_content_and_its_tags() {
    let entry = DavEntry { path: "/x/a".into(), id: "9".into(), etag: "e".into(), mtime: 12, kind: DavKind::File { size: 3, mime: None, sha1: Some("client supplied".into()) }, data_fingerprint: None };
    let state = to_item_state(&entry, &drive(), Some("5"), "a");
    assert_eq!((state.item.item_id.as_str(), state.parent.as_ref().unwrap().item_id.as_str(), state.name.as_str()), ("9", "5", "a"));
    let content = state.content.clone().unwrap();
    assert_eq!((content.size, content.mtime, content.hash, content.content_tag), (Some(3), 12, None, Some(ContentTag::new("e"))));
    let renamed = to_item_state(&entry, &drive(), Some("5"), "b");
    assert_eq!(renamed.content, state.content);
    assert_ne!(renamed.item_tag, state.item_tag);
}

#[test]
fn a_folders_state_does_not_move_with_what_is_in_it() {
    assert_eq!(to_item_state(&folder("e1", false), &drive(), Some("1"), "f"), to_item_state(&folder("e2", false), &drive(), Some("1"), "f"));
}

#[test]
fn a_folder_encrypted_end_to_end_is_not_shown() {
    assert_eq!(to_item_state(&folder("e", true), &drive(), Some("1"), "f").placement, Placement::Skipped(SkipReason::Unsupported));
}
