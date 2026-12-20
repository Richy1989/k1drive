//! A row of `step_memory` in the database: its columns, the one place it is read from SQLite
//! and written to it, and the table as the schema has it ([`schema`], `item_gone_statements`).
//! What is here writes a row as it is told and asks no rule.

use crate::model::{ContentHash, ContentTag, ItemTag};
use std::ffi::{OsStr, OsString};
use std::path::Path;

use k1drive_cloud::NameRule;
use k1drive_reason::Reason;
use rusqlite::types::{FromSql, Value};
use rusqlite::{Connection, OptionalExtension};

use super::item_memory::{FailedTries, ItemMemory, MismatchedItem, Refusal, RefusedVersion, SpaceRefusal, TakenName, TemporaryName, UploadSessionRecord, UploadSessionAddress, UploadTag};
use crate::model::{ContentVersion, DriveId, ItemPlace, ItemVersion, LocalItemId, CloudItemId, CloudItemReference};
use crate::path_column::{path_from, path_value};
use crate::schema::{added_columns, COLUMNS_OF_36};
use crate::{FoldedName, TreeError};

/// The columns of a content, after the word that says whose it is, as `items` has them.
const CONTENT_COLUMNS: [&str; 6] = ["size", "mtime", "mtime_nsec", "hash", "content_tag", "change_count"];

/// The columns of `step_memory` after its key, in the order [`memory_from`] reads them and
/// [`values_of`] gives them, each with its type in the schema.
fn columns() -> Vec<(String, &'static str)> {
    fn named(names: &[&str], kind: &'static str) -> Vec<(String, &'static str)> {
        names.iter().map(|name| ((*name).to_owned(), kind)).collect()
    }
    fn content(of: &str) -> Vec<(String, &'static str)> {
        CONTENT_COLUMNS.iter().map(|column| (format!("{of}_{column}"), if matches!(*column, "hash" | "content_tag") { "TEXT" } else { "INTEGER" })).collect()
    }
    [
        named(&["unsent_since"], "INTEGER"),
        named(&["session_address"], "TEXT"),
        named(&["session_expires_at", "session_next_offset"], "INTEGER"),
        content("session"),
        named(&["session_empty_file_parent_id"], "INTEGER"),
        named(&["session_empty_file_name", "session_empty_file_folded_name"], ""),
        named(&["mismatched_drive_id", "mismatched_item_id", "mismatched_content_tag", "mismatched_item_tag"], "TEXT"),
        named(&["temporary_name"], ""),
        named(&["temporary_toward_parent_id"], "INTEGER"),
        named(&["temporary_toward_name"], ""),
        named(&["tries_count", "next_try_at"], "INTEGER"),
        named(&["last_failure"], "TEXT"),
        content("space_refusal"),
        named(&["space_refusal_free_space"], "INTEGER"),
        named(&["refusal_reason"], "TEXT"),
        named(&["refused_parent_id"], "INTEGER"),
        named(&["refused_name"], ""),
        content("refused"),
        named(&["taken_parent_id"], "INTEGER"),
        named(&["taken_name", "taken_holder_name", "taken_holder_folded_name"], ""),
    ]
    .concat()
}

/// The column of a confirmed removal, 1 or null, after [`columns`]: of the columns version 36
/// added ([`COLUMNS_OF_36`]), whose definition stands there.
const REMOVAL_CONFIRMED: &str = "is_removal_confirmed";

