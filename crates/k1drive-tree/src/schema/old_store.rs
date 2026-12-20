//! What becomes of a store that an older version of the daemon left: the one place where
//! it is decided.
//!
//! **State owned:** none. [`decide_old_store`] is a pure function of what the file says of
//! itself; [`TreeStore::open_with_origin`] performs its answer, and `TreeStore::open` is
//! that call with the origin left out.
//!
//! **Answers for:** a store of any other version than
//! this build's is rebuilt, as one that was lost is, but for the versions just before,
//! which are brought to this build's in place where the change between them adds, renames
//! or makes an index anew — a rebuild loses the pins and the activity log, which an added
//! column, a renamed one, an index made from the rows or a full listing asked for is no
//! reason for.
//! The cases, by what the file says of itself:
//!
//! - *this build's version*: used as it is.
//! - *no file, or a database with no table*: the schema is made.
//! - *a version before* (`MIGRATED_VERSIONS`): migrated in place, in one
//!   transaction with the new version's number; what it held is all there.
//! - *any other version* — an older one, a newer daemon's — *no version, not a database*:
//!   made anew, as a store that was lost is. What is on disk is found again by the check at
//!   start.
//!
//! **The migration steps**, in one transaction:
//!
//! - version 36.nextcloud.2, this fork's, is the released version 36 with the table `listed_folders`
//!   and its triggers, empty in a store that had none: every directory is to be listed, which is so
//!   of a store that was never told of one. The number 36 names two shapes, as does 36.nextcloud.1:
//!   builds from before the release of 0.5.0 wrote it without the shared folders. So what a store of
//!   either lacks is told by its tables (`bring_to_fork`), and not by the number;
//! - version 36, to a store of version 31, 33, 34 or 35. For the folders shared with the account
//!   (`docs/design/shared-folders.md` §3.3) it adds the columns [`COLUMNS_OF_36`] of `items` and
//!   `step_memory` and the index of a cloud file system's rows, the table `cloud_file_systems`, and
//!   the drive of every pin. Every row is of the account's own file system, whose row in the table
//!   takes what `meta` kept of it: the drive, the change cursor, the listing under way and the full
//!   listing asked for; its root is the one row 1 is bound to.
//!   `pins` is made anew, each pin with the drive of its binding's row, as a store before 36 has
//!   one drive; a pin of no row was of nothing and goes. A personal drive's id of 15 digits, which
//!   Graph gave without its leading zero, is given it in every column that names a drive and in
//!   `meta`, as `DriveId` spells it from 36 on. For the OneNote notebooks, which are files from
//!   then on (`docs/design/cloud-services.md` §6.4), it makes the index of web links and the
//!   triggers of a row's parents anew: the cloud may have items below a file; and a notebook the
//!   store holds as a directory (a row placed `skipped:onenote`) is one of a kind the folder
//!   cannot show. And a OneDrive store asks for one full listing
//!   ([`FullListingCause::MissingCloudFacts`](crate::FullListingCause::MissingCloudFacts)), which writes
//!   the two kinds of rows an older build wrote otherwise, as a listing of changes names neither
//!   while it does not change: a shortcut, a file skipped as shared there, is a directory with
//!   its target, and a notebook a file;
//! - version 35 adds the columns [`COLUMNS_OF_35`] of `items` and `request_records`, for
//!   Google Drive: the duplicate number and the web link extension of a cloud name, and the
//!   id a new item was asked to be made with, to a store of version 31, 33 or 34. A
//!   store before 35 is OneDrive's: none of its rows has either, and its folded names
//!   are folded by OneDrive's rule, which a store with no rule set has;
//! - version 34 renames what said OneDrive for the cloud's side: the columns
//!   ([`decide_column_name_of_34`](crate::schema::old_store::decide_column_name_of_34)),
//!   the indexes of `items` that named it (made anew under today's names) and the keys of
//!   `meta` of the change feed (`delta_link`, `listing_next_link`), in a store of version
//!   31 or 33;
//! - version 33 adds the columns `files_below`, `online_only_below` and `unsent_below` of
//!   `items`, counted from the rows, and the triggers that keep them, to a store of version
//!   31. Every count is counted anew and the triggers are this version's, for a store of 33
//!   too.
//!
//! A store of any older version is rebuilt.
//!
//! **Tested without the rest:**
// test: a_store_of_todays_version_is_used
// test: a_store_of_an_older_version_is_rebuilt_and_never_migrated
// test: a_store_of_a_version_before_is_migrated_in_place_and_keeps_what_it_held
// test: a_store_being_migrated_when_the_daemon_dies_is_as_it_was
// test: a_store_before_36_that_holds_a_notebook_as_a_directory_has_it_as_a_file_after_one_full_listing
// test: a_column_of_a_store_before_34_is_named_as_the_clouds_and_any_other_keeps_its_name
// test: a_shortcut_an_older_build_skipped_as_shared_is_written_with_its_target_after_the_step_to_36
// test: a_personal_drive_id_stored_without_its_leading_zero_is_given_it_by_the_step_to_36
// test: the_cursor_and_the_listing_under_way_meta_kept_are_the_own_file_systems_after_the_step_to_36
// test: a_store_of_an_unknown_version_is_rebuilt
// test: a_file_that_is_no_database_is_rebuilt
// test: a_store_that_cannot_be_read_for_another_reason_is_left_alone
// test: where_there_is_no_store_one_is_made
// test: the_version_a_stores_file_says_is_read_without_changing_the_file
// test: a_stores_file_that_cannot_be_opened_is_an_error_and_no_version

