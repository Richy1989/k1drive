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
//! column, a renamed one or an index made from the rows is no reason for.
//! The cases, by what the file says of itself:
//!
//! - *this build's version*: used as it is.
//! - *no file, or a database with no table*: the schema is made.
//! - *a version before* (`MIGRATED_VERSIONS`): migrated in place, in one
//!   transaction with the new version's number; what it held is all there.
//! - *any other version* — an older one (a folder of a version that kept placeholders
//!   is refused before that, which is not this decision), a newer daemon's — *no
//!   version, not a database*: rebuilt. What a rebuild loses is counted before the file goes
//!   ([`RebuildLoss`]): the pins (kept in the store alone), the activity log, the
//!   conflicts on record, what was unsent and is not on disk, and the open upload
//!   sessions. What is on disk is found again by the check at start.
//!
//! The upload sessions the old tables hold are not this module's to cancel: the folder's
//! start cancels the ones it can read before the tables go
//! (`sync_tasks::start_order::cancel_upload_sessions_of_old_store`), so that their empty
//! files do not hold names in the cloud. Here they are only counted.
//!
//! **The migration steps**, in one transaction:
//!
//! - version 35 adds the columns [`COLUMNS_OF_35`] of `items` and `request_records`, for
//!   Google Drive: the duplicate number and the web link extension of a cloud name, and the
//!   id a new item was asked to be made with, to a store of version 31, 32, 33 or 34. A
//!   store before 35 is OneDrive's: none of its rows has either, and its folded names
//!   are folded by OneDrive's rule, which a store with no rule set has;
//! - version 34 renames what said OneDrive for the cloud's side: the columns
//!   ([`decide_column_name_of_34`](crate::schema::old_store::decide_column_name_of_34)),
//!   the indexes of `items` that named it (made anew under today's names) and the keys of
//!   `meta` of the change feed (`delta_link`, `listing_next_link`), in a store of version
//!   31, 32 or 33;
//! - version 33 adds the columns `files_below`, `online_only_below` and `unsent_below` of
//!   `items`, counted from the rows, and the triggers that keep them, to a store of version
//!   31. Version 32, of development builds only, had the last two and triggers that kept
//!   them: it gets the first. Every count is counted anew and the triggers are this
//!   version's, for a store of 33 too.
//!
//! A store of any older version is rebuilt.
//!
//! **Tested without the rest:**
// test: a_store_of_todays_version_is_used
// test: a_store_of_an_older_version_is_rebuilt_and_never_migrated
// test: a_store_of_a_version_before_is_migrated_in_place_and_keeps_what_it_held
// test: a_column_of_a_store_before_34_is_named_as_the_clouds_and_any_other_keeps_its_name
// test: a_store_of_an_unknown_version_is_rebuilt
// test: a_file_that_is_no_database_is_rebuilt
// test: a_store_that_cannot_be_read_for_another_reason_is_left_alone
// test: where_there_is_no_store_one_is_made
// test: a_rebuild_counts_what_it_loses_before_the_file_goes
// test: the_version_a_stores_file_says_is_read_without_changing_the_file
// test: a_stores_file_that_cannot_be_opened_is_an_error_and_no_version
// test: the_upload_sessions_of_a_store_of_an_older_version_are_listed_from_both_tables
// test: no_upload_session_is_listed_where_none_is_to_cancel

use std::path::Path;

use rusqlite::{Connection, OptionalExtension};

use super::{at_version, cloud_indexes, COLUMNS_OF_35, SCHEMA_VERSION};
use crate::item_store::{count_below_anew, counts_below_schema, COUNTS_BELOW_COLUMNS, COUNTS_BELOW_TRIGGERS};
use crate::{meta, TreeError};

/// The versions before this build's: those a store is brought from in place ([`migrate`]).
const MIGRATED_VERSIONS: [&str; 4] = ["31", "32", "33", "34"];

/// The indexes of `items` whose names said `onedrive` before version 34, dropped by
/// [`migrate`] and made anew under today's names (`schema::cloud_indexes`).
const INDEXES_BEFORE_34: [&str; 4] = ["items_onedrive_item", "items_onedrive_place", "items_onedrive_folded_place", "items_changed_in_onedrive"];