/// The table `step_memory`: one row per item by its local item id, every fact in columns of
/// its own and null while it is not remembered. `unsent_since` is the stamp the facts of an
/// unsent change were learnt under, and none of them is kept without it. A refusal with a
/// place is of the version shown there, and one without is of a removal. The item an
/// upload left is kept with its drive. Each reader that is not by the item has an index:
/// the items that wait until a time, those the cloud refused for good and those it refused
/// for lack of space, and by directory the names that are
/// taken in it (with the holder's name folded as the cloud compares names, which is what a
/// row that leaves or takes that name is matched by), the versions that were refused in it and the empty files of upload
/// sessions in it; a session is found by its address, and the item an upload left by its
/// id.
pub(super) fn schema() -> String {
    let columns = columns().iter().map(|(name, kind)| format!("{name} {kind}").trim_end().to_owned()).collect::<Vec<_>>().join(", ");
    let columns = format!("{columns}{}", added_columns(&COLUMNS_OF_36, "step_memory"));
    format!(
        "CREATE TABLE step_memory (
             local_item_id INTEGER PRIMARY KEY,
             {columns},
             CHECK (unsent_since IS NOT NULL OR (session_address IS NULL AND tries_count IS NULL AND space_refusal_size IS NULL
                AND refusal_reason IS NULL AND taken_parent_id IS NULL)),
             CHECK ((session_address IS NULL) = (session_next_offset IS NULL) AND (session_address IS NULL) = (session_size IS NULL)),
             CHECK (session_address IS NOT NULL OR (session_expires_at IS NULL AND session_empty_file_parent_id IS NULL)),
             CHECK ((session_empty_file_parent_id IS NULL) = (session_empty_file_name IS NULL)
                AND (session_empty_file_parent_id IS NULL) = (session_empty_file_folded_name IS NULL)),
             CHECK ((mismatched_item_id IS NULL) = (mismatched_drive_id IS NULL)),
             CHECK (mismatched_item_id IS NOT NULL OR (mismatched_content_tag IS NULL AND mismatched_item_tag IS NULL)),
             CHECK ((temporary_name IS NULL) = (temporary_toward_parent_id IS NULL) AND (temporary_name IS NULL) = (temporary_toward_name IS NULL)),
             CHECK ((tries_count IS NULL) = (last_failure IS NULL) AND (next_try_at IS NULL OR tries_count IS NOT NULL)),
             CHECK ((space_refusal_size IS NULL) = (space_refusal_free_space IS NULL)),
             CHECK ((refused_parent_id IS NULL) = (refused_name IS NULL)),
             CHECK (refusal_reason IS NOT NULL OR (refused_parent_id IS NULL AND refused_size IS NULL)),
             CHECK ((taken_parent_id IS NULL) = (taken_name IS NULL) AND (taken_parent_id IS NULL) = (taken_holder_name IS NULL)
                AND (taken_parent_id IS NULL) = (taken_holder_folded_name IS NULL)));
         CREATE INDEX step_memory_next_try ON step_memory(next_try_at, local_item_id) WHERE next_try_at IS NOT NULL;
         CREATE INDEX step_memory_refusal ON step_memory(local_item_id) WHERE refusal_reason IS NOT NULL;
         CREATE INDEX step_memory_space_refusal ON step_memory(local_item_id) WHERE space_refusal_size IS NOT NULL;
         CREATE INDEX step_memory_taken_name ON step_memory(taken_parent_id, taken_holder_folded_name) WHERE taken_parent_id IS NOT NULL;
         CREATE INDEX step_memory_refused_place ON step_memory(refused_parent_id) WHERE refused_parent_id IS NOT NULL;
         CREATE INDEX step_memory_session_empty_file ON step_memory(session_empty_file_parent_id, session_empty_file_folded_name)
             WHERE session_empty_file_parent_id IS NOT NULL;
         CREATE INDEX step_memory_session_address ON step_memory(session_address) WHERE session_address IS NOT NULL;
         CREATE INDEX step_memory_mismatched_item ON step_memory(mismatched_item_id) WHERE mismatched_item_id IS NOT NULL;
         CREATE INDEX step_memory_temporary_name ON step_memory(local_item_id) WHERE temporary_name IS NOT NULL;"
    )
}

/// What the trigger `step_memory_item_gone` does to this table when the row `OLD` of `items`
/// goes, after the other tables took what they keep past it: the row of what was
/// remembered of the item goes; and what other rows hold of a place in the item, a
/// directory, is taken from them, since no place will ever be in it again: the place of an
/// empty file, a taken name, and a refusal of a version at a place in it.
pub(super) fn item_gone_statements() -> String {
    format!(
        "
    DELETE FROM step_memory WHERE local_item_id = OLD.local_item_id;
    UPDATE step_memory SET session_empty_file_parent_id = NULL, session_empty_file_name = NULL, session_empty_file_folded_name = NULL
     WHERE session_empty_file_parent_id = OLD.local_item_id;
    UPDATE step_memory SET {TAKEN_NAME_CLEARED} WHERE taken_parent_id = OLD.local_item_id;
    UPDATE step_memory SET refusal_reason = NULL, refused_parent_id = NULL, refused_name = NULL, refused_size = NULL, refused_mtime = NULL,
           refused_mtime_nsec = NULL, refused_hash = NULL, refused_content_tag = NULL, refused_change_count = NULL
     WHERE refused_parent_id = OLD.local_item_id;"
    )
}

