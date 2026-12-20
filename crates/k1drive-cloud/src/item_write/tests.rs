use super::*;
use crate::cloud_item::{CloudContent, CloudItemKind, CloudItemReference, DriveId, Placement};

fn precondition(item: Option<&str>, cloud: Option<&str>, synced: Option<&str>) -> WritePrecondition {
    WritePrecondition { item_tag: item.map(ItemTag::new), cloud_content_tag: cloud.map(ContentTag::new), synced_content_tag: synced.map(ContentTag::new) }
}

fn found(item_tag: Option<&str>, content_tag: Option<&str>) -> CloudItemState {
    CloudItemState {
        item: CloudItemReference { drive_id: DriveId::new("d").unwrap(), item_id: CloudItemId::new("F") },
        parent: None,
        name: "a".into(),
        kind: CloudItemKind::File,
        content: Some(CloudContent { size: Some(1), mtime: 0, hash: None, content_tag: content_tag.map(ContentTag::new), mime: None }),
        item_tag: item_tag.map(ItemTag::new),
        placement: Placement::Placed,
        child_count: None,
        created_at: None,
        web_link_extension: None,
        shortcut_target: None,
    }
}

#[test]
fn an_items_write_is_guarded_by_its_item_tag_else_the_synced_content_tag() {
    let guard = |item, cloud, synced| precondition(item, cloud, synced).guard(WriteKind::Item);
    assert_eq!(guard(Some("e"), Some("c-cloud"), Some("c-synced")), Some(WriteGuard::ItemTag(ItemTag::new("e"))));
    assert_eq!(guard(None, Some("c-cloud"), Some("c-synced")), Some(WriteGuard::ContentTag(ContentTag::new("c-synced"))), "the cloud's content does not guard a move");
    assert_eq!(guard(None, Some("c-cloud"), None), None);
}

/// A content is guarded by the content tag of what the cloud has, which a rename does not raise.
#[test]
fn a_content_is_guarded_by_the_clouds_content_tag_else_the_synced_one_else_the_item_tag() {
    let guard = |item, cloud, synced| precondition(item, cloud, synced).guard(WriteKind::Content);
    assert_eq!(guard(Some("e"), Some("c-cloud"), Some("c-synced")), Some(WriteGuard::ContentTag(ContentTag::new("c-cloud"))));
    assert_eq!(guard(Some("e"), None, Some("c-synced")), Some(WriteGuard::ContentTag(ContentTag::new("c-synced"))));
    assert_eq!(guard(Some("e"), None, None), Some(WriteGuard::ItemTag(ItemTag::new("e"))));
    assert_eq!(guard(None, None, None), None);
}

#[test]
fn a_found_item_meets_a_precondition_by_the_tag_its_write_is_guarded_with() {
    let planned = precondition(Some("e"), Some("c"), None);
    assert!(planned.is_met_by(&found(Some("e"), Some("other")), WriteKind::Item));
    assert!(!planned.is_met_by(&found(Some("e2"), Some("c")), WriteKind::Item));
    assert!(planned.is_met_by(&found(Some("e2"), Some("c")), WriteKind::Content), "a rename moves the item tag, not the content's");
    assert!(!planned.is_met_by(&found(Some("e"), Some("c2")), WriteKind::Content));
    assert!(!precondition(None, None, None).is_met_by(&found(Some("e"), Some("c")), WriteKind::Item), "never where nothing guards");
}
