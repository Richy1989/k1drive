//! What the store keeps of each shortcut's listing, as `meta` keeps it of the drive's: a key
//! and a text per shortcut row (`docs/design/shared-folders.md` §3.3). The keys are `meta`'s
//! own names of a listing: the listing under way, its kind, the count it began at, its next
//! page's cursor, the change cursor, and a full listing asked for.
//!
//! **State owned:** the table `shortcut_listings`. Written by the owner of each key, as in
//! `meta`: the listing under way and the change cursor by `cloud_versions::listing_under_way`,
//! a full listing asked for by `full_listing_request`, each through [`get`](crate::item_store::shortcut_listings::get) and [`set`](crate::item_store::shortcut_listings::set), which
//! read and write `meta` for the drive's listing and this table for a shortcut's.
//! Taken whole with a shortcut's target: the triggers `shortcut_listings_target_changed` and
//! `shortcut_listings_item_gone` delete a shortcut's keys when its row's target changes or goes,
//! and when its row goes, so that a listing of another folder is never gone on from, and no
//! key outlives its shortcut.
//!
//! **Tested without the rest:**
// test: a_shortcuts_listing_keys_go_with_its_target
use rusqlite::{params, Connection, OptionalExtension};

use crate::listing_root::ListingRoot;
use crate::model::LocalItemId;
use crate::{meta, TreeError};

/// The table, and the triggers that take a shortcut's keys with its target.
pub(crate) fn schema() -> String {
    "CREATE TABLE shortcut_listings (shortcut_id INTEGER NOT NULL, key TEXT NOT NULL, value TEXT NOT NULL, PRIMARY KEY (shortcut_id, key));
     CREATE TRIGGER shortcut_listings_target_changed AFTER UPDATE OF target_drive_id, target_item_id ON items
         WHEN OLD.target_item_id IS NOT NULL AND (NEW.target_item_id IS NOT OLD.target_item_id OR NEW.target_drive_id IS NOT OLD.target_drive_id)
         BEGIN DELETE FROM shortcut_listings WHERE shortcut_id = OLD.local_item_id; END;
     CREATE TRIGGER shortcut_listings_item_gone AFTER DELETE ON items
         WHEN OLD.target_item_id IS NOT NULL
         BEGIN DELETE FROM shortcut_listings WHERE shortcut_id = OLD.local_item_id; END;"
        .to_owned()
}

/// The text the listing of `root` keeps under `key`.
pub(super) fn get(conn: &Connection, root: ListingRoot, key: &str) -> Result<Option<String>, TreeError> {
    match root {
        ListingRoot::Drive => meta::get(conn, key),
        ListingRoot::Shortcut(shortcut) => Ok(conn.prepare_cached("SELECT value FROM shortcut_listings WHERE shortcut_id = ?1 AND key = ?2")?.query_row(params![shortcut.as_i64(), key], |row| row.get(0)).optional()?),
    }
}

/// The listing of `root` keeps `value` under `key` from now on; `None` takes the key away.
pub(super) fn set(conn: &Connection, root: ListingRoot, key: &str, value: Option<&str>) -> Result<(), TreeError> {
    let shortcut = match root {
        ListingRoot::Drive => return meta::set(conn, key, value),
        ListingRoot::Shortcut(shortcut) => shortcut.as_i64(),
    };
    match value {
        Some(value) => conn.prepare_cached("INSERT OR REPLACE INTO shortcut_listings (shortcut_id, key, value) VALUES (?1, ?2, ?3)")?.execute(params![shortcut, key, value])?,
        None => conn.prepare_cached("DELETE FROM shortcut_listings WHERE shortcut_id = ?1 AND key = ?2")?.execute(params![shortcut, key])?,
    };
    Ok(())
}

/// The shortcut that keeps `value` under `key`, the first by its row when several do.
pub(super) fn find_with(conn: &Connection, key: &str, value: &str) -> Result<Option<LocalItemId>, TreeError> {
    let found: Option<i64> = conn.prepare_cached("SELECT shortcut_id FROM shortcut_listings WHERE key = ?1 AND value = ?2 ORDER BY shortcut_id LIMIT 1")?.query_row(params![key, value], |row| row.get(0)).optional()?;
    Ok(found.map(LocalItemId::new))
}

/// The texts every shortcut keeps under `key`, by shortcut.
pub(super) fn list_of_key(conn: &Connection, key: &str) -> Result<Vec<(LocalItemId, String)>, TreeError> {
    let mut statement = conn.prepare_cached("SELECT shortcut_id, value FROM shortcut_listings WHERE key = ?1 ORDER BY shortcut_id")?;
    let rows = statement.query_map([key], |row| Ok((LocalItemId::new(row.get(0)?), row.get(1)?)))?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

#[cfg(test)]
mod tests;
