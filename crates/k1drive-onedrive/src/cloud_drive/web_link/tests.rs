use k1drive_cloud::{CloudItemId, CloudItemReference, ContentHasher, DriveId, ItemTag};
use serde_json::json;

use super::*;

fn item(value: serde_json::Value) -> DriveItem {
    serde_json::from_value(value).unwrap()
}

const PAGE: &str = "https://onedrive.live.com/personal/c/_layouts/15/doc.aspx?resid=N&cid=c";

fn notebook(page: Option<&str>) -> DriveItem {
    let mut value = json!({
        "id": "C!sN", "name": "Notes", "eTag": "\"{N},3\"", "size": 22522,
        "package": {"type": "oneNote"}, "folder": {"childCount": 2},
        "parentReference": {"id": "C!sR", "driveId": "c"},
        "fileSystemInfo": {"lastModifiedDateTime": "2026-12-18T16:15:08Z"}
    });
    if let Some(page) = page {
        value["webUrl"] = json!(page);
    }
    item(value)
}

/// What Graph says of the notebook as of any item.
fn package_state() -> CloudItemState {
    let reference = |id: &str| CloudItemReference { drive_id: DriveId::new("c").unwrap(), item_id: CloudItemId::new(id) };
    CloudItemState {
        item: reference("C!sN"),
        parent: Some(reference("C!sR")),
        name: "Notes".into(),
        kind: CloudItemKind::Directory,
        content: None,
        item_tag: Some(ItemTag::new("\"{N},3\"")),
        placement: Placement::Skipped(SkipReason::Unsupported),
        child_count: Some(2),
        created_at: Some(1_700_000_000),
        web_link_extension: None,
        shortcut_target: None,
    }
}

#[test]
fn a_notebook_is_a_web_link_and_no_other_item_is() {
    assert!(is_notebook(&notebook(Some(PAGE))));
    assert_eq!(page_of(&notebook(Some(PAGE))), Some(PAGE));
    for page in [None, Some("")] {
        assert!(is_notebook(&notebook(page)), "one with no page is a web link, not placed");
        assert_eq!(page_of(&notebook(page)), None);
    }
    let shared = item(json!({"id": "S", "name": "Shared notes", "package": {"type": "oneNote"}, "remoteItem": {"id": "x"}, "webUrl": PAGE}));
    assert!(!is_notebook(&shared), "a shortcut to a notebook is decided as a shortcut");
    let other = item(json!({"id": "P", "name": "Album", "package": {"type": "album"}, "webUrl": PAGE}));
    assert!(!is_notebook(&other), "a package of another type");
    let folder = item(json!({"id": "F", "name": "Notes", "folder": {"childCount": 0}, "webUrl": PAGE}));
    assert!(!is_notebook(&folder));
    assert!([shared, other, folder].iter().all(|item| page_of(item).is_none()), "a page every item has is no notebook's");
}

#[test]
fn a_notebooks_state_is_a_file_that_opens_its_page() {
    let file = to_web_link(package_state(), &notebook(Some(PAGE)));
    assert_eq!((&file.item, &file.parent, &file.name), (&package_state().item, &package_state().parent, &package_state().name), "the notebook itself, where Graph has it");
    assert_eq!((file.kind, file.placement, file.child_count, file.web_link_extension.as_deref()), (CloudItemKind::File, Placement::Placed, None, Some(".onenote.html")));
    assert_eq!((file.item_tag, file.created_at), (package_state().item_tag, Some(1_700_000_000)));

    let bytes = k1drive_cloud::web_link::bytes_of(PAGE);
    let mut hasher = QuickXor::new();
    ContentHasher::update(&mut hasher, &bytes);
    let content = file.content.unwrap();
    assert_eq!((content.size, content.mtime), (Some(bytes.len() as u64), 1_797_610_508), "the page's bytes, not the notebook's 22522");
    assert_eq!(content.hash, Some(ContentHasher::finish(&hasher)), "QuickXorHash, the drive's own kind");
    assert_eq!((content.content_tag, content.mime.as_deref()), (None, Some("text/html")));

    let unplaced = to_web_link(package_state(), &notebook(None));
    assert_eq!((unplaced.kind, unplaced.placement), (CloudItemKind::File, Placement::Skipped(SkipReason::Unsupported)), "no page to open");
}