use std::path::Path;

use rusqlite::{Connection, OptionalExtension};

use k1drive_cloud::NameRule;

use super::{at_version, cloud_indexes, parent_kept_trigger, parent_triggers, web_links_index, CLOUD_FILE_SYSTEM_INDEX, COLUMNS_OF_35, COLUMNS_OF_36, PARENT_TRIGGERS, PINS_TABLE, SCHEMA_VERSION};
use crate::item_store::{ask_full_listing, cloud_file_systems_schema, count_below_anew, counts_below_schema, listed_folders_schema, FullListingCause, COUNTS_BELOW_COLUMNS, COUNTS_BELOW_TRIGGERS, NOT_PLACED};
use crate::model::{encode_placement, LocalItemId, Placement, SkipReason};
use crate::{meta, TreeError};

/// The versions before this build's: those a store is brought from in place ([`migrate`]).
const MIGRATED_VERSIONS: [&str; 6] = ["31", "33", "34", "35", "36", "36.nextcloud.1"];

/// The indexes of `items` whose names said `onedrive` before version 34, dropped by
/// [`migrate`] and made anew under today's names (`schema::cloud_indexes`).
const INDEXES_BEFORE_34: [&str; 4] = ["items_onedrive_item", "items_onedrive_place", "items_onedrive_folded_place", "items_changed_in_onedrive"];

/// The keys of `meta` version 34 renamed: (before, from 34 on).
const META_KEYS_BEFORE_34: [(&str, &str); 2] = [("delta_link", "change_cursor"), ("listing_next_link", "listing_next_page")];

/// The keys of `meta` before version 36 that say of the account's drive what its own row of
/// `cloud_file_systems` says from then on.
const META_KEYS_BEFORE_36: [&str; 8] = ["drive_id", "root_item_id", "change_cursor", "listing_under_way", "full_listing_under_way", "listing_began_at_count", "listing_next_page", "full_listing_requested"];

/// What a column of a store before version 34 is named from 34 on, or `None` where its name
/// stays: OneDrive's words for the cloud's side become the cloud's — `onedrive_*` is
/// `cloud_*`, a content's cTag (`ctag`, `*_ctag`) its content tag, an eTag (`etag`,
/// `onedrive_etag`, `mismatched_etag`) the item's tag. Pure.
pub(super) fn decide_column_name_of_34(column: &str) -> Option<String> {
    let renamed = match column {
        "onedrive_etag" => "cloud_item_tag".to_owned(),
        "mismatched_etag" => "mismatched_item_tag".to_owned(),
        "etag" => "item_tag".to_owned(),
        "ctag" => "content_tag".to_owned(),
        _ => {
            let renamed = column.replace("onedrive_", "cloud_");
            match renamed.strip_suffix("_ctag") {
                Some(of) => format!("{of}_content_tag"),
                None => renamed,
            }
        }
    };
    (renamed != column).then_some(renamed)
}

