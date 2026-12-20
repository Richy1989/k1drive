//! The cloud file systems of the account ([`CloudFileSystem`](crate::CloudFileSystem)): which there
//! are, the directory each is shown at, and what becomes of the rows when one comes or goes
//! (`docs/design/shared-folders.md` §3.3).
//!
//! **State owned:** the table `cloud_file_systems`, a row per file system: its key (the drive and
//! the folder), where it is shown, and its cursor. The cursor's columns are written by
//! `cloud_versions::listing_under_way` and `full_listing_request`, the others here: by a page of
//! the account's listing ([`show_shortcut`](crate::item_store::cloud_file_systems::show_shortcut)),
//! by the end of that listing
//! ([`remove_without_shortcut`](crate::item_store::cloud_file_systems::remove_without_shortcut)),
//! by the commit of a removal
//! ([`remove_shown_at`](crate::item_store::cloud_file_systems::remove_shown_at)),
//! and by the check at start of a store that was lost
//! ([`ItemStore::show_shared_folder_by_mark`]). The account's own is made with the schema, and
//! gets its drive and root as they are learnt.
//!
//! **The file system of a row** is `items.cloud_file_system_id`, and follows one rule
//! (`crate::cloud_file_system`): that inside the row's directory, which is the cloud's where the
//! cloud has the item, and the folder's where it does not. Whoever writes the place writes it;
//! what is below a directory that comes into another file system follows in one statement
//! ([`take_below`](crate::item_store::cloud_file_systems::take_below)).
//!
//! **The directory here stays one row.** The kernel's directory, its downloads and what was made
//! in it belong to the row that shows it; only what the cloud calls that directory changes when a
//! shortcut is replaced by another to the same folder, when the shortcut of a folder inside a
//! shared one goes, and when one comes to a folder the outer one shows. So the row takes another
//! binding (`bindings::exchange_binding`), and the plan sees one directory the cloud moved.
//!
//! **Tested without the rest**, against a store in memory:
// test: the_accounts_own_file_system_is_there_from_the_stores_making
// test: a_file_system_goes_with_its_shortcut_and_its_rows_are_the_accounts_own
// test: a_file_system_stays_while_its_shortcut_is_replaced_within_one_listing
// test: a_commit_of_a_removal_takes_the_file_systems_it_removed_and_no_other
// test: what_is_in_a_folder_inside_another_is_the_outer_ones_once_its_shortcut_is_gone
// test: a_shortcut_to_a_folder_the_outer_one_shows_takes_its_directory
// test: a_directory_takes_what_is_below_it_into_another_file_system
// test: a_row_a_file_system_is_shown_at_is_not_deleted
// test: a_pin_stays_with_the_directory_a_shared_folder_is_shown_at
// test: a_shortcut_that_shows_a_folder_is_left_whatever_its_target_is_said_to_be
// test: a_folder_shown_by_a_mark_is_the_one_the_listing_finds
// test: a_folder_shown_by_a_mark_stays_while_its_shortcut_is_not_listed_yet
use rusqlite::{params, Connection, OptionalExtension, Transaction};

use super::bindings::{exchange_binding, make_cloud_item};
use super::item_pins::forget_pin_of_binding;
use super::full_listing_request::{ask_full_listing, FullListingCause};
use super::item_row::{clear_cloud_versions_of, find_bound_item, find_item, find_seen_in_full_listing, forget_synced_of_items_not_shown, set_placement, set_seen_in_full_listing, write_item};
use super::{refuse, ItemReader, ItemStore};
use crate::cloud_file_system::{CloudFileSystem, CloudFileSystemId, CloudFileSystems};
use crate::model::{CloudItemId, CloudItemReference, DriveId, ItemKind, LocalItemId, Placement, SkipReason};
use crate::TreeError;

