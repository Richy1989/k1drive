//! A store with a folder shared with the account: the shortcut `S`, shown in the root of the
//! account's drive, which points to the folder `T` of the other drive, listed.

use super::listed_drive::{in_other_drive, listed_directory, listed_file, listed_shortcut, other_reference, store_with_listed_root, write_listing_of_changes};
use super::shown_items::{row, show};
use crate::cloud_file_system::{CloudFileSystem, CloudFileSystemId};
use crate::model::{ChangePageEnd, CloudChange, Item, LocalItemId, LocalVersionChange};
use crate::sync_plan::ItemVersions;
use crate::{ListedChangeOutcome, StepCommitOutcome, TreeStore};

/// The folder `item_id` of the other drive, as the account has it.
pub(crate) fn find_shared_folder(store: &mut TreeStore, item_id: &str) -> Option<CloudFileSystem> {
    store.item_store().reader().read_cloud_file_systems().unwrap().find_of_folder(&other_reference(item_id)).cloned()
}

/// Its id.
pub(crate) fn shared_folder_id(store: &mut TreeStore, item_id: &str) -> CloudFileSystemId {
    find_shared_folder(store, item_id).unwrap_or_else(|| panic!("the folder {item_id} is not shared with the account")).id
}

/// One full listing of `file_system` that says `changes` in one page and ends with the change
/// cursor `cursor`; what became of each change.
pub(crate) fn write_full_listing(store: &mut TreeStore, file_system: CloudFileSystemId, changes: &[CloudChange], cursor: &str) -> Vec<ListedChangeOutcome> {
    let listing = store.item_store().begin_full_listing(file_system).unwrap();
    let outcome = store.item_store().write_listed_changes(listing.id, changes, listing.began_at_count, &ChangePageEnd::UpToDate(cursor.into())).unwrap();
    assert!(outcome.is_cursor_written(), "the listing left something to read again: {outcome:?}");
    outcome.changes
}

/// The same of a listing of changes.
pub(crate) fn write_delta_listing(store: &mut TreeStore, file_system: CloudFileSystemId, changes: &[CloudChange], cursor: &str) -> Vec<ListedChangeOutcome> {
    let listing = store.item_store().begin_delta_listing(file_system).unwrap();
    let outcome = store.item_store().write_listed_changes(listing.id, changes, listing.began_at_count, &ChangePageEnd::UpToDate(cursor.into())).unwrap();
    assert!(outcome.is_cursor_written(), "the listing left something to read again: {outcome:?}");
    outcome.changes
}

/// A store with the shortcut `S` shown as `shared`, whose folder's first listing ended.
pub(crate) struct SharedFolder {
    pub(crate) store: TreeStore,
    /// The row of the shortcut, the directory the folder is shown at.
    pub(crate) shortcut: LocalItemId,
    pub(crate) id: CloudFileSystemId,
}

impl SharedFolder {
    pub(crate) fn listed() -> Self {
        let mut store = store_with_listed_root();
        write_listing_of_changes(&mut store, &[listed_shortcut("S", "R", "shared", "T")]);
        let shortcut = show(&mut store, "S");
        let id = shared_folder_id(&mut store, "T");
        write_full_listing(&mut store, id, &[], "folder-link");
        Self { store, shortcut, id }
    }

    /// A listing of changes of the shared folder says `changes`, of the other drive.
    pub(crate) fn list(&mut self, changes: &[CloudChange]) -> Vec<ListedChangeOutcome> {
        write_delta_listing(&mut self.store, self.id, changes, "folder-link")
    }

    /// A listing names the file `item_id` in the owner's folder `parent`, and the folder shows
    /// it.
    pub(crate) fn show_file(&mut self, item_id: &str, parent: &str, name: &str) -> LocalItemId {
        self.list(&[in_other_drive(listed_file(item_id, parent, name, (3, &format!("h-{item_id}")), &format!("e-{item_id}")))]);
        self.show(item_id)
    }

    /// A listing names the directory `item_id` in the owner's folder `parent`, and the folder
    /// shows it.
    pub(crate) fn show_directory(&mut self, item_id: &str, parent: &str, name: &str) -> LocalItemId {
        self.list(&[in_other_drive(listed_directory(item_id, parent, name, &format!("e-{item_id}")))]);
        self.show(item_id)
    }

    /// The folder shows the owner's item `item_id`, which a listing named.
    pub(crate) fn show(&mut self, item_id: &str) -> LocalItemId {
        let listed = self.find(item_id).unwrap_or_else(|| panic!("the owner's item {item_id} has no row"));
        assert_eq!(self.store.item_store().commit_show_item(&ItemVersions::of(&listed), false).unwrap(), StepCommitOutcome::Written);
        listed.local_item_id
    }

    /// The row bound to the owner's item `item_id`.
    pub(crate) fn find(&mut self, item_id: &str) -> Option<Item> {
        self.store.item_store().find_bound_item(&other_reference(item_id)).unwrap()
    }

    /// A program removes `item`.
    pub(crate) fn remove(&mut self, item: LocalItemId) {
        self.store.item_store().apply(&LocalVersionChange::Removed { item }).unwrap();
    }

    pub(crate) fn row(&mut self, item: LocalItemId) -> Item {
        row(&mut self.store, item)
    }
}