/// What the file at the store's path says of itself, before anything is changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredVersion {
    /// No file, or a database with no table: a store is made.
    NoStore,
    /// A store that says its version.
    Version(String),
    /// Tables and no version: a build that died while it made them.
    NoVersion,
    /// SQLite says the file is no database, or is corrupt.
    NotADatabase,
}

/// What `TreeStore::open` does with the store it found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OldStoreDecision {
    /// This build's version: nothing to do.
    Use,
    /// No store: the schema is made.
    Make,
    /// A version before this build's, which this build's differs from only by what it
    /// adds and by an index made anew: the store is brought to this build's in place
    /// ([`migrate`]) and then used, with everything it held.
    Migrate,
    /// The file is removed and the store made empty; the folder's start then goes the way
    /// of a store that was lost (`docs/design/mount.md` §7.4).
    Rebuild,
}

/// How the store the folder's start was given came to be: what the start does next depends
/// on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreOrigin {
    /// It was there, of this build's version.
    Kept,
    /// It was made empty: there was none, or the one there could not be used. The check at
    /// start binds the marked entries, and the first listing is a full one.
    MadeEmpty,
}

/// What to do with a store that says `stored` of itself. Pure: the cases are in the
/// module's doc. Called by `TreeStore::open_with_origin` before anything is written.
pub fn decide_old_store(stored: &StoredVersion) -> OldStoreDecision {
    match stored {
        StoredVersion::NoStore => OldStoreDecision::Make,
        StoredVersion::Version(version) if version == SCHEMA_VERSION => OldStoreDecision::Use,
        StoredVersion::Version(version) if MIGRATED_VERSIONS.contains(&version.as_str()) => OldStoreDecision::Migrate,
        StoredVersion::Version(_) | StoredVersion::NoVersion | StoredVersion::NotADatabase => OldStoreDecision::Rebuild,
    }
}

/// Brings the store behind `conn`, which is of `stored`, one of [`MIGRATED_VERSIONS`], to
/// this build's version: before 34, version 34's renames ([`rename_for_34`]) and the counts
/// below each directory ([`count_below_for_33`]); before 35, version 35's columns
/// ([`COLUMNS_OF_35`]); then what the store lacks of version 36 and of this fork
/// (`bring_to_fork`). One transaction with the version's number: a crash or an error leaves the
/// store at the version it had.
fn migrate(conn: &Connection, stored: &StoredVersion) -> Result<(), TreeError> {
    let version = match stored {
        StoredVersion::Version(version) => version.as_str(),
        StoredVersion::NoStore | StoredVersion::NoVersion | StoredVersion::NotADatabase => "",
    };
    let is_before_35 = !matches!(version, "35" | "36" | "36.nextcloud.1");
    let is_before_34 = is_before_35 && version != "34";
    at_version(conn, SCHEMA_VERSION, |tx| {
        if is_before_34 {
            rename_for_34(tx)?;
            count_below_for_33(tx)?;
        }
        if is_before_35 {
            add_columns(tx, &COLUMNS_OF_35)?;
        }
        bring_to_fork(tx)
    })
}

/// Adds the columns `columns`, each to its table.
fn add_columns(tx: &Connection, columns: &[(&str, &str)]) -> Result<(), TreeError> {
    let batch: String = columns.iter().map(|(table, column)| format!("ALTER TABLE {table} ADD COLUMN {column};")).collect();
    Ok(tx.execute_batch(&batch)?)
}

/// What the store behind `tx` lacks of version 36 ([`bring_to_36`]), and the table `listed_folders`:
/// each told by whether its table is there.
fn bring_to_fork(tx: &Connection) -> Result<(), TreeError> {
    if !has_table(tx, "cloud_file_systems")? {
        bring_to_36(tx)?;
    }
    if !has_table(tx, "listed_folders")? {
        tx.execute_batch(&listed_folders_schema())?;
    }
    Ok(())
}

/// Version 36's step in the store behind `tx`: what the shared folders ([`add_cloud_file_systems_for_36`])
/// and the OneNote notebooks ([`let_files_hold_items_for_36`]) need, and in a OneDrive store,
/// which alone has either, the drive ids as they are spelled now and the full listing that names
/// every shortcut with its target and every notebook as a file.
fn bring_to_36(tx: &Connection) -> Result<(), TreeError> {
    let is_onedrive = meta::name_rule(tx)? != NameRule::NotUnique;
    if is_onedrive {
        give_drive_ids_their_zero_for_36(tx)?;
    }
    add_cloud_file_systems_for_36(tx)?;
    let_files_hold_items_for_36(tx)?;
    if is_onedrive {
        ask_full_listing(tx, FullListingCause::MissingCloudFacts)?;
    }
    Ok(())
}