/// The table with the account's own file system in it, and the trigger that keeps a file system
/// while a row is of it.
pub(crate) fn schema() -> String {
    format!(
        "CREATE TABLE cloud_file_systems (
             cloud_file_system_id INTEGER PRIMARY KEY AUTOINCREMENT,
             drive_id TEXT, folder_id TEXT,
             shown_at_id INTEGER NOT NULL UNIQUE,
             change_cursor TEXT,
             listing_id INTEGER UNIQUE, is_listing_full INTEGER, listing_began_at_count INTEGER, listing_next_page TEXT,
             full_listing_requested TEXT,
             UNIQUE (drive_id, folder_id),
             CHECK (cloud_file_system_id = {own} OR (drive_id IS NOT NULL AND folder_id IS NOT NULL)),
             CHECK ((cloud_file_system_id = {own}) = (shown_at_id = {root})),
             CHECK (drive_id != '' AND folder_id != ''),
             CHECK (is_listing_full IN (0, 1)),
             CHECK ((listing_id IS NULL) = (is_listing_full IS NULL) AND (listing_id IS NULL) = (listing_began_at_count IS NULL)),
             CHECK (listing_id IS NOT NULL OR listing_next_page IS NULL));
         INSERT INTO cloud_file_systems (cloud_file_system_id, shown_at_id) VALUES ({own}, {root});
         CREATE TRIGGER cloud_file_systems_kept BEFORE DELETE ON cloud_file_systems
             WHEN OLD.cloud_file_system_id = {own} OR EXISTS (SELECT 1 FROM items WHERE cloud_file_system_id = OLD.cloud_file_system_id)
             BEGIN SELECT RAISE(ABORT, 'cloud_file_systems: the account''s own and one a row is of are not deleted'); END;",
        own = CloudFileSystemId::OWN,
        root = LocalItemId::ROOT,
    )
}

impl ItemReader<'_> {
    /// Every file system of the account whose folder is known: the mount, the plan and the
    /// listings ask of it whose a directory's contents are, and where they are sent.
    pub fn read_cloud_file_systems(&self) -> Result<CloudFileSystems, TreeError> {
        read_cloud_file_systems(self.conn())
    }

    /// The file system inside the directory `directory` ([`CloudFileSystems::find_inside`]), by its
    /// two rows; `None` for an id with no row.
    pub fn find_file_system_inside(&self, directory: LocalItemId) -> Result<Option<CloudFileSystemId>, TreeError> {
        find_inside_if_any(self.conn(), directory)
    }

    /// The account's own drive, once the store knows it.
    pub fn find_own_drive(&self) -> Result<Option<DriveId>, TreeError> {
        find_own_drive(self.conn())
    }

    /// The directory that is `folder` in the cloud: the one a file system is shown at whose
    /// folder it is, else the one bound to it; also when the rows say the cloud has it no more.
    pub fn find_directory_of(&self, folder: &CloudItemReference) -> Result<Option<LocalItemId>, TreeError> {
        find_directory_of(self.conn(), folder)
    }

    /// Whether the folder shows a shortcut below `directory`, at any depth. The mount's, for a
    /// directory renamed into a shared folder. Up from the shortcuts shown, which are few.
    pub fn is_shortcut_shown_below(&self, directory: LocalItemId) -> Result<bool, TreeError> {
        let sql = "WITH RECURSIVE above(id) AS (
                SELECT items.local_parent_id FROM cloud_file_systems JOIN items ON items.local_item_id = cloud_file_systems.shown_at_id WHERE items.local_parent_id IS NOT NULL
                UNION SELECT items.local_parent_id FROM above JOIN items ON items.local_item_id = above.id WHERE items.local_parent_id IS NOT NULL
            ) SELECT EXISTS (SELECT 1 FROM above WHERE id = ?1)";
        Ok(self.conn().prepare_cached(sql)?.query_row([directory.as_i64()], |row| row.get(0))?)
    }
}