/// The keys of `meta` version 34 renamed: (before, from 34 on).
const META_KEYS_BEFORE_34: [(&str, &str); 2] = [("delta_link", meta::CHANGE_CURSOR), ("listing_next_link", meta::LISTING_NEXT_PAGE)];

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

/// What a rebuild loses, for the journal and for what the folder's start tells the user.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RebuildLoss {
    pub pins: u64,
    pub activity_events: u64,
    pub conflicts: u64,
    /// Unsent changes the check at start cannot find again: removals, and moves of files
    /// with nothing on disk. Counted in the table `outbox` of a store that has one, and in
    /// the rows of `items`.
    pub unsent_changes_not_on_disk: u64,
    /// The upload sessions that were opened and not ended, in the old tables and in what
    /// the steps remember.
    pub open_upload_sessions: u64,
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
    /// of a store that was lost (`docs/design/mount.md` §7.4). What that loses is [`RebuildLoss`], counted
    /// by `TreeStore::open_with_origin` before the file goes.
    Rebuild,
}

/// How the store the folder's start was given came to be: what the start does next depends
/// on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreOrigin {
    /// It was there, of this build's version.
    Kept,
    /// It was made empty: there was none (`loss` is `None`), or the one there was rebuilt,
    /// with what that lost — `None` too where nothing could be counted in it, as in a
    /// file that is no database. The check at start binds the marked entries, and the
    /// first listing is a full one.
    MadeEmpty { loss: Option<RebuildLoss> },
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
/// below each directory ([`count_below_for_33`]); then version 35's columns
/// ([`COLUMNS_OF_35`]). One transaction with the version's number: a crash or an error
/// leaves the store at the version it had.
fn migrate(conn: &Connection, stored: &StoredVersion) -> Result<(), TreeError> {
    let is_before_34 = !matches!(stored, StoredVersion::Version(version) if version == "34");
    at_version(conn, SCHEMA_VERSION, |tx| {
        if is_before_34 {
            rename_for_34(tx)?;
            count_below_for_33(tx)?;
        }
        let columns: String = COLUMNS_OF_35.iter().map(|(table, column)| format!("ALTER TABLE {table} ADD COLUMN {column};")).collect();
        Ok(tx.execute_batch(&columns)?)
    })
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

fn has_column(conn: &Connection, table: &str, column: &str) -> rusqlite::Result<bool> {
    conn.query_row("SELECT count(*) FROM pragma_table_info(?1) WHERE name = ?2", [table, column], |row| row.get::<_, i64>(0)).map(|count| count > 0)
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

/// What a rebuild of the store behind `conn` would lose, counted before the file goes.
/// Called by `TreeStore::open_with_origin` when the decision is `Rebuild`, for
/// [`StoreOrigin::MadeEmpty`]. A table the store does not have holds nothing; a store it
/// cannot count in — no database, or tables of another shape — answers nothing.
pub(super) fn count_rebuild_loss(conn: &Connection) -> Option<RebuildLoss> {
    let count = |table: &str, rows: &str| -> rusqlite::Result<u64> {
        if !has_table(conn, table)? {
            return Ok(0);
        }
        conn.query_row(&format!("SELECT count(*) FROM {table} {rows}"), [], |row| row.get::<_, i64>(0)).map(|count| count.max(0) as u64)
    };
    let count_all = || -> rusqlite::Result<RebuildLoss> {
        // A removal has nothing on disk; a move of what has no local object neither.
        let unsent_in_outbox = count("outbox", "WHERE kind = 'delete' OR (kind = 'move' AND handle IS NULL)")?;
        // The binding's column: `cloud_item_id` from version 34 on, `onedrive_item_id` before.
        let binding = if has_column(conn, "items", "cloud_item_id")? { "cloud_item_id" } else { "onedrive_item_id" };
        let unsent_in_items = count(
            "items",
            &format!(
                "WHERE unsent_since IS NOT NULL AND {binding} IS NOT NULL
                   AND (local_parent_id IS NULL
                        OR (kind = 'file' AND content_presence != 'on-disk' AND synced_parent_id IS NOT NULL
                            AND (local_parent_id IS NOT synced_parent_id OR local_name IS NOT synced_name)))"
            ),
        )?;
        Ok(RebuildLoss {
            pins: count("pins", "")?,
            activity_events: count("activity", "")?,
            conflicts: count("conflicts", "")?,
            unsent_changes_not_on_disk: unsent_in_outbox + unsent_in_items,
            open_upload_sessions: count("upload_sessions", "")? + count("step_memory", "WHERE session_address IS NOT NULL")?,
        })
    };
    count_all().ok()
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

/// The addresses of the upload sessions that the store at `path` holds, when it is a
/// store of another version than this build's: the `url` of each row of its `upload_sessions`
/// table and the `session_address` of each row of its `step_memory`, whichever of the
/// two tables it has. Read through a connection opened read-only for the question and
/// closed before the answer: the file is not changed, and no journal is left beside it.
/// Empty for no file, for a store of this build's version (its sessions are gone on with, not
/// cancelled), for a file that is no database and for tables of a shape that cannot be
/// read: what cannot be read cannot be cancelled, and expires in the cloud.
///
/// Blocking. Called by the folder's start
/// (`sync_tasks::start_order::cancel_upload_sessions_of_old_store`) BEFORE
/// [`TreeStore::open_with_origin`](crate::TreeStore::open_with_origin) removes such a
/// store, which only counts them (`docs/design/sync.md` §9.2, stage 0).
pub fn list_old_store_upload_sessions(path: &Path) -> Result<Vec<String>, TreeError> {
    use rusqlite::OpenFlags;
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    let conn = match Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX) {
        Ok(conn) => conn,
        Err(error) if is_no_database(&error) => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    if decide_old_store(&read_stored_version(&conn)?) != OldStoreDecision::Rebuild {
        return Ok(Vec::new());
    }
    let list = |table: &str, column: &str, rows: &str| -> rusqlite::Result<Vec<String>> {
        if !has_table(&conn, table)? {
            return Ok(Vec::new());
        }
        let mut statement = conn.prepare(&format!("SELECT {column} FROM {table} {rows}"))?;
        let addresses = statement.query_map([], |row| row.get::<_, String>(0))?.collect();
        addresses
    };
    let list_all = || -> rusqlite::Result<Vec<String>> {
        let mut addresses = list("upload_sessions", "url", "WHERE url IS NOT NULL")?;
        addresses.extend(list("step_memory", "session_address", "WHERE session_address IS NOT NULL")?);
        Ok(addresses)
    };
    // Tables of a shape that cannot be read hold nothing that can be cancelled.
    Ok(list_all().unwrap_or_default())
}

impl crate::TreeStore {
    /// Opens the store at `path` and says how it came to be: used as it is (also one of
    /// the version before, migrated in place first), made where there was none, or
    /// rebuilt empty where the one there cannot be used
    /// ([`decide_old_store`]), with what the rebuild lost counted before its file went.
    /// Every other error — permission denied, disk I/O, a lock that outlasts the busy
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
            return Ok((Self::open_file(path)?, StoreOrigin::MadeEmpty { loss: None }));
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
                Ok((Self::open_file(path)?, StoreOrigin::MadeEmpty { loss: None }))
            }
            OldStoreDecision::Migrate => {
                migrate(&conn, &stored)?;
                drop(conn);
                tracing::info!("{} was {stored:?} and is of version {SCHEMA_VERSION} now; what it held is kept", path.display());
                Ok((Self::open_file(path)?, StoreOrigin::Kept))
            }
            OldStoreDecision::Rebuild => {
                let loss = count_rebuild_loss(&conn);
                drop(conn);
                tracing::warn!("{} cannot be used ({stored:?}; this daemon knows version {SCHEMA_VERSION}); it is rebuilt from a full listing, and loses {loss:?}", path.display());
                for suffix in ["", "-wal", "-shm"] {
                    match std::fs::remove_file(format!("{}{suffix}", path.display())) {
                        Ok(()) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => return Err(error.into()),
                    }
                }
                Ok((Self::open_file(path)?, StoreOrigin::MadeEmpty { loss }))
            }
        }
    }
}

#[cfg(test)]
mod tests;