/// The cloud file system of every row and its index, the table of the file systems with what
/// `meta` kept of the account's own, the trigger that keeps the row one is shown at, the column of
/// a confirmed removal, and the pins by the drive of their binding's row: part of version 36's
/// step.
fn add_cloud_file_systems_for_36(tx: &Connection) -> Result<(), TreeError> {
    add_columns(tx, &COLUMNS_OF_36)?;
    let kept = |key: &str| format!("(SELECT value FROM meta WHERE key = '{key}')");
    let is_under_way = format!("{} IS NOT NULL", kept("listing_under_way"));
    Ok(tx.execute_batch(&format!(
        "DROP INDEX items_seen_in_full_listing;
         {CLOUD_FILE_SYSTEM_INDEX}
         {cloud_file_systems}
         DROP TRIGGER items_parent_kept;
         {parent_kept}
         UPDATE cloud_file_systems SET
             drive_id = COALESCE((SELECT cloud_drive_id FROM items WHERE local_item_id = {root}), {drive}),
             folder_id = (SELECT cloud_item_id FROM items WHERE local_item_id = {root}),
             change_cursor = {change_cursor},
             listing_id = CAST({listing} AS INTEGER),
             is_listing_full = CASE WHEN {is_under_way} THEN {full_listing} IS NOT NULL END,
             listing_began_at_count = CASE WHEN {is_under_way} THEN COALESCE(CAST({began_at_count} AS INTEGER), 0) END,
             listing_next_page = CASE WHEN {is_under_way} THEN {next_page} END,
             full_listing_requested = {requested};
         DELETE FROM meta WHERE key IN ({moved_keys});
         ALTER TABLE pins RENAME TO pins_of_35;
         {PINS_TABLE}
         INSERT INTO pins (drive_id, id, is_kept) SELECT items.cloud_drive_id, pins_of_35.id, pins_of_35.is_kept FROM pins_of_35 JOIN items ON items.cloud_item_id = pins_of_35.id;
         DROP TABLE pins_of_35;",
        cloud_file_systems = cloud_file_systems_schema(),
        parent_kept = parent_kept_trigger(),
        root = LocalItemId::ROOT,
        drive = kept("drive_id"),
        change_cursor = kept("change_cursor"),
        listing = kept("listing_under_way"),
        full_listing = kept("full_listing_under_way"),
        began_at_count = kept("listing_began_at_count"),
        next_page = kept("listing_next_page"),
        requested = kept("full_listing_requested"),
        moved_keys = META_KEYS_BEFORE_36.map(|key| format!("'{key}'")).join(", "),
    ))?)
}

/// The index of web links, and the triggers of a row's parents, which let the cloud have items
/// below a file: part of version 36's step. A OneNote notebook's directory keeps its version in
/// the cloud and is one the folder cannot show (`skipped:unsupported`) until the full listing
/// says it is a file; so the removal of a directory that holds it is sent no sooner than the
/// folder showed it.
fn let_files_hold_items_for_36(tx: &Connection) -> Result<(), TreeError> {
    let drops: String = PARENT_TRIGGERS.iter().map(|trigger| format!("DROP TRIGGER {trigger};")).collect();
    tx.execute_batch(&format!("{drops} DROP INDEX IF EXISTS items_web_links; {} {}", parent_triggers(), web_links_index()))?;
    let unsupported = encode_placement(Placement::Skipped(SkipReason::Unsupported));
    tx.execute(&format!("UPDATE items INDEXED BY items_not_placed SET placement = ?1 WHERE {NOT_PLACED} AND placement = 'skipped:onenote'"), [unsupported])?;
    Ok(())
}

/// The columns a store before 36 names a drive in, each by its table.
const DRIVE_COLUMNS_BEFORE_36: [(&str, &str); 5] = [
    ("items", "cloud_drive_id"),
    ("request_records", "cloud_drive_id"),
    ("request_records", "parent_drive_id"),
    ("step_memory", "mismatched_drive_id"),
    ("mismatched_item_removals", "cloud_drive_id"),
];