impl ItemStore<'_> {
    /// The shared folder `folder` is shown at `directory`, as the mark on the directory says: for
    /// the check at start, in a store that was lost, before it binds what is in the directory.
    /// The account's first listing names the shortcut, and finds both. Nothing is written for a
    /// folder that is shown already.
    pub fn show_shared_folder_by_mark(&mut self, directory: LocalItemId, folder: &CloudItemReference) -> Result<(), TreeError> {
        self.write(|tx| {
            let file_systems = read_cloud_file_systems(tx)?;
            if file_systems.find_shown_at(directory).is_some() || file_systems.find_of_folder(folder).is_some() {
                return Ok(());
            }
            let made = insert(tx, folder, directory)?;
            take_below(tx, directory, made, Seen::AsItWas)?;
            Ok(())
        })
    }
}

/// [`ItemReader::read_cloud_file_systems`].
pub(super) fn read_cloud_file_systems(conn: &Connection) -> Result<CloudFileSystems, TreeError> {
    let mut statement = conn.prepare_cached(
        "SELECT cloud_file_system_id, drive_id, folder_id, shown_at_id,
                (SELECT items.cloud_file_system_id FROM items WHERE items.cloud_drive_id = drive_id AND items.cloud_item_id = folder_id AND items.cloud_parent_id IS NOT NULL)
         FROM cloud_file_systems WHERE drive_id IS NOT NULL AND folder_id IS NOT NULL ORDER BY cloud_file_system_id",
    )?;
    let rows = statement.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, i64>(3)?, row.get::<_, Option<i64>>(4)?)))?.collect::<Result<Vec<_>, _>>()?;
    let file_system = |(id, drive, folder, shown_at, inside): (i64, String, String, i64, Option<i64>)| {
        Some(CloudFileSystem {
            id: CloudFileSystemId::new(id),
            folder: CloudItemReference { drive_id: DriveId::new(drive)?, item_id: CloudItemId::new(folder) },
            shown_at: LocalItemId::new(shown_at),
            inside: inside.map(CloudFileSystemId::new),
        })
    };
    Ok(CloudFileSystems::new(rows.into_iter().filter_map(file_system).collect()))
}

/// [`ItemReader::find_own_drive`].
pub(crate) fn find_own_drive(conn: &Connection) -> Result<Option<DriveId>, TreeError> {
    let drive: Option<Option<String>> = conn.prepare_cached("SELECT drive_id FROM cloud_file_systems WHERE cloud_file_system_id = ?1")?.query_row([CloudFileSystemId::OWN.as_i64()], |row| row.get(0)).optional()?;
    Ok(drive.flatten().and_then(DriveId::new))
}

/// The account's own file system is in `drive` from now on.
pub(crate) fn set_own_drive(conn: &Connection, drive: &DriveId) -> Result<(), TreeError> {
    conn.prepare_cached("UPDATE cloud_file_systems SET drive_id = ?2 WHERE cloud_file_system_id = ?1")?.execute(params![CloudFileSystemId::OWN.as_i64(), drive.as_str()])?;
    Ok(())
}

/// The account's own file system is `root` from now on, the root of its drive.
pub(super) fn set_own_root(conn: &Connection, root: &CloudItemReference) -> Result<(), TreeError> {
    conn.prepare_cached("UPDATE cloud_file_systems SET drive_id = ?2, folder_id = ?3 WHERE cloud_file_system_id = ?1")?.execute(params![CloudFileSystemId::OWN.as_i64(), root.drive_id.as_str(), root.item_id.as_str()])?;
    Ok(())
}

/// [`ItemReader::find_file_system_inside`], refused for an id with no row.
pub(crate) fn find_inside(conn: &Connection, directory: LocalItemId) -> Result<CloudFileSystemId, TreeError> {
    find_inside_if_any(conn, directory)?.ok_or_else(|| refuse(format!("item {directory} has no row: nothing is in it")))
}

