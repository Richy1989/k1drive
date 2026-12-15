use konedrive_cloud::{CloudContent, CloudItemId, CloudItemKind, CloudItemReference, ContentTag, DriveId, ItemTag, Placement};

use super::*;

fn precondition(item: Option<&str>, cloud: Option<&str>, synced: Option<&str>) -> WritePrecondition {
    WritePrecondition { item_tag: item.map(ItemTag::new), cloud_content_tag: cloud.map(ContentTag::new), synced_content_tag: synced.map(ContentTag::new) }
}

fn found(etag: Option<&str>, ctag: Option<&str>) -> CloudItemState {
    CloudItemState {
        item: CloudItemReference { drive_id: DriveId::new("d").unwrap(), item_id: CloudItemId::new("F") },
        parent: None,
        name: "a".into(),
        kind: CloudItemKind::File,
        content: Some(CloudContent { size: 1, mtime: 0, hash: None, content_tag: ctag.map(ContentTag::new), mime: None }),
        item_tag: etag.map(ItemTag::new),
        placement: Placement::Placed,
        child_count: None, created_at: None,
    }
}

#[test]
fn an_items_write_is_guarded_by_its_etag_else_the_synced_ctag() {
    let guard = |item, cloud, synced| decide_guard(&precondition(item, cloud, synced), WriteKind::Item);
    assert_eq!(guard(Some("e"), Some("c-cloud"), Some("c-synced")), Some(WriteGuard::ETag("e".into())));
    assert_eq!(guard(None, Some("c-cloud"), Some("c-synced")), Some(WriteGuard::CTag("c-synced".into())), "the cloud's content does not guard a move");
    assert_eq!(guard(None, Some("c-cloud"), None), None);
    assert_eq!(if_match(&precondition(None, None, None), WriteKind::Item), "", "nothing to guard with");
}

/// A content is guarded by the cTag of what OneDrive has, which a rename does not raise.
#[test]
fn a_content_is_guarded_by_the_clouds_ctag_else_the_synced_one_else_the_etag() {
    let guard = |item, cloud, synced| decide_guard(&precondition(item, cloud, synced), WriteKind::Content);
    assert_eq!(guard(Some("e"), Some("c-cloud"), Some("c-synced")), Some(WriteGuard::CTag("c-cloud".into())));
    assert_eq!(guard(Some("e"), None, Some("c-synced")), Some(WriteGuard::CTag("c-synced".into())));
    assert_eq!(guard(Some("e"), None, None), Some(WriteGuard::ETag("e".into())));
    assert_eq!(guard(None, None, None), None);
}

#[test]
fn a_found_item_meets_a_precondition_by_the_tag_its_write_is_guarded_with() {
    let planned = precondition(Some("e"), Some("c"), None);
    assert!(meets_precondition(&found(Some("e"), Some("other")), &planned, WriteKind::Item));
    assert!(!meets_precondition(&found(Some("e2"), Some("c")), &planned, WriteKind::Item));
    assert!(meets_precondition(&found(Some("e2"), Some("c")), &planned, WriteKind::Content), "a rename moves the eTag, not the content's cTag");
    assert!(!meets_precondition(&found(Some("e"), Some("c2")), &planned, WriteKind::Content));
    assert!(!meets_precondition(&found(Some("e"), Some("c")), &precondition(None, None, None), WriteKind::Item), "never where nothing guards");
}