/// The columns of a taken name, set to nothing: what follows `SET` where one is forgotten
/// by a statement.
pub(super) const TAKEN_NAME_CLEARED: &str = "taken_parent_id = NULL, taken_name = NULL, taken_holder_name = NULL, taken_holder_folded_name = NULL";

/// A name as the tables keep it, as `items` keeps one: text when it is UTF-8 and its bytes
/// otherwise.
pub(super) fn name_value(name: &OsStr) -> Value {
    path_value(Path::new(name))
}

/// A name folded by the store's rule (`rule`), as the tables keep it.
pub(super) fn folded_name_value(name: &OsStr, rule: NameRule) -> Value {
    name_value(FoldedName::of(name, rule).as_os_str())
}

/// The columns of a row, read one after the other in the order of [`columns`].
struct RowReader<'a, 'r> {
    row: &'a rusqlite::Row<'r>,
    at: usize,
}

impl RowReader<'_, '_> {
    fn next<T: FromSql>(&mut self) -> rusqlite::Result<T> {
        self.at += 1;
        self.row.get(self.at - 1)
    }

    fn name(&mut self) -> rusqlite::Result<Option<OsString>> {
        self.at += 1;
        let value = self.row.get_ref(self.at - 1)?;
        Ok((value != rusqlite::types::ValueRef::Null).then(|| path_from(value).into_os_string()))
    }

    fn place(&mut self) -> rusqlite::Result<Option<ItemPlace>> {
        let (parent, name) = (self.next::<Option<i64>>()?, self.name()?);
        Ok(parent.zip(name).map(|(parent, name)| ItemPlace { parent_local_item_id: LocalItemId::new(parent), name }))
    }

    fn content(&mut self) -> rusqlite::Result<Option<ContentVersion>> {
        let (size, mtime, mtime_nsec): (Option<i64>, Option<i64>, Option<u32>) = (self.next()?, self.next()?, self.next()?);
        let (hash, content_tag, change_count): (Option<String>, Option<String>, Option<i64>) = (self.next()?, self.next()?, self.next()?);
        let Some(size) = size else { return Ok(None) };
        let (size, mtime, mtime_nsec) = (size.max(0) as u64, mtime.unwrap_or(0), mtime_nsec.unwrap_or(0));
        Ok(Some(match change_count {
            Some(change_count) => ContentVersion::ChangedHere { size, mtime, mtime_nsec, change_count: change_count.max(0) as u64 },
            None => ContentVersion::Hashed { size, mtime, mtime_nsec, hash: hash.map(ContentHash::new), content_tag: content_tag.map(ContentTag::new) },
        }))
    }
}

/// An [`ItemMemory`] read from a query that selects [`column_names`], from the column `first`.
fn memory_from(row: &rusqlite::Row<'_>, first: usize) -> rusqlite::Result<ItemMemory> {
    let mut read = RowReader { row, at: first };
    let unsent_since = read.next::<Option<i64>>()?.map(|unsent_since| unsent_since.max(0) as u64);
    let (address, expires_at, next_offset): (Option<String>, Option<i64>, Option<i64>) = (read.next()?, read.next()?, read.next()?);
    let (content, empty_file_place) = (read.content()?, read.place()?);
    read.next::<Value>()?;
    let upload_session = address.zip(content).map(|(address, content)| UploadSessionRecord {
        address: UploadSessionAddress::new(address),
        expires_at,
        next_offset: next_offset.unwrap_or(0).max(0) as u64,
        content,
        empty_file_place,
    });
    let (drive_id, item_id, content_tag, item_tag): (Option<String>, Option<String>, Option<String>, Option<String>) = (read.next()?, read.next()?, read.next()?, read.next()?);
    let mismatched_item = mismatched_item_from(drive_id, item_id, content_tag.map(ContentTag::new), item_tag.map(ItemTag::new));
    let (name, toward) = (read.name()?, read.place()?);
    let temporary_name = name.zip(toward).map(|(name, toward)| TemporaryName { name, toward });
    let (count, next_try_at, last_failure): (Option<u32>, Option<i64>, Option<String>) = (read.next()?, read.next()?, read.next()?);
    let failed_tries = count.zip(last_failure).map(|(count, last_failure)| FailedTries { count, next_try_at, last_failure: Reason::parse(&last_failure) });
    let (content, free_space) = (read.content()?, read.next::<Option<i64>>()?);
    let space_refusal = content.zip(free_space).map(|(content, free_space)| SpaceRefusal { content, free_space: free_space.max(0) as u64 });
    let (reason, place, content) = (read.next::<Option<String>>()?, read.place()?, read.content()?);
    // A refused version has a place; a refused removal has none.
    let refused = match place {
        Some(place) => RefusedVersion::Shown(ItemVersion { place: Some(place), content }),
        None => RefusedVersion::Removal,
    };
    let refusal = reason.map(|reason| Refusal { reason: Reason::parse(&reason), version: refused });
    let (place, holder_name) = (read.place()?, read.name()?);
    read.next::<Value>()?;
    let taken_name = place.zip(holder_name).map(|(place, holder_name)| TakenName { place, holder_name });
    let is_removal_confirmed = read.next::<Option<bool>>()?.unwrap_or(false);
    Ok(ItemMemory { unsent_since, upload_session, mismatched_item, temporary_name, failed_tries, space_refusal, refusal, taken_name, is_removal_confirmed })
}