/// [`ItemReader::find_file_system_inside`].
fn find_inside_if_any(conn: &Connection, directory: LocalItemId) -> Result<Option<CloudFileSystemId>, TreeError> {
    let sql = "SELECT COALESCE((SELECT cloud_file_system_id FROM cloud_file_systems WHERE shown_at_id = ?1), cloud_file_system_id) FROM items WHERE local_item_id = ?1";
    let found: Option<i64> = conn.prepare_cached(sql)?.query_row([directory.as_i64()], |row| row.get(0)).optional()?;
    Ok(found.map(CloudFileSystemId::new))
}

/// [`ItemReader::find_directory_of`].
pub(super) fn find_directory_of(conn: &Connection, folder: &CloudItemReference) -> Result<Option<LocalItemId>, TreeError> {
    let sql = "SELECT shown_at_id FROM cloud_file_systems WHERE drive_id = ?1 AND folder_id = ?2";
    let shown_at: Option<i64> = conn.prepare_cached(sql)?.query_row([folder.drive_id.as_str(), folder.item_id.as_str()], |row| row.get(0)).optional()?;
    match shown_at {
        Some(shown_at) => Ok(Some(LocalItemId::new(shown_at))),
        None => Ok(find_bound_item(conn, folder)?.map(|row| row.local_item_id)),
    }
}

/// The file system shown at the directory `from` is shown at `to` from now on: the binding of the
/// one is the other's.
pub(super) fn move_shown_at(conn: &Connection, from: LocalItemId, to: LocalItemId) -> Result<(), TreeError> {
    conn.prepare_cached("UPDATE cloud_file_systems SET shown_at_id = ?2 WHERE shown_at_id = ?1")?.execute([from.as_i64(), to.as_i64()])?;
    Ok(())
}

/// A file system of the folder `folder`, shown at `directory`, which no listing has read yet.
fn insert(conn: &Connection, folder: &CloudItemReference, directory: LocalItemId) -> Result<CloudFileSystemId, TreeError> {
    conn.prepare_cached("INSERT INTO cloud_file_systems (drive_id, folder_id, shown_at_id) VALUES (?1, ?2, ?3)")?.execute(params![folder.drive_id.as_str(), folder.item_id.as_str(), directory.as_i64()])?;
    Ok(CloudFileSystemId::new(conn.last_insert_rowid()))
}

/// What becomes of the mark of the full listing that saw a row (`items.seen_in_full_listing`) as
/// the row comes into another file system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Seen {
    /// It stays: the listing under way names the row itself, or it is gone.
    AsItWas,
    /// It is that of the full listing under way of the file system the row comes into: what that
    /// listing left to the other one before, it is not to take for gone. The next full listing is
    /// asked for with it.
    ByListingUnderWay,
}

impl Seen {
    /// SQL for the mark of a row that comes into the file system `?{file_system}`.
    fn sql(self, file_system: usize) -> String {
        match self {
            Self::AsItWas => "seen_in_full_listing".to_owned(),
            Self::ByListingUnderWay => format!("COALESCE((SELECT listing_id FROM cloud_file_systems WHERE cloud_file_system_id = ?{file_system} AND is_listing_full = 1), seen_in_full_listing)"),
        }
    }
}

/// What is below `directory` is of `file_system` from now on, and how many rows that are: down
/// by the cloud's places, and by the folder's for what the cloud does not have. One statement; a
/// row that is of it already is gone on from by nothing, as what is below it is too.
pub(super) fn take_below(conn: &Connection, directory: LocalItemId, file_system: CloudFileSystemId, seen: Seen) -> Result<usize, TreeError> {
    let sql = format!(
        "WITH RECURSIVE below(id) AS (
             SELECT local_item_id FROM items INDEXED BY items_cloud_place WHERE cloud_parent_id = ?1 AND cloud_file_system_id != ?2
             UNION SELECT local_item_id FROM items INDEXED BY items_local_place WHERE local_parent_id = ?1 AND cloud_parent_id IS NULL AND cloud_file_system_id != ?2
             UNION SELECT child.local_item_id FROM below JOIN items child INDEXED BY items_cloud_place ON child.cloud_parent_id = below.id WHERE child.cloud_file_system_id != ?2
             UNION SELECT child.local_item_id FROM below JOIN items child INDEXED BY items_local_place ON child.local_parent_id = below.id WHERE child.cloud_parent_id IS NULL AND child.cloud_file_system_id != ?2)
         UPDATE items SET cloud_file_system_id = ?2, seen_in_full_listing = {} WHERE local_item_id IN (SELECT id FROM below)",
        seen.sql(2)
    );
    Ok(conn.prepare_cached(&sql)?.execute([directory.as_i64(), file_system.as_i64()])?)
}

