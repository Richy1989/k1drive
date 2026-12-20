use super::*;
use crate::drive_api::file_resource::FOLDER_MIME_TYPE;

fn drive() -> DriveId {
    DriveId::new("ROOT").unwrap()
}

fn file(id: &str) -> FileResource {
    FileResource {
        id: id.into(),
        name: format!("{id}.txt"),
        mime_type: "text/plain".into(),
        parents: vec!["ROOT".into()],
        size: Some(3),
        md5_checksum: Some("900150983cd24fb0d6963f7d28e17f72".into()),
        head_revision_id: Some("R1".into()),
        modified_time: Some("2026-12-15T10:00:00.000Z".into()),
        created_time: Some("2026-12-14T10:00:00Z".into()),
        web_view_link: Some(format!("https://drive.google.com/file/d/{id}/view")),
        ..FileResource::default()
    }
}

#[test]
fn a_file_becomes_a_placed_file_with_its_md5_and_head_revision() {
    let state = to_item_state(&file("F"), &drive(), "ROOT");
    assert_eq!((state.kind, state.placement, state.name.as_str()), (CloudItemKind::File, Placement::Placed, "F.txt"));
    assert_eq!(state.parent.unwrap().item_id, CloudItemId::new("ROOT"));
    let content = state.content.unwrap();
    assert_eq!((content.size, content.mtime), (Some(3), 1_797_328_800));
    assert_eq!(content.hash, Some(ContentHash::new("900150983cd24fb0d6963f7d28e17f72")));
    assert_eq!(content.content_tag, Some(ContentTag::new("R1")));
    assert_eq!((state.created_at, state.web_link_extension), (Some(1_797_242_400), None));
    let folder = to_item_state(&FileResource { mime_type: FOLDER_MIME_TYPE.into(), md5_checksum: None, size: None, ..file("D") }, &drive(), "ROOT");
    assert_eq!((folder.kind, folder.content, folder.web_link_extension), (CloudItemKind::Directory, None, None));
    let root = to_item_state(&FileResource { name: "My Drive".into(), parents: vec![], mime_type: FOLDER_MIME_TYPE.into(), ..file("ROOT") }, &drive(), "ROOT");
    assert_eq!((root.parent, root.name.as_str(), root.kind), (None, "", CloudItemKind::Directory));
}

#[test]
fn a_google_document_becomes_a_web_link_whose_content_is_its_page() {
    let sheet = FileResource { name: "Budget".into(), mime_type: "application/vnd.google-apps.spreadsheet".into(), md5_checksum: None, size: None, head_revision_id: None, ..file("S") };
    let state = to_item_state(&sheet, &drive(), "ROOT");
    assert_eq!((state.name.as_str(), state.web_link_extension.as_deref(), state.placement), ("Budget", Some(".gsheet.html"), Placement::Placed));
    let bytes = k1drive_cloud::web_link::bytes_of("https://drive.google.com/file/d/S/view");
    let content = state.content.unwrap();
    assert_eq!((content.size, content.hash, content.content_tag, content.mime.as_deref()), (Some(bytes.len() as u64), Some(Md5Hasher::of(&bytes)), None, Some("text/html")));
    let pageless = to_item_state(&FileResource { web_view_link: None, ..sheet }, &drive(), "ROOT");
    assert_eq!(pageless.placement, Placement::Skipped(SkipReason::Unsupported), "nothing to open");
}

#[test]
fn the_feeds_entries_are_the_root_an_item_or_a_removal() {
    let entry = |file: Option<FileResource>, removed: bool, change_type: &str| Change { change_type: change_type.into(), removed, file_id: "F".into(), file };
    let present = to_change(&entry(Some(file("F")), false, "file"), &drive(), "ROOT");
    assert!(matches!(present, Some(CloudChange::Present(state)) if state.name == "F.txt"));
    let root = FileResource { parents: vec![], mime_type: FOLDER_MIME_TYPE.into(), ..file("ROOT") };
    assert!(matches!(to_change(&Change { file_id: "ROOT".into(), ..entry(Some(root), false, "file") }, &drive(), "ROOT"), Some(CloudChange::Root(_))));
    let gone = Some(CloudChange::Removed(CloudItemId::new("F")));
    assert_eq!(to_change(&entry(None, true, "file"), &drive(), "ROOT"), gone);
    assert_eq!(to_change(&entry(Some(FileResource { trashed: true, ..file("F") }), false, "file"), &drive(), "ROOT"), gone, "in the trash");
    assert_eq!(to_change(&entry(Some(FileResource { parents: vec![], ..file("F") }), false, "file"), &drive(), "ROOT"), gone, "out of My Drive");
    assert_eq!(to_change(&entry(None, false, "drive"), &drive(), "ROOT"), None, "a shared drive's own");
}

#[test]
fn the_item_tag_changes_with_what_a_move_or_removal_must_find_and_nothing_else() {
    let tag = item_tag_of(&file("F"));
    assert_ne!(item_tag_of(&FileResource { name: "G.txt".into(), ..file("F") }), tag);
    assert_ne!(item_tag_of(&FileResource { parents: vec!["P".into()], ..file("F") }), tag);
    assert_ne!(item_tag_of(&FileResource { trashed: true, ..file("F") }), tag);
    assert_ne!(item_tag_of(&FileResource { head_revision_id: Some("R2".into()), ..file("F") }), tag);
    assert_eq!(item_tag_of(&FileResource { modified_time: Some("2026-12-16T00:00:00Z".into()), web_view_link: None, ..file("F") }), tag);
}