/// The item an upload left, as two tables keep it: its drive, its id, and the tag of the
/// upload's answer. `None` where no id is kept, and for a drive id that is no drive's.
pub(super) fn mismatched_item_from(drive_id: Option<String>, item_id: Option<String>, content_tag: Option<ContentTag>, item_tag: Option<ItemTag>) -> Option<MismatchedItem> {
    let item = CloudItemReference { drive_id: drive_id.and_then(DriveId::new)?, item_id: CloudItemId::new(item_id?) };
    Some(MismatchedItem::of_answer(item, content_tag.as_ref(), item_tag.as_ref()))
}

/// The content tag and the item tag an upload's tag is kept as.
fn tag_values(tag: Option<&UploadTag>) -> [Value; 2] {
    let (content_tag, item_tag) = match tag {
        Some(UploadTag::ContentTag(tag)) => (Some(tag.as_str().to_owned()), None),
        Some(UploadTag::ItemTag(tag)) => (None, Some(tag.as_str().to_owned())),
        Some(UploadTag::NotGiven) | None => (None, None),
    };
    [optional(content_tag), optional(item_tag)]
}

fn content_values(content: Option<&ContentVersion>) -> [Value; 6] {
    match content {
        None => [Value::Null, Value::Null, Value::Null, Value::Null, Value::Null, Value::Null],
        Some(ContentVersion::Hashed { size, mtime, mtime_nsec, hash, content_tag }) => {
            let (hash, content_tag) = (hash.as_ref().map(|hash| hash.as_str().to_owned()), content_tag.as_ref().map(|tag| tag.as_str().to_owned()));
            [(*size as i64).into(), (*mtime).into(), i64::from(*mtime_nsec).into(), hash.into(), content_tag.into(), Value::Null]
        }
        Some(ContentVersion::ChangedHere { size, mtime, mtime_nsec, change_count }) => {
            [(*size as i64).into(), (*mtime).into(), i64::from(*mtime_nsec).into(), Value::Null, Value::Null, (*change_count as i64).into()]
        }
    }
}

fn place_values(place: Option<&ItemPlace>) -> [Value; 2] {
    match place {
        Some(place) => [place.parent_local_item_id.as_i64().into(), name_value(&place.name)],
        None => [Value::Null, Value::Null],
    }
}

fn optional<T: Into<Value>>(value: Option<T>) -> Value {
    value.map_or(Value::Null, Into::into)
}