/// The account's listing says `shortcut` points to `folder`, its row being written: the folder is
/// shown at it. A shortcut's folder never changes, so one that shows a folder already is left as it
/// is, whatever the page says of its target.
///
/// - *The folder is shown at another shortcut*, which this one takes the place of: the directory
///   shows the folder still, and takes this one's binding and place.
/// - *The folder is inside another shared folder, which shows it*: the same; a new row keeps the
///   folder's own binding and the place its owner gave it, and says that it is shown at a shortcut.
///   A row made when the folder was named as a parent alone has no such place, and none is kept.
/// - Otherwise it is shown at the shortcut's own row.
///
/// What is in the directory is of the new file system. Where the directory was removed here,
/// nothing of it is on disk: what was agreed on in it is forgotten, and the folder comes as new.
pub(super) fn show_shortcut(tx: &Transaction<'_>, shortcut: LocalItemId, folder: &CloudItemReference) -> Result<(), TreeError> {
    let file_systems = read_cloud_file_systems(tx)?;
    if file_systems.find_shown_at(shortcut).is_some() {
        return Ok(());
    }
    let (file_system, directory) = match file_systems.find_of_folder(folder) {
        Some(shown) => {
            exchange_binding(tx, shown.shown_at, shortcut)?;
            (shown.id, shown.shown_at)
        }
        None => {
            let directory = match find_bound_item(tx, folder)? {
                Some(row) => {
                    let seen_in_full_listing = find_seen_in_full_listing(tx, row.local_item_id)?;
                    exchange_binding(tx, row.local_item_id, shortcut)?;
                    if row.cloud.is_some() {
                        let kept = make_cloud_item(tx, folder, ItemKind::Directory, row.cloud_file_system)?;
                        let mut kept_row = find_item(tx, kept)?.ok_or_else(|| refuse(format!("item {kept} has no row")))?;
                        kept_row.cloud = row.cloud;
                        kept_row.cloud_item_tag = row.cloud_item_tag;
                        kept_row.confirmed_at_count = row.confirmed_at_count;
                        kept_row.placement = Placement::Skipped(SkipReason::ShownAtShortcut);
                        write_item(tx, &kept_row)?;
                        set_seen_in_full_listing(tx, kept, seen_in_full_listing)?;
                    }
                    row.local_item_id
                }
                None => shortcut,
            };
            let file_system = insert(tx, folder, directory)?;
            take_below(tx, directory, file_system, Seen::AsItWas)?;
            (file_system, directory)
        }
    };
    if find_item(tx, directory)?.is_none_or(|row| row.local.is_none()) {
        forget_synced_of_items_not_shown(tx, file_system)?;
    }
    Ok(())
}

