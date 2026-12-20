//! A listing of the cloud as a test gives it to the store: the changes of a page, and a
//! store whose drive, `d1`, and root, `R`, a full listing told of.

use crate::model::{ChangePageEnd, CloudChange, CloudContent, CloudItemId, CloudItemKind, CloudItemReference, CloudItemState, DriveId, ItemTag, Placement};
use crate::{CloudFileSystemId, TreeStore};

/// The item `item_id` of the tests' drive.
pub(crate) fn reference(item_id: &str) -> CloudItemReference {
    CloudItemReference { drive_id: DriveId::new("d1").unwrap(), item_id: CloudItemId::new(item_id) }
}

/// An item of the tests' drive as a listing gives it: `id` in `parent` (none for the root)
/// under `name`, with the item tag `item_tag`; a file when it has a `content`, a directory
/// otherwise.
pub(crate) fn listed_state(id: &str, parent: Option<&str>, name: &str, content: Option<CloudContent>, item_tag: &str) -> CloudItemState {
    CloudItemState {
        item: reference(id),
        parent: parent.map(reference),
        name: name.into(),
        kind: if content.is_some() { CloudItemKind::File } else { CloudItemKind::Directory },
        content,
        item_tag: Some(ItemTag::new(item_tag)),
        placement: Placement::Placed,
        child_count: None, created_at: None,
        web_link_extension: None,
        shortcut_target: None,
    }
}

/// A file's content as a listing gives it: `size` bytes of the hash `hash`, whose content
/// tag is `c-<hash>`, last changed at `mtime`.
pub(crate) fn listed_file_content(size: u64, mtime: i64, hash: &str) -> CloudContent {
    CloudContent { size: Some(size), mtime, hash: Some(hash.into()), content_tag: Some(format!("c-{hash}").into()), mime: None }
}

/// The root of the drive as a listing gives it.
pub(crate) fn listed_root() -> CloudChange {
    CloudChange::Root(listed_state("R", None, "", None, "e-R"))
}

/// The directory `id` as a listing gives it: in `parent` under `name`, with the item tag
/// `item_tag`.
pub(crate) fn listed_directory(id: &str, parent: &str, name: &str, item_tag: &str) -> CloudChange {
    CloudChange::Present(listed_state(id, Some(parent), name, None, item_tag))
}

/// The file `id` as a listing gives it: in `parent` under `name`, with a content of `size`
/// bytes and the hash `hash`, whose content tag is `c-<hash>`, and the item tag `item_tag`.
pub(crate) fn listed_file(id: &str, parent: &str, name: &str, (size, hash): (u64, &str), item_tag: &str) -> CloudChange {
    CloudChange::Present(listed_state(id, Some(parent), name, Some(listed_file_content(size, 1000, hash)), item_tag))
}

/// The OneNote notebook `id` as a listing gives it: a web link in `parent`, `name` in the cloud
/// and `<name>.onenote.html` in the folder, with the item tag `e-<id>`.
pub(crate) fn listed_notebook(id: &str, parent: &str, name: &str) -> CloudChange {
    let state = listed_state(id, Some(parent), name, Some(listed_file_content(120, 1000, "h-page")), &format!("e-{id}"));
    CloudChange::Present(CloudItemState { web_link_extension: Some(".onenote.html".to_owned()), ..state })
}

/// `change`, of an item the folder cannot show.
pub(crate) fn not_placed(change: CloudChange) -> CloudChange {
    match change {
        CloudChange::Present(state) => CloudChange::Present(CloudItemState { placement: Placement::Skipped(crate::model::SkipReason::Unsupported), ..state }),
        other => other,
    }
}

pub(crate) fn listed_gone(id: &str) -> CloudChange {
    CloudChange::Removed(CloudItemId::new(id))
}

/// The item `item_id` of the other drive, `d2`, whose folders the tests' shortcuts point to.
pub(crate) fn other_reference(item_id: &str) -> CloudItemReference {
    CloudItemReference { drive_id: DriveId::new("d2").unwrap(), item_id: CloudItemId::new(item_id) }
}

/// `change`, of an item of the other drive: its item and its parent are there.
pub(crate) fn in_other_drive(change: CloudChange) -> CloudChange {
    match change {
        CloudChange::Present(state) => {
            let item = other_reference(state.item.item_id.as_str());
            let parent = state.parent.map(|parent| other_reference(parent.item_id.as_str()));
            CloudChange::Present(CloudItemState { item, parent, ..state })
        }
        other => other,
    }
}

/// The shortcut `id` as the drive's listing gives it: a directory in `parent` under `name`,
/// which points to the folder `target` of the other drive.
pub(crate) fn listed_shortcut(id: &str, parent: &str, name: &str, target: &str) -> CloudChange {
    let state = listed_state(id, Some(parent), name, None, &format!("e-{id}"));
    CloudChange::Present(CloudItemState { shortcut_target: Some(other_reference(target)), ..state })
}

/// A store that knows its drive, whose root a full listing told of and ended.
pub(crate) fn store_with_listed_root() -> TreeStore {
    let mut store = TreeStore::in_memory().unwrap();
    store.set_drive_id("d1").unwrap();
    let listing = store.item_store().begin_full_listing(CloudFileSystemId::OWN).unwrap();
    let outcome = store.item_store().write_listed_changes(listing.id, &[listed_root()], listing.began_at_count, &ChangePageEnd::UpToDate("link-0".into())).unwrap();
    assert!(outcome.is_cursor_written());
    store
}

/// A listing of changes that begins now, says `changes` in one page and ends.
pub(crate) fn write_listing_of_changes(store: &mut TreeStore, changes: &[CloudChange]) {
    let listing = store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
    let outcome = store.item_store().write_listed_changes(listing.id, changes, listing.began_at_count, &ChangePageEnd::UpToDate("link".into())).unwrap();
    assert!(outcome.is_cursor_written(), "the listing left something to read again: {outcome:?}");
    assert!(outcome.changes.iter().all(|change| *change == crate::ListedChangeOutcome::Written), "the listing was not written whole: {outcome:?}");
}
