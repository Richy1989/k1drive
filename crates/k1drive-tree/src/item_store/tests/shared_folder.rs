//! A store with a folder shared with the account: the shortcut `S`, shown in the root of the
//! account's drive, which points to the folder `T` of the other drive, listed.

use super::listed_drive::{in_other_drive, listed_directory, listed_file, listed_shortcut, other_reference, store_with_listed_root, write_listing_of_changes};
use super::shown_items::{row, show};
use crate::model::{ChangePageEnd, CloudChange, Item, LocalItemId, LocalVersionChange};
use crate::sync_plan::ItemVersions;
use crate::{ListingRoot, StepCommitOutcome, TreeStore};

/// A store with the shortcut `S` shown as `shared`, whose folder's first listing ended.
pub(crate) struct SharedFolder {
    pub(crate) store: TreeStore,
    /// The row of the shortcut.
    pub(crate) shortcut: LocalItemId,
}

impl SharedFolder {
    pub(crate) fn listed() -> Self {
        let mut store = store_with_listed_root();
        write_listing_of_changes(&mut store, &[listed_shortcut("S", "R", "shared", "T")]);
        let shortcut = show(&mut store, "S");
        let mut shared = Self { store, shortcut };
        shared.list(&[]);
        shared
    }

    /// The first or a later listing of the shared folder says `changes`, of the other drive.
    pub(crate) fn list(&mut self, changes: &[CloudChange]) {
        let root = ListingRoot::Shortcut(self.shortcut);
        let is_listed = self.store.item_store().reader().list_shortcuts_not_listed().unwrap().is_empty();
        let listing = if is_listed { self.store.item_store().begin_delta_listing(root) } else { self.store.item_store().begin_full_listing(root) }.unwrap();
        let outcome = self.store.item_store().write_listed_changes(listing.id, changes, listing.began_at_count, &ChangePageEnd::UpToDate("folder-link".into())).unwrap();
        assert!(outcome.is_cursor_written(), "{outcome:?}");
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
    fn show(&mut self, item_id: &str) -> LocalItemId {
        let listed = self.store.item_store().find_bound_item(&other_reference(item_id)).unwrap().unwrap_or_else(|| panic!("the owner's item {item_id} has no row"));
        assert_eq!(self.store.item_store().commit_show_item(&ItemVersions::of(&listed), false).unwrap(), StepCommitOutcome::Written);
        listed.local_item_id
    }

    /// A program removes `item`.
    pub(crate) fn remove(&mut self, item: LocalItemId) {
        self.store.item_store().apply(&LocalVersionChange::Removed { item }).unwrap();
    }

    pub(crate) fn row(&mut self, item: LocalItemId) -> Item {
        row(&mut self.store, item)
    }
}
