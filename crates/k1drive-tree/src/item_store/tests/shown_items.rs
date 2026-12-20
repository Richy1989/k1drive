//! A store with items of the cloud that the folder shows, built as the daemon builds one: a
//! listing names the item, the step that shows it commits. What the tests of the readers
//! and of the mount's own writers start from.

use std::path::Path;

use super::listed_drive::{listed_directory, listed_file, listed_root, reference, write_listing_of_changes};
use super::row_rules::find_broken_rule;
use crate::item_store::cloud_file_systems::row_rules::find_row_of_another_file_system;
use crate::item_store::counts_below::counted_anew;
use crate::model::{ContentVersion, Item, LocalItemId};
use crate::sync_plan::ItemVersions;
use crate::{ChangePageEnd, CloudFileSystemId, StepCommitOutcome, TreeStore};

/// `store` knows its drive, `d1`, and a full listing told of the drive's root, `R`, and
/// ended.
pub(crate) fn write_listed_root(store: &mut TreeStore) {
    store.set_drive_id("d1").unwrap();
    let listing = store.item_store().begin_full_listing(CloudFileSystemId::OWN).unwrap();
    let outcome = store.item_store().write_listed_changes(listing.id, &[listed_root()], listing.began_at_count, &ChangePageEnd::UpToDate("link-0".into())).unwrap();
    assert!(outcome.is_cursor_written());
}

/// A store in a file at `path`, whose root a full listing told of: one a second connection
/// can read.
pub(crate) fn store_in_file_with_listed_root(path: &Path) -> TreeStore {
    let mut store = TreeStore::open(path).unwrap();
    write_listed_root(&mut store);
    store
}

/// The row of the item of the cloud `item_id`.
pub(crate) fn bound(store: &mut TreeStore, item_id: &str) -> Item {
    store.item_store().find_bound_item(&reference(item_id)).unwrap().unwrap_or_else(|| panic!("the item of OneDrive {item_id} has no row"))
}

pub(crate) fn row(store: &mut TreeStore, id: LocalItemId) -> Item {
    store.item_store().find_item(id).unwrap().unwrap_or_else(|| panic!("item {id} has no row"))
}

/// The folder shows the item of the cloud `item_id`, which a listing named: the commit of
/// the step that shows it.
pub(crate) fn show(store: &mut TreeStore, item_id: &str) -> LocalItemId {
    let listed = bound(store, item_id);
    assert_eq!(store.item_store().commit_show_item(&ItemVersions::of(&listed), false).unwrap(), StepCommitOutcome::Written);
    listed.local_item_id
}

/// A listing names the directory `item_id` in `parent` under `name`, and the folder shows it.
pub(crate) fn show_listed_directory(store: &mut TreeStore, item_id: &str, parent: &str, name: &str) -> LocalItemId {
    write_listing_of_changes(store, &[listed_directory(item_id, parent, name, &format!("e-{item_id}"))]);
    show(store, item_id)
}

/// A listing names the file `item_id` in `parent` under `name`, with the content
/// [`listed_content`] of `hash`, and the folder shows it: synced, its content not on disk.
pub(crate) fn show_listed_file(store: &mut TreeStore, item_id: &str, parent: &str, name: &str, hash: &str) -> LocalItemId {
    write_listing_of_changes(store, &[listed_file(item_id, parent, name, (3, hash), &format!("e-{item_id}"))]);
    show(store, item_id)
}

/// The content [`show_listed_file`] gives a file of `hash`.
pub(crate) fn listed_content(hash: &str) -> ContentVersion {
    ContentVersion::Hashed { size: 3, mtime: 1000, mtime_nsec: 0, hash: Some(hash.into()), content_tag: Some(format!("c-{hash}").into()) }
}

/// The rows keep their rules, with no listing under way, each is of the cloud file system inside
/// its directory, and each directory counts what is below it as the rows say it.
pub(crate) fn assert_rules_hold(store: &mut TreeStore) {
    let (rows, file_systems) = (store.item_store().list_items().unwrap(), store.item_store().reader().read_cloud_file_systems().unwrap());
    assert_eq!(find_broken_rule(&rows, false), None);
    assert_eq!(find_row_of_another_file_system(&rows, &file_systems), None);
    assert_counts_below_hold(store);
}

/// What each row counts below it is what the rows below it count for, counted anew
/// (`counts_below::counted_anew`).
pub(crate) fn assert_counts_below_hold(store: &mut TreeStore) {
    assert_eq!(find_counts_below_not_kept(store), None);
}

/// The rows whose counts below are not what the rows below them count for, counted anew;
/// `None` when every row's are.
pub(crate) fn find_counts_below_not_kept(store: &mut TreeStore) -> Option<String> {
    let sql = format!(
        "SELECT counted.id, items.files_below, items.online_only_below, items.unsent_below, counted.files, counted.online_only, counted.unsent
         FROM ({}) AS counted JOIN items ON items.local_item_id = counted.id
         WHERE items.files_below != counted.files OR items.online_only_below != counted.online_only OR items.unsent_below != counted.unsent",
        counted_anew()
    );
    let mut statement = store.conn.prepare(&sql).unwrap();
    let wrong: Vec<(i64, [i64; 3], [i64; 3])> = statement
        .query_map([], |row| Ok((row.get(0)?, [row.get(1)?, row.get(2)?, row.get(3)?], [row.get(4)?, row.get(5)?, row.get(6)?])))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    (!wrong.is_empty()).then(|| format!("the counts below are not kept (item, files, online-only and unsent kept, the same counted anew): {wrong:?}"))
}