/// The values of [`column_names`], in their order, names folded by `rule`.
fn values_of(memory: &ItemMemory, rule: NameRule) -> Vec<Value> {
    let mut values: Vec<Value> = vec![optional(memory.unsent_since.map(|unsent_since| unsent_since as i64))];
    let session = memory.upload_session.as_ref();
    values.push(optional(session.map(|session| session.address.as_str().to_owned())));
    values.push(optional(session.and_then(|session| session.expires_at)));
    values.push(optional(session.map(|session| session.next_offset as i64)));
    values.extend(content_values(session.map(|session| &session.content)));
    let empty_file_place = session.and_then(|session| session.empty_file_place.as_ref());
    values.extend(place_values(empty_file_place));
    values.push(empty_file_place.map_or(Value::Null, |place| folded_name_value(&place.name, rule)));
    let mismatched = memory.mismatched_item.as_ref();
    values.push(optional(mismatched.map(|upload| upload.item.drive_id.as_str().to_owned())));
    values.push(optional(mismatched.map(|upload| upload.item.item_id.as_str().to_owned())));
    values.extend(tag_values(mismatched.map(|upload| &upload.tag)));
    let temporary = memory.temporary_name.as_ref();
    values.push(temporary.map_or(Value::Null, |temporary| name_value(&temporary.name)));
    values.extend(place_values(temporary.map(|temporary| &temporary.toward)));
    let tries = memory.failed_tries.as_ref();
    values.push(optional(tries.map(|tries| i64::from(tries.count))));
    values.push(optional(tries.and_then(|tries| tries.next_try_at)));
    values.push(optional(tries.map(|tries| tries.last_failure.to_string())));
    let space_refusal = memory.space_refusal.as_ref();
    values.extend(content_values(space_refusal.map(|space_refusal| &space_refusal.content)));
    values.push(optional(space_refusal.map(|space_refusal| space_refusal.free_space as i64)));
    let refusal = memory.refusal.as_ref();
    let refused = match refusal.map(|refusal| &refusal.version) {
        Some(RefusedVersion::Shown(version)) => Some(version),
        Some(RefusedVersion::Removal) | None => None,
    };
    values.push(optional(refusal.map(|refusal| refusal.reason.to_string())));
    values.extend(place_values(refused.and_then(|version| version.place.as_ref())));
    values.extend(content_values(refused.and_then(|version| version.content.as_ref())));
    let taken = memory.taken_name.as_ref();
    values.extend(place_values(taken.map(|taken| &taken.place)));
    values.push(taken.map_or(Value::Null, |taken| name_value(&taken.holder_name)));
    values.push(taken.map_or(Value::Null, |taken| folded_name_value(&taken.holder_name, rule)));
    values.push(optional(memory.is_removal_confirmed.then_some(1)));
    values
}

/// The names of every column after the key, in the order of [`columns`], [`REMOVAL_CONFIRMED`]
/// last.
fn column_names() -> String {
    columns().iter().map(|(name, _)| name.as_str()).chain([REMOVAL_CONFIRMED]).collect::<Vec<_>>().join(", ")
}

/// What is kept of `item`, whether its row still says it or not; nothing when no row is
/// kept.
pub(super) fn read_memory(conn: &Connection, item: LocalItemId) -> Result<ItemMemory, TreeError> {
    let sql = format!("SELECT {} FROM step_memory WHERE local_item_id = ?1", column_names());
    Ok(conn.prepare_cached(&sql)?.query_row([item.as_i64()], |row| memory_from(row, 0)).optional()?.unwrap_or_default())
}

/// `memory` is what is kept of `item` from now on, whole; a memory with nothing in it keeps
/// no row.
pub(super) fn write_memory(conn: &Connection, item: LocalItemId, memory: &ItemMemory) -> Result<(), TreeError> {
    let mut memory = memory.clone();
    memory.keep_stamp_only_with_its_facts();
    let memory = &memory;
    if memory.is_empty() {
        conn.prepare_cached("DELETE FROM step_memory WHERE local_item_id = ?1")?.execute([item.as_i64()])?;
        return Ok(());
    }
    let mut values = vec![Value::from(item.as_i64())];
    values.extend(values_of(memory, crate::meta::name_rule(conn)?));
    let marks = (1..=values.len()).map(|n| format!("?{n}")).collect::<Vec<_>>().join(", ");
    let sql = format!("INSERT OR REPLACE INTO step_memory (local_item_id, {}) VALUES ({marks})", column_names());
    conn.prepare_cached(&sql)?.execute(rusqlite::params_from_iter(values))?;
    Ok(())
}

/// The rows a query finds, each with its item: `condition` is what follows `WHERE`, with
/// `values` for its marks, and may end with an order and a limit.
pub(super) fn list_memories(conn: &Connection, condition: &str, values: &[Value]) -> Result<Vec<(LocalItemId, ItemMemory)>, TreeError> {
    let sql = format!("SELECT local_item_id, {} FROM step_memory WHERE {condition}", column_names());
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map(rusqlite::params_from_iter(values), |row| Ok((LocalItemId::new(row.get(0)?), memory_from(row, 1)?)))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}