/// Gives a personal drive's id of 15 hexadecimal digits, as Graph gave it with its leading zero
/// dropped, that zero, in each of [`DRIVE_COLUMNS_BEFORE_36`] the OneDrive store behind `tx` has
/// and in `meta`: `DriveId::new` spells it so from 36 on. Part of version 36's step, before its
/// tables take an id from there.
fn give_drive_ids_their_zero_for_36(tx: &Connection) -> Result<(), TreeError> {
    const DROPPED_ZERO: &str = "length({c}) = 15 AND {c} NOT GLOB '*[^0-9a-fA-F]*'";
    for (table, column) in DRIVE_COLUMNS_BEFORE_36 {
        let has: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)", [table, column], |row| row.get(0))?;
        if has {
            tx.execute(&format!("UPDATE {table} SET {column} = '0' || lower({column}) WHERE {}", DROPPED_ZERO.replace("{c}", column)), [])?;
        }
    }
    tx.execute(&format!("UPDATE meta SET value = '0' || lower(value) WHERE key = 'drive_id' AND {}", DROPPED_ZERO.replace("{c}", "value")), [])?;
    Ok(())
}

/// The columns of what each directory counts below it that the store behind `tx` lacks,
/// every count counted from the rows, and the triggers that keep them, made anew: version
/// 33's step.
fn count_below_for_33(tx: &Connection) -> Result<(), TreeError> {
    {
        let has: Vec<String> = tx.prepare("SELECT name FROM pragma_table_info('items')")?.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
        let columns: String = COUNTS_BELOW_COLUMNS
            .iter()
            .filter(|(name, _)| !has.iter().any(|has| has == name))
            .map(|(_, column)| format!("ALTER TABLE items ADD COLUMN {column};"))
            .collect();
        let triggers: String = COUNTS_BELOW_TRIGGERS.iter().map(|trigger| format!("DROP TRIGGER IF EXISTS {trigger};")).collect();
        Ok(tx.execute_batch(&format!("{triggers} {columns} {}; {}", count_below_anew(), counts_below_schema()))?)
    }
}

/// Version 34's renames in the store behind `tx`: every column of every table that
/// [`decide_column_name_of_34`] names anew, the indexes [`INDEXES_BEFORE_34`] made anew
/// under today's names, and the keys [`META_KEYS_BEFORE_34`]. SQLite rewrites the indexes,
/// triggers and checks that name a renamed column.
fn rename_for_34(tx: &Connection) -> Result<(), TreeError> {
    let tables: Vec<String> = tx.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")?.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
    let mut batch: String = INDEXES_BEFORE_34.iter().map(|index| format!("DROP INDEX IF EXISTS {index};")).collect();
    for table in &tables {
        let columns: Vec<String> = tx.prepare("SELECT name FROM pragma_table_info(?1)")?.query_map([table], |row| row.get(0))?.collect::<Result<_, _>>()?;
        for column in &columns {
            if let Some(renamed) = decide_column_name_of_34(column) {
                batch.push_str(&format!("ALTER TABLE {table} RENAME COLUMN {column} TO {renamed};"));
            }
        }
    }
    batch.push_str(&cloud_indexes());
    for (before, now) in META_KEYS_BEFORE_34 {
        batch.push_str(&format!("UPDATE meta SET key = '{now}' WHERE key = '{before}';"));
    }
    Ok(tx.execute_batch(&batch)?)
}

/// Whether SQLite says of the file that it is no database, or is corrupt.
fn is_no_database(error: &rusqlite::Error) -> bool {
    matches!(error, rusqlite::Error::SqliteFailure(failure, _) if matches!(failure.code, rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt))
}

fn has_table(conn: &Connection, table: &str) -> rusqlite::Result<bool> {
    conn.query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1", [table], |row| row.get::<_, i64>(0)).map(|count| count > 0)
}

