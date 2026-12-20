//! What the store keeps one of: the `meta` table, a key and a text each.
//! Every key is named here, and each has its own typed accessors on
//! [`TreeStore`]; nothing outside the crate reads or writes a key by name.

use k1drive_cloud::{NameFold, NameRule};
use rusqlite::{params, Connection, OptionalExtension};

use crate::{TreeError, TreeStore};

/// The schema's version ([`crate::schema`]).
pub(crate) const SCHEMA_VERSION: &str = "schema_version";
/// Where the change feed is read from next: the service's own token (`ChangeCursor`).
pub(crate) const CHANGE_CURSOR: &str = "change_cursor";
/// The item id of the drive's root.
pub(crate) const ROOT_ITEM_ID: &str = "root_item_id";
/// The drive the tree is a listing of.
pub(crate) const DRIVE_ID: &str = "drive_id";
/// When a cycle last ended, unix seconds.
const LAST_CHECKED: &str = "last_checked";
/// The count of confirmations: how many times the cloud confirmed something to a step of
/// the client, which the row it confirmed is stamped with (`items.confirmed_at_count`). The
/// guard against an outdated listing compares the two.
pub(crate) const CONFIRMATION_COUNT: &str = "confirmation_count";
/// The count of listings begun, into `items`: the id of the last one. A full listing marks
/// the rows it sees with its id (`items.seen_in_full_listing`). Read and written, as the
/// four keys after it, by the owner of the listing under way alone
/// (`item_store::cloud_versions::listing_under_way`).
pub(crate) const LISTING_COUNT: &str = "listing_count";
/// The id of the listing under way; set from the beginning of a listing written into
/// `items` to its end, and so what says one is under way.
pub(crate) const LISTING_UNDER_WAY: &str = "listing_under_way";
/// The count of confirmations at which the listing under way began.
pub(crate) const LISTING_BEGAN_AT_COUNT: &str = "listing_began_at_count";
/// Set while the listing under way is a full one.
pub(crate) const FULL_LISTING_UNDER_WAY: &str = "full_listing_under_way";
/// Where the next page of the listing under way is read from.
pub(crate) const LISTING_NEXT_PAGE: &str = "listing_next_page";
/// The last stamp given to an item that came to be unsent (`items.unsent_since`): one
/// counter of the store, raised by the schema's triggers and never lowered. Its row is made
/// with the schema.
pub(crate) const LAST_UNSENT_SINCE: &str = "last_unsent_since";
/// Set while a full listing was asked for and has not begun, to the words of who asked
/// (`item_store::full_listing_request`, which alone reads and writes it).
pub(crate) const FULL_LISTING_REQUESTED: &str = "full_listing_requested";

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

    /// Where the next listing of changes is read from; `None` before the first full listing
    /// ended, and while one is under way.
    pub fn change_cursor(&self) -> Result<Option<k1drive_cloud::ChangeCursor>, TreeError> {
        Ok(self.meta(CHANGE_CURSOR)?.map(k1drive_cloud::ChangeCursor::new))
    }

    /// The drive the tree is a listing of, once recorded.
    pub fn drive_id(&self) -> Result<Option<String>, TreeError> {
        self.meta(DRIVE_ID)
    }

    /// The tree is a listing of `drive` from now on; with the drive known, the root of the
    /// folder is bound to the drive's root as soon as that is known too, in one transaction
    /// that it begins: it is never called with a transaction open, and an error leaves the
    /// store as it was.
    pub fn set_drive_id(&self, drive: &str) -> Result<(), TreeError> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate)?;
        set(&tx, DRIVE_ID, Some(drive))?;
        crate::item_store::bind_root_once_known(&tx)?;
        tx.commit()?;
        Ok(())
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
