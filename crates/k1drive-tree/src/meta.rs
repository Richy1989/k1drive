//! What the store keeps one of: the `meta` table, a key and a text each.
//! Every key is named here, and each has its own typed accessors on
//! [`TreeStore`]; nothing outside the crate reads or writes a key by name.

use k1drive_cloud::{NameFold, NameRule};
use rusqlite::{params, Connection, OptionalExtension};

use crate::{TreeError, TreeStore};

/// The schema's version ([`crate::schema`]).
pub(crate) const SCHEMA_VERSION: &str = "schema_version";
/// When a cycle last ended, unix seconds.
const LAST_CHECKED: &str = "last_checked";
/// The count of confirmations: how many times the cloud confirmed something to a step of
/// the client, which the row it confirmed is stamped with (`items.confirmed_at_count`). The
/// guard against an outdated listing compares the two.
pub(crate) const CONFIRMATION_COUNT: &str = "confirmation_count";
/// The count of listings begun, into `items`, of every cloud file system: the id of the last
/// one. A full listing marks the rows it sees with its id (`items.seen_in_full_listing`). Read
/// and written by the owner of the listings under way alone
/// (`item_store::cloud_versions::listing_under_way`).
pub(crate) const LISTING_COUNT: &str = "listing_count";
/// The last stamp given to an item that came to be unsent (`items.unsent_since`): one
/// counter of the store, raised by the schema's triggers and never lowered. Its row is made
/// with the schema.
pub(crate) const LAST_UNSENT_SINCE: &str = "last_unsent_since";

/// The mark of the state of the server the rows are of; may be empty. Read and written, as the key
/// after it, by `item_store::server_state` alone.
pub(crate) const SERVER_MARK: &str = "server_mark";
/// Set while the server says another mark.
pub(crate) const SERVER_RESTORED: &str = "server_restored";

/// How the cloud of the tree tells names of one directory apart: what every name the store
/// folds is folded by ([`crate::FoldedName`]). Written by the daemon from its service at
/// every start of the folder's sync, before the mount writes a row; the same each time, a
/// service's rule being its own. A store with no value is OneDrive's, as every store before
/// version 35 is.
const NAME_RULE: &str = "name_rule";

/// The value of [`NAME_RULE`] for each rule.
fn encode_name_rule(rule: NameRule) -> &'static str {
    match rule {
        NameRule::Unique(NameFold::LowerCaseComposed) => "unique-lower-case-composed",
        NameRule::NotUnique => "not-unique",
    }
}

/// The rule the store behind `conn` folds names by; OneDrive's where none was set, and for a
/// value this version does not know.
pub(crate) fn name_rule(conn: &Connection) -> Result<NameRule, TreeError> {
    let not_unique = encode_name_rule(NameRule::NotUnique);
    Ok(match get(conn, NAME_RULE)?.as_deref() {
        Some(value) if value == not_unique => NameRule::NotUnique,
        _ => NameRule::Unique(NameFold::LowerCaseComposed),
    })
}

/// The value of `key`, read on `conn`: a transaction's too.
pub(crate) fn get(conn: &Connection, key: &str) -> Result<Option<String>, TreeError> {
    let value: Option<Option<String>> = conn.prepare_cached("SELECT value FROM meta WHERE key = ?1")?.query_row([key], |row| row.get(0)).optional()?;
    Ok(value.flatten())
}

/// `key` is `value` from now on; `None` takes the key away.
pub(crate) fn set(conn: &Connection, key: &str, value: Option<&str>) -> Result<(), TreeError> {
    match value {
        Some(value) => conn
            .prepare_cached("INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value")?
            .execute(params![key, value])?,
        None => conn.prepare_cached("DELETE FROM meta WHERE key = ?1")?.execute([key])?,
    };
    Ok(())
}

impl TreeStore {
    pub(crate) fn meta(&self, key: &str) -> Result<Option<String>, TreeError> {
        get(&self.conn, key)
    }

    pub(crate) fn set_meta(&self, key: &str, value: Option<&str>) -> Result<(), TreeError> {
        set(&self.conn, key, value)
    }

    /// Where the next listing of changes of `file_system` is read from; `None` before its first
    /// full listing ended, and while one is under way.
    pub fn change_cursor(&self, file_system: crate::CloudFileSystemId) -> Result<Option<k1drive_cloud::ChangeCursor>, TreeError> {
        crate::item_store::find_change_cursor(&self.conn, file_system)
    }

    /// The account's own drive, once recorded.
    pub fn drive_id(&self) -> Result<Option<String>, TreeError> {
        Ok(crate::item_store::find_own_drive(&self.conn)?.map(|drive| drive.as_str().to_owned()))
    }

    /// The account's own drive is `drive` from now on; a text that is no drive's id is refused.
    pub fn set_drive_id(&self, drive: &str) -> Result<(), TreeError> {
        let drive = k1drive_cloud::DriveId::new(drive).ok_or_else(|| crate::item_store::refuse("the empty text is no id of a drive".to_owned()))?;
        crate::item_store::set_own_drive(&self.conn, &drive)
    }

    /// When a cycle last ended, unix seconds; `None` before the first, and
    /// for a value that is no number.
    pub fn last_checked(&self) -> Result<Option<i64>, TreeError> {
        Ok(self.meta(LAST_CHECKED)?.and_then(|v| v.parse().ok()))
    }

    pub fn set_last_checked(&self, at: i64) -> Result<(), TreeError> {
        self.set_meta(LAST_CHECKED, Some(&at.to_string()))
    }

    /// The rule the store folds names by ([`NAME_RULE`]).
    pub fn name_rule(&self) -> Result<NameRule, TreeError> {
        name_rule(&self.conn)
    }

    /// The store folds names by `rule` from now on ([`NAME_RULE`]): its service's, written
    /// before any row is.
    pub fn set_name_rule(&self, rule: NameRule) -> Result<(), TreeError> {
        self.set_meta(NAME_RULE, Some(encode_name_rule(rule)))
    }
}