/// What the file at the store's path says of itself. Reads `sqlite_master` and `meta`;
/// changes nothing. An error is one that is no finding: permission denied, the disk — the
/// store is then left alone.
pub(super) fn read_stored_version(conn: &Connection) -> Result<StoredVersion, TreeError> {
    let read = || -> rusqlite::Result<StoredVersion> {
        let tables: i64 = conn.query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table'", [], |row| row.get(0))?;
        if tables == 0 {
            return Ok(StoredVersion::NoStore);
        }
        if !has_table(conn, "meta")? {
            return Ok(StoredVersion::NoVersion);
        }
        let version: Option<Option<String>> = conn.query_row("SELECT value FROM meta WHERE key = ?1", [meta::SCHEMA_VERSION], |row| row.get(0)).optional()?;
        Ok(version.flatten().map_or(StoredVersion::NoVersion, StoredVersion::Version))
    };
    match read() {
        Ok(stored) => Ok(stored),
        Err(error) if is_no_database(&error) => Ok(StoredVersion::NotADatabase),
        Err(error) => Err(error.into()),
    }
}

/// What the file at `path` says of itself, read through a connection opened read-only for
/// the question and closed before the answer: the file is not changed. `NoStore` where
/// there is no file. An error is one that is no finding — permission denied, the disk —
/// as [`read_stored_version`] answers it. Blocking.
///
/// For whoever must tell a store of this build's version from one a start would make or
/// rebuild ([`decide_old_store`] of the answer) without opening it as a store: the count
/// of what is unsent in a folder that keeps no open store
/// (`sync_tasks::stop_order::count_unsent_of_closed_store`).
pub fn find_stored_version(path: &Path) -> Result<StoredVersion, TreeError> {
    use rusqlite::OpenFlags;
    if !path.try_exists()? {
        return Ok(StoredVersion::NoStore);
    }
    match Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX) {
        Ok(conn) => {
            conn.busy_timeout(std::time::Duration::from_secs(5))?;
            read_stored_version(&conn)
        }
        Err(error) if is_no_database(&error) => Ok(StoredVersion::NotADatabase),
        Err(error) => Err(error.into()),
    }
}

impl crate::TreeStore {
    /// Opens the store at `path` and says how it came to be: used as it is (also one of
    /// the version before, migrated in place first), made where there was none, or
    /// made anew where the one there cannot be used ([`decide_old_store`]). Every other
    /// error — permission denied, disk I/O, a lock that outlasts the busy
    /// timeout — is returned unchanged and nothing on disk is touched: a failure that
    /// passes is not corruption, and must never cost the user their store.
    ///
    /// Called by the folder's start (`sync_tasks::start_order`), which runs the check
    /// at start and asks for a full listing by the answer; and by `TreeStore::open`.
    pub fn open_with_origin(path: &Path) -> Result<(Self, StoreOrigin), TreeError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        if !path.try_exists()? {
            return Ok((Self::open_file(path)?, StoreOrigin::MadeEmpty));
        }
        // The file is there, so opening it makes none; nothing is written through this
        // connection, which is closed before the store is opened or its file removed.
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let stored = read_stored_version(&conn)?;
        match decide_old_store(&stored) {
            OldStoreDecision::Use => {
                drop(conn);
                Ok((Self::open_file(path)?, StoreOrigin::Kept))
            }
            OldStoreDecision::Make => {
                drop(conn);
                Ok((Self::open_file(path)?, StoreOrigin::MadeEmpty))
            }
            OldStoreDecision::Migrate => {
                migrate(&conn, &stored)?;
                drop(conn);
                tracing::info!("{} was {stored:?} and is of version {SCHEMA_VERSION} now; what it held is kept", path.display());
                Ok((Self::open_file(path)?, StoreOrigin::Kept))
            }
            OldStoreDecision::Rebuild => {
                drop(conn);
                let why = match &stored {
                    StoredVersion::Version(version) => format!("it is of version {version}, and this build reads {SCHEMA_VERSION}"),
                    StoredVersion::NoVersion => "it says no version".to_owned(),
                    StoredVersion::NotADatabase | StoredVersion::NoStore => "it is not a database, or is damaged".to_owned(),
                };
                tracing::warn!("{} cannot be used: {why}; it is made anew, and the folder is listed in full", path.display());
                for suffix in ["", "-wal", "-shm"] {
                    match std::fs::remove_file(format!("{}{suffix}", path.display())) {
                        Ok(()) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => return Err(error.into()),
                    }
                }
                Ok((Self::open_file(path)?, StoreOrigin::MadeEmpty))
            }
        }
    }
}

#[cfg(test)]
mod tests;