/// The shared folders whose shortcut the cloud does not have any more go, each with [`remove`]: at
/// the end of the account's listing and nowhere else, so that a shortcut removed and added again
/// within it costs nothing. Until then one may have no place in the cloud: an earlier page named it
/// gone, or the folder is shown by a mark and no page named its shortcut yet.
pub(super) fn remove_without_shortcut(tx: &Transaction<'_>) -> Result<(), TreeError> {
    let sql = "SELECT gone.cloud_file_system_id FROM cloud_file_systems gone JOIN items shortcut ON shortcut.local_item_id = gone.shown_at_id WHERE gone.cloud_file_system_id != ?1 AND shortcut.cloud_parent_id IS NULL ORDER BY 1 LIMIT 1";
    // One at a time: what becomes of one is asked of the others as they are then.
    loop {
        let gone: Option<i64> = tx.prepare_cached(sql)?.query_row([CloudFileSystemId::OWN.as_i64()], |row| row.get(0)).optional()?;
        let Some(gone) = gone.map(CloudFileSystemId::new) else { return Ok(()) };
        let file_systems = read_cloud_file_systems(tx)?;
        let Some(file_system) = file_systems.find(gone) else { return Err(refuse(format!("the cloud file system {gone} has no folder"))) };
        remove(tx, file_system)?;
    }
}

/// The shared folders shown at `directories` go, each with [`remove`]: in the commit of a removal
/// sent of a shortcut, or of a directory above some, whose rows these are. No other goes with them:
/// what becomes of one whose shortcut has no place in the cloud for another cause, the end of the
/// account's listing says ([`remove_without_shortcut`]).
pub(super) fn remove_shown_at(tx: &Transaction<'_>, directories: &[LocalItemId]) -> Result<(), TreeError> {
    let removed: Vec<_> = read_cloud_file_systems(tx)?.list_shared_folders().filter(|shared| directories.contains(&shared.shown_at)).map(|shared| shared.id).collect();
    for id in removed {
        // Read again for each: what becomes of one is asked of the others as they are then.
        if let Some(file_system) = read_cloud_file_systems(tx)?.find(id) {
            remove(tx, file_system)?;
        }
    }
    Ok(())
}

/// `file_system`, whose shortcut is gone, goes with its cursor.
///
/// - *Its folder is inside another shared folder*, whose listing names it: its rows are the outer
///   one's from now on, what is unsent among them, and its directory takes the binding and the
///   place of the outer one's row of it. The outer one took no removal by id of them and left them
///   as they were, so a full listing of it is asked for.
/// - Otherwise no row of it has a cloud version from now on, and each is of the account's own file
///   system: what is unsent in it goes into the account's own files. The pin of its directory goes.
fn remove(tx: &Transaction<'_>, file_system: &CloudFileSystem) -> Result<(), TreeError> {
    let id = file_system.id;
    let outer = match file_system.inside {
        Some(outer) => find_bound_item(tx, &file_system.folder)?.map(|row| (outer, row.local_item_id)),
        None => None,
    };
    match outer {
        Some((outer, folder_row)) => {
            exchange_binding(tx, file_system.shown_at, folder_row)?;
            set_placement(tx, file_system.shown_at, Placement::Placed)?;
            if find_item(tx, file_system.shown_at)?.is_none_or(|row| row.local.is_none()) {
                forget_synced_of_items_not_shown(tx, id)?;
            }
            let sql = format!("UPDATE items SET cloud_file_system_id = ?2, seen_in_full_listing = {} WHERE cloud_file_system_id = ?1", Seen::ByListingUnderWay.sql(2));
            tx.prepare_cached(&sql)?.execute([id.as_i64(), outer.as_i64()])?;
            ask_full_listing(tx, FullListingCause::RowsOfInnerFolder(outer))?;
        }
        None => {
            if let Some(shortcut) = find_item(tx, file_system.shown_at)?.and_then(|row| row.cloud_item) {
                forget_pin_of_binding(tx, &shortcut)?;
            }
            clear_cloud_versions_of(tx, id)?;
            forget_synced_of_items_not_shown(tx, id)?;
            tx.prepare_cached("UPDATE items SET cloud_file_system_id = ?2 WHERE cloud_file_system_id = ?1")?.execute([id.as_i64(), CloudFileSystemId::OWN.as_i64()])?;
        }
    }
    tx.prepare_cached("DELETE FROM cloud_file_systems WHERE cloud_file_system_id = ?1")?.execute([id.as_i64()])?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod row_rules;
#[cfg(test)]
mod tests;
