//! A row of `items` in the database: the one place it is read from SQLite, written to it
//! and removed from it. What is here writes a row as it is told, with no rule of the rows
//! asked but the one of names and the one of an item id of the cloud, each asked wherever
//! such a thing is written: only
//! [`ItemStore`]'s operations and the operations on bindings call it, and
//! nothing outside `item_store` can.

use crate::model::{encode_placement, ContentHash, ContentTag, ItemTag, SkipReason};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::Path;

use k1drive_cloud::NameRule;
use k1drive_fs::directory_entry_name::{check_directory_entry_name, DirectoryEntryNameProblem};
use rusqlite::types::Value;
use rusqlite::{params, Connection, OptionalExtension};

use super::item_pins::forget_pins_of_rows;
use super::{refuse, NOT_PLACED};
use crate::model::{ContentPresence, ContentVersion, DriveId, Item, ItemKind, ItemPlace, ItemVersion, LocalItemId, CloudItemId, CloudItemReference, Placement, PLACED};
use crate::path_column::{path_from, path_value};
use crate::duplicate_number::{keep_number, show_with_number};
use crate::listing_root::{walk_to_listing_root, ListingRoot, RootStep, Shortcut};
use crate::sync_plan::is_same_content_but_for_time;
use crate::FoldedName;
use crate::{meta, TreeError};

/// The columns of a content, after the word that says whose it is.
pub(super) const CONTENT_COLUMNS: [&str; 6] = ["size", "mtime", "mtime_nsec", "hash", "content_tag", "change_count"];

/// The columns of an [`Item`], in the order [`item_from`] reads them and [`values_of`] gives them.
pub(super) const ITEM_COLUMNS: &str = "local_item_id, cloud_drive_id, cloud_item_id, kind, \
     local_parent_id, local_name, local_folded_name, local_size, local_mtime, local_mtime_nsec, local_hash, local_content_tag, local_change_count, \
     cloud_parent_id, cloud_name, cloud_folded_name, cloud_size, cloud_mtime, cloud_mtime_nsec, cloud_hash, cloud_content_tag, cloud_change_count, \
     cloud_item_tag, cloud_mime, duplicate_number, cloud_web_link_extension, \
     synced_parent_id, synced_name, synced_size, synced_mtime, synced_mtime_nsec, synced_hash, synced_content_tag, synced_change_count, \
     content_presence, \
     before_write_size, before_write_mtime, before_write_mtime_nsec, before_write_hash, before_write_content_tag, before_write_change_count, \
     placement, is_name_ignored, confirmed_at_count, target_drive_id, target_item_id, is_executable, unsent_since";

/// The column of [`ITEM_COLUMNS`] that is read and never written here: the schema keeps it
/// with every write of a local version or of a synced place or content (the triggers
/// `items_unsent_since_*`).
const UNSENT_SINCE: &str = "unsent_since";

/// The column of [`ITEM_COLUMNS`] that a write of the whole row leaves as it is: the
/// executable bit is written by [`set_executable_bit`] alone, so that a row written back
/// from what a step or a listing knows of the item never takes the bit off.
const IS_EXECUTABLE: &str = "is_executable";

/// SQL for "the local place or content of `row` is not the synced one", `row` being the
/// empty text for the row a statement is about, or `NEW.` in a trigger: the two differ in
/// the place or in the content, or one is there and the other is not. The triggers that
/// keep `unsent_since` ask it in these words.
pub(crate) fn unsent(row: &str) -> String {
    let differs = |column: &str| format!("{row}local_{column} IS NOT {row}synced_{column}");
    let places = ["parent_id", "name"].map(differs).join(" OR ");
    let contents = CONTENT_COLUMNS.map(differs).join(" OR ");
    format!("({places} OR {contents})")
}

/// The columns [`unsent`] reads: a write of any of them is a write of a local version or
/// of a synced place or content.
pub(crate) fn unsent_columns() -> String {
    let of = |side: &str| std::iter::once("parent_id").chain(["name"]).chain(CONTENT_COLUMNS).map(|column| format!("{side}_{column}")).collect::<Vec<_>>();
    [of("local"), of("synced")].concat().join(", ")
}

/// SQL for "the item of `row` is left here, and so never sent", `row` being the empty text
/// for the row a statement is about, or `NEW.` or `OLD.` in a trigger: it has no binding,
/// and the upload rules ignore its own name or that of a directory above it that has no
/// binding (`is_below_ignored_directory`). The index `items_unsent` leaves these rows out,
/// and a query finds the others by it when it asks in these words.
pub(crate) fn left_here(row: &str) -> String {
    format!("({row}cloud_item_id IS NULL AND ({row}is_name_ignored != 0 OR {row}is_below_ignored_directory != 0))")
}

/// SQL for "what is in the row `parent` is below an ignored directory": the row is below
/// one itself, or is one — its own name is ignored and it has no binding.
const HOLDS_BELOW_IGNORED_DIRECTORY: &str = "(parent.is_below_ignored_directory != 0 OR (parent.cloud_item_id IS NULL AND parent.is_name_ignored != 0))";

/// The row of `item` says whether a directory above it in the folder has an ignored name
/// and no binding (`is_below_ignored_directory`), and so does every row the folder shows
/// below it of which that changed. Called by each writer of what it is derived from — a
/// local place, what the rules say of a name, a binding — after its statement, so that the
/// column is right of every row whoever wrote. One statement: from `item` down, as far as
/// rows change, since what does not change of a directory changes nothing below it.
fn write_is_below_ignored_directory(conn: &Connection, item: LocalItemId) -> Result<(), TreeError> {
    let sql = format!(
        "UPDATE items SET is_below_ignored_directory = NOT is_below_ignored_directory WHERE local_item_id IN (
             WITH RECURSIVE written(id, is_below, is_changed) AS (
                 SELECT item.local_item_id, is_below, item.is_below_ignored_directory IS NOT is_below
                     FROM items item, (SELECT COALESCE((SELECT {HOLDS_BELOW_IGNORED_DIRECTORY} FROM items parent WHERE parent.local_item_id = (SELECT local_parent_id FROM items WHERE local_item_id = ?1)), 0) AS is_below)
                     WHERE item.local_item_id = ?1
                 UNION ALL
                 SELECT child.local_item_id, (written.is_below OR (parent.cloud_item_id IS NULL AND parent.is_name_ignored != 0)), 1
                     FROM written JOIN items parent ON parent.local_item_id = written.id JOIN items child INDEXED BY items_local_place ON child.local_parent_id = written.id
                     WHERE child.is_below_ignored_directory IS NOT (written.is_below OR (parent.cloud_item_id IS NULL AND parent.is_name_ignored != 0)))
             SELECT id FROM written WHERE is_changed)"
    );
    conn.prepare_cached(&sql)?.execute([item.as_i64()])?;
    Ok(())
}

/// Whether `item` is left here ([`left_here`]); `None` for an id with no row.
pub(super) fn find_is_left_here(conn: &Connection, item: LocalItemId) -> Result<Option<bool>, TreeError> {
    Ok(conn.prepare_cached(&format!("SELECT {} FROM items WHERE local_item_id = ?1", left_here("")))?.query_row([item.as_i64()], |row| row.get(0)).optional()?)
}

/// SQL for "the row's cloud place or content is not the synced one": what the cloud
/// changed, made or removed since the two sides last agreed, and what they never agreed
/// on. The index `items_changed_in_cloud` holds these rows, and a query finds them by it
/// when it asks in these words. The time of a content is not asked: a time alone is no
/// change of a content (`sync_plan::side_change::is_same_content_but_for_time`), and the
/// time set on a clean copy here, which the cloud's content does not have, would keep the
/// row among these for good.
pub(crate) const CHANGED_IN_CLOUD: &str = "(cloud_parent_id IS NOT synced_parent_id OR cloud_name IS NOT synced_name \
     OR cloud_size IS NOT synced_size \
     OR cloud_hash IS NOT synced_hash OR cloud_content_tag IS NOT synced_content_tag OR cloud_change_count IS NOT synced_change_count)";

/// Whether `item` differs, as the two indexes of what differs have it, in Rust: it is
/// unsent (`items_unsent`, which leaves out what is left here), or its cloud place or
/// content is not the synced one ([`CHANGED_IN_CLOUD`], `items_changed_in_cloud`),
/// the time of a content alone being no change here as there. What the plan's reading
/// closes the set by (`sync_plan_reading`): a row the window read by those indexes is one
/// this says differs, and its relatives are given with it. An unsent row that is left here
/// differs too, though its index leaves it out: it is given only for another's sake, and
/// then with its relatives.
pub(crate) fn is_differing(item: &Item) -> bool {
    let cloud_place = item.cloud.as_ref().and_then(|cloud| cloud.place.as_ref());
    let cloud_content = item.cloud.as_ref().and_then(|cloud| cloud.content.as_ref());
    item.unsent_since.is_some() || cloud_place != item.synced_place.as_ref() || !is_same_content_but_for_time(cloud_content, item.synced_content.as_ref())
}

/// SQL for "the row is a binding and nothing else": no version on either side and nothing
/// agreed on, and not the root's. The index `items_binding_alone` holds these rows by their
/// stamp, and a query finds them by it when it asks in these words.
pub(crate) const BINDING_ALONE: &str = "cloud_item_id IS NOT NULL AND local_parent_id IS NULL AND cloud_parent_id IS NULL \
     AND synced_parent_id IS NULL AND synced_size IS NULL AND local_item_id != 1";

/// Where each column of [`ITEM_COLUMNS`] is; a content's is where its first column is.
mod column_index {
    use super::ITEM_COLUMNS;
    use crate::model::column;

    pub(super) const LOCAL_ITEM_ID: usize = column(ITEM_COLUMNS, "local_item_id");
    pub(super) const CLOUD_DRIVE_ID: usize = column(ITEM_COLUMNS, "cloud_drive_id");
    pub(super) const CLOUD_ITEM_ID: usize = column(ITEM_COLUMNS, "cloud_item_id");
    pub(super) const KIND: usize = column(ITEM_COLUMNS, "kind");
    pub(super) const LOCAL_PARENT_ID: usize = column(ITEM_COLUMNS, "local_parent_id");
    pub(super) const LOCAL_NAME: usize = column(ITEM_COLUMNS, "local_name");
    pub(super) const LOCAL_CONTENT: usize = column(ITEM_COLUMNS, "local_size");
    pub(super) const CLOUD_PARENT_ID: usize = column(ITEM_COLUMNS, "cloud_parent_id");
    pub(super) const CLOUD_NAME: usize = column(ITEM_COLUMNS, "cloud_name");
    pub(super) const CLOUD_CONTENT: usize = column(ITEM_COLUMNS, "cloud_size");
    pub(super) const CLOUD_ITEM_TAG: usize = column(ITEM_COLUMNS, "cloud_item_tag");
    pub(super) const CLOUD_MIME: usize = column(ITEM_COLUMNS, "cloud_mime");
    pub(super) const DUPLICATE_NUMBER: usize = column(ITEM_COLUMNS, "duplicate_number");
    pub(super) const CLOUD_WEB_LINK_EXTENSION: usize = column(ITEM_COLUMNS, "cloud_web_link_extension");
    pub(super) const SYNCED_PARENT_ID: usize = column(ITEM_COLUMNS, "synced_parent_id");
    pub(super) const SYNCED_NAME: usize = column(ITEM_COLUMNS, "synced_name");
    pub(super) const SYNCED_CONTENT: usize = column(ITEM_COLUMNS, "synced_size");
    pub(super) const CONTENT_PRESENCE: usize = column(ITEM_COLUMNS, "content_presence");
    pub(super) const CONTENT_BEFORE_WRITE: usize = column(ITEM_COLUMNS, "before_write_size");
    pub(super) const PLACEMENT: usize = column(ITEM_COLUMNS, "placement");
    pub(super) const IS_NAME_IGNORED: usize = column(ITEM_COLUMNS, "is_name_ignored");
    pub(super) const CONFIRMED_AT_COUNT: usize = column(ITEM_COLUMNS, "confirmed_at_count");
    pub(super) const TARGET_DRIVE_ID: usize = column(ITEM_COLUMNS, "target_drive_id");
    pub(super) const TARGET_ITEM_ID: usize = column(ITEM_COLUMNS, "target_item_id");
    pub(super) const IS_EXECUTABLE: usize = column(ITEM_COLUMNS, "is_executable");
    pub(super) const UNSENT_SINCE: usize = column(ITEM_COLUMNS, "unsent_since");
}

/// A name as `items` keeps it: text when it is UTF-8 and its bytes otherwise, as the upload queue
/// keeps a path, so that one name always has one form and is found by equality.
pub(super) fn name_value(name: &OsStr) -> Value {
    path_value(Path::new(name))
}

/// The one check of every name a row is written with, local or synced: the name of a
/// directory entry ([`check_directory_entry_name`]). An item's path is made of the stored
/// names, and the disk is touched by it. Its length is not asked: a stored name is one the
/// backing directory took, whose filesystem says how long a name may be, and refusing the
/// row after the disk changed would part the two.
pub(super) fn check_name(name: &OsStr) -> Result<(), TreeError> {
    match check_directory_entry_name(name) {
        Ok(()) | Err(DirectoryEntryNameProblem::TooLong) => Ok(()),
        Err(DirectoryEntryNameProblem::Empty | DirectoryEntryNameProblem::DotOrDotDot | DirectoryEntryNameProblem::Slash | DirectoryEntryNameProblem::Nul) => {
            Err(refuse(format!("{name:?} is no name of a directory entry")))
        }
    }
}

/// The one check of every binding a row is written with: an item id of the cloud is not the
/// empty text. A drive id never is ([`DriveId`]).
fn check_cloud_item_id(cloud_item: Option<&CloudItemReference>) -> Result<(), TreeError> {
    match cloud_item {
        Some(reference) if reference.item_id.as_str().is_empty() => Err(refuse("the empty text is no item id of the cloud".to_owned())),
        _ => Ok(()),
    }
}

fn check_names(item_local: Option<&ItemVersion>, synced_place: Option<&ItemPlace>) -> Result<(), TreeError> {
    item_local.and_then(|local| local.place.as_ref()).into_iter().chain(synced_place).try_for_each(|place| check_name(&place.name))
}

pub(super) fn content_from(row: &rusqlite::Row<'_>, first: usize) -> rusqlite::Result<Option<ContentVersion>> {
    let Some(size) = row.get::<_, Option<i64>>(first)? else { return Ok(None) };
    let (size, mtime, mtime_nsec) = (size.max(0) as u64, row.get::<_, Option<i64>>(first + 1)?.unwrap_or(0), row.get::<_, Option<u32>>(first + 2)?.unwrap_or(0));
    Ok(Some(match row.get::<_, Option<i64>>(first + 5)? {
        Some(change_count) => ContentVersion::ChangedHere { size, mtime, mtime_nsec, change_count: change_count.max(0) as u64 },
        None => ContentVersion::Hashed { size, mtime, mtime_nsec, hash: row.get::<_, Option<String>>(first + 3)?.map(ContentHash::new), content_tag: row.get::<_, Option<String>>(first + 4)?.map(ContentTag::new) },
    }))
}

fn place_from(row: &rusqlite::Row<'_>, parent: usize, name: usize) -> rusqlite::Result<Option<ItemPlace>> {
    Ok(row
        .get::<_, Option<i64>>(parent)?
        .map(|parent| -> rusqlite::Result<ItemPlace> { Ok(ItemPlace { parent_local_item_id: LocalItemId::new(parent), name: path_from(row.get_ref(name)?).into_os_string() }) })
        .transpose()?)
}

/// An [`Item`] read from a query that selects [`ITEM_COLUMNS`].
pub(super) fn item_from(row: &rusqlite::Row<'_>) -> rusqlite::Result<Item> {
    let reference = |drive: usize, item: usize| -> rusqlite::Result<Option<CloudItemReference>> {
        let (drive_id, item_id): (Option<String>, Option<String>) = (row.get(drive)?, row.get(item)?);
        Ok(match (drive_id.and_then(DriveId::new), item_id) {
            (Some(drive_id), Some(item_id)) => Some(CloudItemReference { drive_id, item_id: CloudItemId::new(item_id) }),
            _ => None,
        })
    };
    let cloud_item = reference(column_index::CLOUD_DRIVE_ID, column_index::CLOUD_ITEM_ID)?;
    let local_item_id = LocalItemId::new(row.get(column_index::LOCAL_ITEM_ID)?);
    // The folder shows what has a local place, and the root, which has none.
    let local = match place_from(row, column_index::LOCAL_PARENT_ID, column_index::LOCAL_NAME)? {
        Some(place) => Some(ItemVersion { place: Some(place), content: content_from(row, column_index::LOCAL_CONTENT)? }),
        None if local_item_id == LocalItemId::ROOT => Some(ItemVersion { place: None, content: None }),
        None => None,
    };
    // The cloud has what has a place there, and the root, which has none, once it is bound.
    let cloud = match place_from(row, column_index::CLOUD_PARENT_ID, column_index::CLOUD_NAME)? {
        Some(place) => Some(ItemVersion { place: Some(place), content: content_from(row, column_index::CLOUD_CONTENT)? }),
        None if local_item_id == LocalItemId::ROOT && cloud_item.is_some() => Some(ItemVersion { place: None, content: None }),
        None => None,
    };
    Ok(Item {
        local_item_id,
        cloud_item,
        kind: ItemKind::decode(&row.get::<_, String>(column_index::KIND)?),
        local,
        cloud,
        cloud_item_tag: row.get::<_, Option<String>>(column_index::CLOUD_ITEM_TAG)?.map(ItemTag::new),
        cloud_mime: row.get(column_index::CLOUD_MIME)?,
        synced_place: place_from(row, column_index::SYNCED_PARENT_ID, column_index::SYNCED_NAME)?,
        synced_content: content_from(row, column_index::SYNCED_CONTENT)?,
        content_presence: ContentPresence::decode(&row.get::<_, String>(column_index::CONTENT_PRESENCE)?),
        content_before_write: content_from(row, column_index::CONTENT_BEFORE_WRITE)?,
        placement: crate::model::decode_placement(&row.get::<_, String>(column_index::PLACEMENT)?),
        is_name_ignored: row.get::<_, i64>(column_index::IS_NAME_IGNORED)? != 0,
        confirmed_at_count: row.get::<_, i64>(column_index::CONFIRMED_AT_COUNT)?.max(0) as u64,
        is_executable: row.get::<_, i64>(column_index::IS_EXECUTABLE)? != 0,
        unsent_since: row.get::<_, Option<i64>>(column_index::UNSENT_SINCE)?.map(|stamp| stamp.max(0) as u64),
        duplicate_number: row.get(column_index::DUPLICATE_NUMBER)?,
        cloud_web_link_extension: row.get(column_index::CLOUD_WEB_LINK_EXTENSION)?,
        shortcut_target: reference(column_index::TARGET_DRIVE_ID, column_index::TARGET_ITEM_ID)?,
    })
}

pub(super) fn content_values(content: Option<&ContentVersion>) -> [Value; CONTENT_COLUMNS.len()] {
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

/// The values of a local or a cloud place: the parent, the name, and the name folded by the
/// store's rule (`rule`), which is written wherever the name is.
fn folded_place_values(place: Option<&ItemPlace>, rule: NameRule) -> [Value; 3] {
    let [parent, name] = place_values(place);
    [parent, name, place.map_or(Value::Null, |place| name_value(FoldedName::of(&place.name, rule).as_os_str()))]
}

/// What the cloud has of an item beside its version, as a row keeps it: its item tag, the
/// MIME type of its content, the duplicate number its name is shown under and the web link
/// extension the name ends with.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct CloudVersionFacts<'a> {
    pub(super) item_tag: Option<&'a ItemTag>,
    pub(super) mime: Option<&'a str>,
    pub(super) duplicate_number: Option<u32>,
    pub(super) web_link_extension: Option<&'a str>,
    /// The folder of another drive a shortcut points to: written by a listing alone, with
    /// the cloud version ([`set_cloud_version`]).
    pub(super) shortcut_target: Option<&'a CloudItemReference>,
}

/// The values of the `cloud_` columns, in their order: the place, the content, the item
/// tag, the MIME type, the duplicate number and the web link extension.
fn cloud_values(cloud: Option<&ItemVersion>, facts: CloudVersionFacts<'_>, rule: NameRule) -> Vec<Value> {
    let mut values: Vec<Value> = folded_place_values(cloud.and_then(|cloud| cloud.place.as_ref()), rule).into();
    values.extend(content_values(cloud.and_then(|cloud| cloud.content.as_ref())));
    values.push(facts.item_tag.map(|tag| tag.as_str().to_owned()).into());
    values.push(facts.mime.map(str::to_owned).into());
    values.push(facts.duplicate_number.into());
    values.push(facts.web_link_extension.map(str::to_owned).into());
    values
}

/// The value of every column [`written_columns`] names, in their order, names folded by
/// `rule`.
fn values_of(item: &Item, rule: NameRule) -> Vec<Value> {
    let binding = item.cloud_item.as_ref();
    let local = item.local.as_ref();
    let mut values: Vec<Value> = vec![binding.map(|b| b.drive_id.as_str().to_owned()).into(), binding.map(|b| b.item_id.as_str().to_owned()).into()];
    values.push(item.kind.as_str().to_owned().into());
    values.extend(folded_place_values(local.and_then(|local| local.place.as_ref()), rule));
    values.extend(content_values(local.and_then(|local| local.content.as_ref())));
    let facts = CloudVersionFacts { item_tag: item.cloud_item_tag.as_ref(), mime: item.cloud_mime.as_deref(), duplicate_number: item.duplicate_number, web_link_extension: item.cloud_web_link_extension.as_deref(), shortcut_target: None };
    values.extend(cloud_values(item.cloud.as_ref(), facts, rule));
    values.extend(place_values(item.synced_place.as_ref()));
    values.extend(content_values(item.synced_content.as_ref()));
    values.push(item.content_presence.as_str().to_owned().into());
    values.extend(content_values(item.content_before_write.as_ref()));
    values.push(crate::model::encode_placement(item.placement).into());
    values.push(i64::from(item.is_name_ignored).into());
    values.push((item.confirmed_at_count as i64).into());
    // A shortcut's target is of its cloud version, and goes with it.
    let target = item.shortcut_target.as_ref().filter(|_| item.cloud.as_ref().is_some_and(|cloud| cloud.place.is_some()));
    values.extend(target_values(target));
    values
}

/// The values of the two columns of a shortcut's target.
fn target_values(target: Option<&CloudItemReference>) -> [Value; 2] {
    [target.map(|target| target.drive_id.as_str().to_owned()).into(), target.map(|target| target.item_id.as_str().to_owned()).into()]
}

/// The names of [`ITEM_COLUMNS`] but the first, the key, [`UNSENT_SINCE`], which the
/// schema keeps, and [`IS_EXECUTABLE`], which has a writer of its own.
fn written_columns() -> impl Iterator<Item = &'static str> {
    ITEM_COLUMNS.split(',').map(str::trim).skip(1).filter(|column| *column != UNSENT_SINCE && *column != IS_EXECUTABLE)
}

/// A new row: an item of `kind` with this binding and this local version, and nothing
/// agreed on for it yet. The id the row was given.
pub(super) fn insert_item(
    conn: &Connection,
    kind: ItemKind,
    cloud_item: Option<&CloudItemReference>,
    local: Option<&ItemVersion>,
    content_presence: ContentPresence,
    is_name_ignored: bool,
) -> Result<LocalItemId, TreeError> {
    check_names(local, None)?;
    check_cloud_item_id(cloud_item)?;
    let mut values: Vec<Value> = vec![cloud_item.map(|b| b.drive_id.as_str().to_owned()).into(), cloud_item.map(|b| b.item_id.as_str().to_owned()).into(), kind.as_str().to_owned().into()];
    values.extend(folded_place_values(local.and_then(|local| local.place.as_ref()), meta::name_rule(conn)?));
    values.extend(content_values(local.and_then(|local| local.content.as_ref())));
    values.push(content_presence.as_str().to_owned().into());
    values.push(i64::from(is_name_ignored).into());
    let content = CONTENT_COLUMNS.map(|column| format!("local_{column}")).join(", ");
    let places = (1..=values.len()).map(|n| format!("?{n}")).collect::<Vec<_>>().join(", ");
    let sql = format!("INSERT INTO items (cloud_drive_id, cloud_item_id, kind, local_parent_id, local_name, local_folded_name, {content}, content_presence, is_name_ignored) VALUES ({places})");
    conn.prepare_cached(&sql)?.execute(rusqlite::params_from_iter(values))?;
    let made = LocalItemId::new(conn.last_insert_rowid());
    write_is_below_ignored_directory(conn, made)?;
    Ok(made)
}

/// The row of `item.local_item_id` is `item` from now on.
pub(crate) fn write_item(conn: &Connection, item: &Item) -> Result<(), TreeError> {
    check_names(item.local.as_ref(), item.synced_place.as_ref())?;
    check_cloud_item_id(item.cloud_item.as_ref())?;
    let sets = written_columns().enumerate().map(|(n, column)| format!("{column} = ?{}", n + 1)).collect::<Vec<_>>().join(", ");
    let mut values = values_of(item, meta::name_rule(conn)?);
    values.push(item.local_item_id.as_i64().into());
    let sql = format!("UPDATE items SET {sets} WHERE local_item_id = ?{}", values.len());
    if conn.prepare_cached(&sql)?.execute(rusqlite::params_from_iter(values))? == 0 {
        return Err(refuse(format!("item {} has no row to write", item.local_item_id)));
    }
    write_is_below_ignored_directory(conn, item.local_item_id)
}

/// The file `item` has its owner's executable bit from now on, or has it no more. Whether
/// a row was written: none is for an id with no row and for a directory, which has no
/// such bit.
pub(super) fn set_executable_bit(conn: &Connection, item: LocalItemId, is_executable: bool) -> Result<bool, TreeError> {
    let written = conn.prepare_cached("UPDATE items SET is_executable = ?2 WHERE local_item_id = ?1 AND kind = ?3")?.execute(params![item.as_i64(), is_executable, ItemKind::File.as_str()])?;
    Ok(written > 0)
}

/// The row of `item` goes. Its id is not given again.
pub(super) fn delete_item(conn: &Connection, item: LocalItemId) -> Result<(), TreeError> {
    conn.prepare_cached("DELETE FROM items WHERE local_item_id = ?1")?.execute([item.as_i64()])?;
    Ok(())
}

pub(crate) fn find_item(conn: &Connection, item: LocalItemId) -> Result<Option<Item>, TreeError> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM items WHERE local_item_id = ?1");
    Ok(conn.prepare_cached(&sql)?.query_row([item.as_i64()], item_from).optional()?)
}

pub(super) fn find_item_at(conn: &Connection, directory: LocalItemId, name: &OsStr) -> Result<Option<Item>, TreeError> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM items WHERE local_parent_id = ?1 AND local_name = ?2");
    Ok(conn.prepare_cached(&sql)?.query_row(params![directory.as_i64(), name_value(name)], item_from).optional()?)
}

pub(crate) fn find_bound_item(conn: &Connection, cloud_item: &CloudItemReference) -> Result<Option<Item>, TreeError> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM items WHERE cloud_drive_id = ?1 AND cloud_item_id = ?2");
    Ok(conn.prepare_cached(&sql)?.query_row([cloud_item.drive_id.as_str(), cloud_item.item_id.as_str()], item_from).optional()?)
}

pub(super) fn list_children(conn: &Connection, directory: LocalItemId) -> Result<Vec<Item>, TreeError> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM items WHERE local_parent_id = ?1 ORDER BY local_name");
    let mut statement = conn.prepare_cached(&sql)?;
    let children = statement.query_map([directory.as_i64()], item_from)?.collect::<Result<Vec<_>, _>>()?;
    Ok(children)
}

pub(super) fn list_children_in_cloud(conn: &Connection, directory: LocalItemId) -> Result<Vec<Item>, TreeError> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM items INDEXED BY items_cloud_place WHERE cloud_parent_id = ?1 ORDER BY cloud_name");
    let mut statement = conn.prepare_cached(&sql)?;
    let children = statement.query_map([directory.as_i64()], item_from)?.collect::<Result<Vec<_>, _>>()?;
    Ok(children)
}

/// The rows of one folded name in `directory` on the side `side` (`local` or `cloud`),
/// by local item id: found by that side's index of folded names.
fn list_children_of_side_with_folded_name(conn: &Connection, side: &str, directory: LocalItemId, name: &FoldedName) -> Result<Vec<Item>, TreeError> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM items INDEXED BY items_{side}_folded_place WHERE {side}_parent_id = ?1 AND {side}_folded_name = ?2 ORDER BY local_item_id");
    let mut statement = conn.prepare_cached(&sql)?;
    let children = statement.query_map(params![directory.as_i64(), name_value(name.as_os_str())], item_from)?.collect::<Result<Vec<_>, _>>()?;
    Ok(children)
}

pub(super) fn list_children_with_folded_name(conn: &Connection, directory: LocalItemId, name: &FoldedName) -> Result<Vec<Item>, TreeError> {
    list_children_of_side_with_folded_name(conn, "local", directory, name)
}

pub(super) fn list_children_in_cloud_with_folded_name(conn: &Connection, directory: LocalItemId, name: &FoldedName) -> Result<Vec<Item>, TreeError> {
    list_children_of_side_with_folded_name(conn, "cloud", directory, name)
}

/// `item` is at `place` in the folder from now on, and `is_name_ignored` is what the upload
/// rules say of its name there: the two are written together, since the one is said of the
/// other. The index of local places refuses a place another item has.
pub(super) fn set_local_place(conn: &Connection, item: LocalItemId, place: &ItemPlace, is_name_ignored: bool) -> Result<(), TreeError> {
    check_name(&place.name)?;
    write_local_place(conn, item, place.parent_local_item_id, name_value(&place.name), name_value(FoldedName::of(&place.name, meta::name_rule(conn)?).as_os_str()), is_name_ignored)
}

/// `item` steps aside in the directory it is in, to a name no file can have (it holds a NUL
/// and a `/`, which [`check_name`] lets no stored name hold) and no other item has (it
/// holds the item's id), so that another item can take its place before it takes its next
/// one. The name must not outlive the transaction. It is no text, and folds to itself.
pub(super) fn set_local_place_aside(conn: &Connection, item: LocalItemId, place: &ItemPlace, is_name_ignored: bool) -> Result<(), TreeError> {
    let aside = Value::Blob(format!("\0/{item}").into_bytes());
    write_local_place(conn, item, place.parent_local_item_id, aside.clone(), aside, is_name_ignored)
}

fn write_local_place(conn: &Connection, item: LocalItemId, parent: LocalItemId, name: Value, folded_name: Value, is_name_ignored: bool) -> Result<(), TreeError> {
    conn.prepare_cached("UPDATE items SET local_parent_id = ?2, local_name = ?3, local_folded_name = ?4, is_name_ignored = ?5 WHERE local_item_id = ?1")?
        .execute(params![item.as_i64(), parent.as_i64(), name, folded_name, is_name_ignored])?;
    write_is_below_ignored_directory(conn, item)
}

/// The binding of `item` is `cloud_item` from now on, whatever it was.
pub(super) fn set_binding(conn: &Connection, item: LocalItemId, cloud_item: &CloudItemReference) -> Result<(), TreeError> {
    check_cloud_item_id(Some(cloud_item))?;
    conn.prepare_cached("UPDATE items SET cloud_drive_id = ?2, cloud_item_id = ?3 WHERE local_item_id = ?1")?
        .execute(params![item.as_i64(), cloud_item.drive_id.as_str(), cloud_item.item_id.as_str()])?;
    write_is_below_ignored_directory(conn, item)
}

/// The names of the `cloud_` columns, in the order [`cloud_values`] gives them.
fn cloud_columns() -> Vec<String> {
    let mut columns = vec!["cloud_parent_id".to_owned(), "cloud_name".to_owned(), "cloud_folded_name".to_owned()];
    columns.extend(CONTENT_COLUMNS.map(|column| format!("cloud_{column}")));
    columns.extend(["cloud_item_tag", "cloud_mime", "duplicate_number", "cloud_web_link_extension"].map(str::to_owned));
    columns
}

/// What the cloud has of `item` is `cloud` from now on, as the folder shows it
/// ([`shown_cloud_version`]), with what `facts` says beside it, this placement and this
/// target of a shortcut, and nothing else of the row is written. `seen_in_full_listing`: the
/// id of the full listing that says so, when one does; the row keeps what it has otherwise.
/// A name is kept as the cloud gave it and is not asked to be the name of a directory entry:
/// whether the folder can show the item is its placement.
pub(super) fn set_cloud_version(conn: &Connection, item: LocalItemId, cloud: &ItemVersion, facts: CloudVersionFacts<'_>, placement: Placement, seen_in_full_listing: Option<u64>) -> Result<(), TreeError> {
    let mut values = cloud_values(Some(cloud), facts, meta::name_rule(conn)?);
    let mut sets: Vec<String> = cloud_columns().iter().enumerate().map(|(n, column)| format!("{column} = ?{}", n + 1)).collect();
    values.extend(target_values(facts.shortcut_target));
    sets.push(format!("target_drive_id = ?{}", values.len() - 1));
    sets.push(format!("target_item_id = ?{}", values.len()));
    values.push(crate::model::encode_placement(placement).into());
    sets.push(format!("placement = ?{}", values.len()));
    values.push(seen_in_full_listing.map(|count| count as i64).into());
    sets.push(format!("seen_in_full_listing = COALESCE(?{}, seen_in_full_listing)", values.len()));
    values.push(item.as_i64().into());
    let sql = format!("UPDATE items SET {} WHERE local_item_id = ?{}", sets.join(", "), values.len());
    conn.prepare_cached(&sql)?.execute(rusqlite::params_from_iter(values))?;
    Ok(())
}

/// The cloud's version `cloud` of the item whose row was `before`, as the folder shows it, with
/// its number: the cloud's name under the number the row has while the cloud's directory and
/// name are the ones it was given for ([`keep_number`]), and as it is otherwise. The one rule
/// of every writer of a cloud name. Pure.
pub(super) fn shown_cloud_version(before: Option<&Item>, cloud: &ItemVersion, web_link_extension: Option<&str>) -> (ItemVersion, Option<u32>) {
    let Some(place) = &cloud.place else { return (cloud.clone(), None) };
    let place_before = before.and_then(|row| row.cloud.as_ref()).and_then(|cloud| cloud.place.as_ref());
    let shown_before = place_before.filter(|before| before.parent_local_item_id == place.parent_local_item_id).map(|before| before.name.as_os_str());
    let Some(number) = keep_number(shown_before, before.and_then(|row| row.duplicate_number), &place.name, web_link_extension) else { return (cloud.clone(), None) };
    let shown = ItemPlace { parent_local_item_id: place.parent_local_item_id, name: show_with_number(&place.name, web_link_extension, number) };
    (ItemVersion { place: Some(shown), content: cloud.content.clone() }, Some(number))
}

/// The cloud does not have `item` from now on: no version, no item tag, no MIME type, and the
/// placement of an item it does not have. Nothing else of the row is written; the pin of
/// its binding goes, as wherever a row loses its cloud version to a removal
/// ([`item_pins`](super::item_pins)).
pub(super) fn clear_cloud_version(conn: &Connection, item: LocalItemId) -> Result<(), TreeError> {
    forget_pins_of_rows(conn, "WHERE local_item_id = ?1", [item.as_i64()])?;
    conn.prepare_cached(&format!("{} WHERE local_item_id = ?1", clear_cloud_version_sql("")))?.execute([item.as_i64()])?;
    Ok(())
}

/// The item tag the cloud gave for `item` is `item_tag` from now on: the root's, which has no other
/// version there.
pub(super) fn set_cloud_item_tag(conn: &Connection, item: LocalItemId, item_tag: Option<&ItemTag>) -> Result<(), TreeError> {
    conn.prepare_cached("UPDATE items SET cloud_item_tag = ?2 WHERE local_item_id = ?1")?.execute(params![item.as_i64(), item_tag.map(ItemTag::as_str)])?;
    Ok(())
}

/// The id of the full listing that last listed `item`; 0 when none did, and for an id
/// with no row.
pub(super) fn find_seen_in_full_listing(conn: &Connection, item: LocalItemId) -> Result<u64, TreeError> {
    let count: Option<i64> = conn.prepare_cached("SELECT seen_in_full_listing FROM items WHERE local_item_id = ?1")?.query_row([item.as_i64()], |row| row.get(0)).optional()?;
    Ok(count.unwrap_or(0).max(0) as u64)
}

/// The full listing of this id listed `item`.
pub(super) fn set_seen_in_full_listing(conn: &Connection, item: LocalItemId, full_listing: u64) -> Result<(), TreeError> {
    conn.prepare_cached("UPDATE items SET seen_in_full_listing = ?2 WHERE local_item_id = ?1")?.execute(params![item.as_i64(), full_listing as i64])?;
    Ok(())
}

/// The items whose cloud place or content is not the synced one, by local item id: at
/// most `limit` of them, after the item `after` when one is given. Found by the index of
/// those rows, whatever the store holds beside them.
pub(super) fn list_changed_in_cloud(conn: &Connection, after: Option<LocalItemId>, limit: usize) -> Result<Vec<Item>, TreeError> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM items INDEXED BY items_changed_in_cloud WHERE {CHANGED_IN_CLOUD} AND local_item_id > ?1 ORDER BY local_item_id LIMIT ?2");
    let mut statement = conn.prepare_cached(&sql)?;
    let items = statement.query_map(params![after.map_or(0, LocalItemId::as_i64), limit as i64], item_from)?.collect::<Result<Vec<_>, _>>()?;
    Ok(items)
}

/// The unsent items that are not left here ([`left_here`]), in the order in which each
/// came to be unsent: at most `limit` of them, after the stamp `after` when one is given.
/// Found by the index of their stamps, which holds no row that is left here: none of those
/// is read to reach the others.
pub(super) fn list_unsent(conn: &Connection, after: Option<u64>, limit: usize) -> Result<Vec<Item>, TreeError> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM items INDEXED BY items_unsent WHERE unsent_since IS NOT NULL AND NOT {} AND unsent_since > ?1 ORDER BY unsent_since LIMIT ?2", left_here(""));
    let mut statement = conn.prepare_cached(&sql)?;
    let items = statement.query_map(params![after.map_or(0, |stamp| stamp as i64), limit as i64], item_from)?.collect::<Result<Vec<_>, _>>()?;
    Ok(items)
}

/// Every item the cloud has in `directory` and below it, as the rows say ([`BELOW_IN_CLOUD`]).
pub(super) fn list_below_in_cloud(conn: &Connection, directory: LocalItemId) -> Result<Vec<Item>, TreeError> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM items WHERE local_item_id IN ({BELOW_IN_CLOUD})");
    let mut statement = conn.prepare_cached(&sql)?;
    let items = statement.query_map([directory.as_i64()], item_from)?.collect::<Result<Vec<_>, _>>()?;
    Ok(items)
}

/// Of `items`, the items the cloud has below a shortcut that is one of them: what is in a
/// folder of another drive, which its owner keeps whatever is done to the shortcut.
pub(super) fn list_in_shared_folders(conn: &Connection, items: &[Item]) -> Result<HashSet<LocalItemId>, TreeError> {
    let mut below = HashSet::new();
    for shortcut in items.iter().filter(|item| item.shortcut_target.is_some()) {
        below.extend(list_below_in_cloud(conn, shortcut.local_item_id)?.into_iter().map(|row| row.local_item_id));
    }
    Ok(below)
}

/// SQL that takes the cloud version from the rows it is run for: no version, no item tag,
/// no MIME type, and the placement of an item the cloud does not have. Nothing else of a row
/// is written. `found_by`: how the statement finds its rows, the empty text or an
/// `INDEXED BY`, so that a statement an index cannot serve fails and reads no table whole.
fn clear_cloud_version_sql(found_by: &str) -> String {
    let sets = cloud_columns().iter().map(|column| format!("{column} = NULL")).collect::<Vec<_>>().join(", ");
    format!("UPDATE items {found_by} SET {sets}, target_drive_id = NULL, target_item_id = NULL, placement = '{PLACED}'")
}

/// The item ids of the cloud a query answers, one a row.
fn list_cloud_item_ids(conn: &Connection, sql: &str, values: &[i64]) -> Result<Vec<CloudItemId>, TreeError> {
    let mut statement = conn.prepare_cached(sql)?;
    let ids = statement.query_map(rusqlite::params_from_iter(values), |row| row.get::<_, String>(0).map(CloudItemId::new))?.collect::<Result<Vec<_>, _>>()?;
    Ok(ids)
}

/// SQL for "the local item ids of what the rows say the cloud has in the directory `?1` and
/// below it": found from the directory down by the index of places in the cloud, each item
/// once also when the rows of a listing that has not ended name each other in a circle.
const BELOW_IN_CLOUD: &str = "WITH RECURSIVE below(id) AS (
         SELECT local_item_id FROM items INDEXED BY items_cloud_place WHERE cloud_parent_id = ?1
         UNION
         SELECT child.local_item_id FROM below JOIN items child INDEXED BY items_cloud_place ON child.cloud_parent_id = below.id)
     SELECT id FROM below";

/// SQL for "what the rows say the cloud has in the directory `?1` and below it, as far as a
/// row stamped after the count `?2`": the walk of [`BELOW_IN_CLOUD`] that finds such a
/// row, says so of it (`is_left`) and does not go on from it: what is below a row left to
/// be read again is not asked of. To be followed by a `SELECT` from `below(id, is_left)`.
const BELOW_IN_CLOUD_AS_FAR_AS_LEFT: &str = "WITH RECURSIVE below(id, is_left) AS (
         SELECT local_item_id, confirmed_at_count > ?2 FROM items INDEXED BY items_cloud_place WHERE cloud_parent_id = ?1
         UNION
         SELECT child.local_item_id, child.confirmed_at_count > ?2 FROM below JOIN items child INDEXED BY items_cloud_place ON child.cloud_parent_id = below.id WHERE NOT below.is_left)";

/// The item ids of the cloud of the rows stamped after the count `left_after_count` that a
/// walk down from `directory` meets, by what the rows say the cloud has in it and below it:
/// the rows a removal of `directory` would have to pass. None when the removal can be
/// written whole.
pub(super) fn list_left_below_in_cloud(conn: &Connection, directory: LocalItemId, left_after_count: u64) -> Result<Vec<CloudItemId>, TreeError> {
    let sql = format!("SELECT cloud_item_id FROM items WHERE local_item_id IN ({BELOW_IN_CLOUD_AS_FAR_AS_LEFT} SELECT id FROM below WHERE is_left)");
    list_cloud_item_ids(conn, &sql, &[directory.as_i64(), left_after_count as i64])
}

/// What the rows say the cloud has in `directory` is in `other` from now on, under the names it
/// has: one statement, whatever is in it. What is below follows its directory.
pub(super) fn move_children_in_cloud(conn: &Connection, directory: LocalItemId, other: LocalItemId) -> Result<(), TreeError> {
    conn.prepare_cached("UPDATE items SET cloud_parent_id = ?2 WHERE cloud_parent_id = ?1")?.execute([directory.as_i64(), other.as_i64()])?;
    Ok(())
}

/// The placement of `item`, which the cloud has, is `placement` from now on; nothing else of the
/// row is written.
pub(super) fn set_placement(conn: &Connection, item: LocalItemId, placement: Placement) -> Result<(), TreeError> {
    conn.prepare_cached("UPDATE items SET placement = ?2 WHERE local_item_id = ?1 AND cloud_parent_id IS NOT NULL")?.execute(params![item.as_i64(), encode_placement(placement)])?;
    Ok(())
}

/// The folders inside shared folders that were shown at a shortcut of their own
/// ([`Item::is_shown_at_shortcut`]) and that no shortcut points to any more, by local item id.
pub(super) fn list_left_by_shortcuts(conn: &Connection) -> Result<Vec<LocalItemId>, TreeError> {
    let sql = format!(
        "SELECT local_item_id FROM items INDEXED BY items_not_placed WHERE {NOT_PLACED} AND placement = ?1
            AND NOT EXISTS (SELECT 1 FROM items shortcut INDEXED BY items_shortcut WHERE shortcut.target_drive_id = items.cloud_drive_id AND shortcut.target_item_id = items.cloud_item_id)
         ORDER BY local_item_id"
    );
    list_ids(conn, &sql)
}

/// The folders shown at a shortcut of their own ([`Item::is_shown_at_shortcut`]), and every
/// directory the cloud has above one.
pub(super) fn list_holding_shown_at_shortcut(conn: &Connection) -> Result<HashSet<LocalItemId>, TreeError> {
    let sql = format!(
        "WITH RECURSIVE above(id) AS (
            SELECT local_item_id FROM items INDEXED BY items_not_placed WHERE {NOT_PLACED} AND placement = ?1
            UNION SELECT items.cloud_parent_id FROM above JOIN items ON items.local_item_id = above.id WHERE items.cloud_parent_id IS NOT NULL
        ) SELECT id FROM above"
    );
    Ok(list_ids(conn, &sql)?.into_iter().collect())
}

/// The local item ids `sql` answers for the placement of a folder shown at a shortcut of its own.
fn list_ids(conn: &Connection, sql: &str) -> Result<Vec<LocalItemId>, TreeError> {
    let placement = encode_placement(Placement::Skipped(SkipReason::ShownAtShortcut));
    let ids = conn.prepare_cached(sql)?.query_map([placement], |row| row.get(0).map(LocalItemId::new))?.collect::<Result<Vec<_>, _>>()?;
    Ok(ids)
}

/// What the rows say the cloud has in `directory` and below it has no cloud version from
/// now on, all of it: one statement, whatever is below.
pub(super) fn clear_cloud_versions_below(conn: &Connection, directory: LocalItemId) -> Result<(), TreeError> {
    forget_pins_of_rows(conn, &format!("WHERE local_item_id IN ({BELOW_IN_CLOUD})"), [directory.as_i64()])?;
    conn.prepare_cached(&format!("{} WHERE local_item_id IN ({BELOW_IN_CLOUD})", clear_cloud_version_sql("")))?.execute([directory.as_i64()])?;
    Ok(())
}

/// The cloud confirmed the removal of `directory` to a step, as the confirmation of the count
/// `count`: all the rows say the cloud has in it and below it has no cloud version and
/// nothing agreed on from now on, and the stamp `count`, so that a page fetched before the
/// removal does not bring any of it back. One statement, whatever is below.
pub(super) fn confirm_removal_below(conn: &Connection, directory: LocalItemId, count: u64) -> Result<(), TreeError> {
    let synced = ["parent_id", "name", "size", "mtime", "mtime_nsec", "hash", "content_tag", "change_count"].map(|column| format!("synced_{column} = NULL")).join(", ");
    let sql = format!("{}, {synced}, confirmed_at_count = ?2 WHERE local_item_id IN ({BELOW_IN_CLOUD})", clear_cloud_version_sql(""));
    forget_pins_of_rows(conn, &format!("WHERE local_item_id IN ({BELOW_IN_CLOUD})"), [directory.as_i64()])?;
    conn.prepare_cached(&sql)?.execute([directory.as_i64(), count as i64])?;
    Ok(())
}

/// SQL for "the row has a place in the cloud, and the full listing of the id `?1` did not
/// list it": what the index `items_seen_in_full_listing` finds.
const UNSEEN_IN_FULL_LISTING: &str = "cloud_parent_id IS NOT NULL AND seen_in_full_listing < ?1";

/// SQL for "what the rows say the cloud has below a row that the full listing of the id
/// `?1` did not list and that was stamped after the count `?2`": below a row the listing's
/// end leaves to be read again, at any depth.
const BELOW_LEFT_UNSEEN: &str = "WITH RECURSIVE below(id) AS (
         SELECT child.local_item_id FROM items unseen INDEXED BY items_seen_in_full_listing JOIN items child INDEXED BY items_cloud_place ON child.cloud_parent_id = unseen.local_item_id
             WHERE unseen.cloud_parent_id IS NOT NULL AND unseen.seen_in_full_listing < ?1 AND unseen.confirmed_at_count > ?2
         UNION
         SELECT child.local_item_id FROM below JOIN items child INDEXED BY items_cloud_place ON child.cloud_parent_id = below.id)
     SELECT id FROM below";

/// SQL for "what the rows say the cloud has in the shortcut's row `?3` and below it, as far
/// as the rows of other shortcuts": the items its listing lists, each shortcut met among them
/// with them, and nothing that shortcut's own listing lists.
const BELOW_SHORTCUT: &str = "WITH RECURSIVE below(id) AS (
         SELECT local_item_id FROM items INDEXED BY items_cloud_place WHERE cloud_parent_id = ?3
         UNION
         SELECT child.local_item_id FROM below JOIN items parent ON parent.local_item_id = below.id JOIN items child INDEXED BY items_cloud_place ON child.cloud_parent_id = below.id
             WHERE parent.target_item_id IS NULL)
     SELECT id FROM below";

/// SQL for "what the rows say the cloud has below any shortcut's row": what the drive's own
/// listing does not list.
const BELOW_ANY_SHORTCUT: &str = "WITH RECURSIVE below(id) AS (
         SELECT child.local_item_id FROM items shortcut INDEXED BY items_shortcut JOIN items child INDEXED BY items_cloud_place ON child.cloud_parent_id = shortcut.local_item_id
             WHERE shortcut.target_item_id IS NOT NULL
         UNION
         SELECT child.local_item_id FROM below JOIN items child INDEXED BY items_cloud_place ON child.cloud_parent_id = below.id)
     SELECT id FROM below";

/// What the cloud has, by the rows, of what the listing of `root` lists
/// ([`crate::listing_root`]) that its full listing of the id `full_listing` did not list has no
/// cloud version from now on, but the rows stamped after the count `left_after_count` and all
/// the rows say is below one of those: they are left, and the item ids of the cloud of the
/// stamped ones answered. Two statements whatever was not seen, by the index of the listing
/// that saw a row. The drive's root takes what is below no shortcut, a row a walk up from
/// meets no directory of among it; a shortcut's root what is below its row, as far as the
/// rows of other shortcuts.
pub(super) fn clear_cloud_versions_unseen(conn: &Connection, root: ListingRoot, full_listing: u64, left_after_count: u64) -> Result<Vec<CloudItemId>, TreeError> {
    let (of_root, values) = match root {
        ListingRoot::Drive => (format!("local_item_id NOT IN ({BELOW_ANY_SHORTCUT})"), vec![full_listing as i64, left_after_count as i64]),
        ListingRoot::Shortcut(shortcut) => (format!("local_item_id IN ({BELOW_SHORTCUT})"), vec![full_listing as i64, left_after_count as i64, shortcut.as_i64()]),
    };
    let left = list_cloud_item_ids(conn, &format!("SELECT cloud_item_id FROM items INDEXED BY items_seen_in_full_listing WHERE {UNSEEN_IN_FULL_LISTING} AND confirmed_at_count > ?2 AND {of_root}"), &values)?;
    let unseen = format!("WHERE {UNSEEN_IN_FULL_LISTING} AND confirmed_at_count <= ?2 AND {of_root} AND local_item_id NOT IN ({BELOW_LEFT_UNSEEN})");
    forget_pins_of_rows(conn, &format!("INDEXED BY items_seen_in_full_listing {unseen}"), rusqlite::params_from_iter(&values))?;
    let sql = format!("{} {unseen}", clear_cloud_version_sql("INDEXED BY items_seen_in_full_listing"));
    conn.prepare_cached(&sql)?.execute(rusqlite::params_from_iter(&values))?;
    Ok(left)
}

/// The rows that are a binding and nothing else, that no row names as its parent on any
/// side, and that were not stamped after the count `left_after_count`, go. Found by the index of such rows.
/// A row that goes names no parent, so none of them holds another.
pub(super) fn delete_rows_of_binding_alone(conn: &Connection, left_after_count: u64) -> Result<(), TreeError> {
    let rows = format!(
        "INDEXED BY items_binding_alone WHERE {BINDING_ALONE} AND confirmed_at_count <= ?1
            AND NOT EXISTS (SELECT 1 FROM items child WHERE child.local_parent_id = items.local_item_id)
            AND NOT EXISTS (SELECT 1 FROM items child WHERE child.cloud_parent_id = items.local_item_id)
            AND NOT EXISTS (SELECT 1 FROM items child WHERE child.synced_parent_id = items.local_item_id)"
    );
    // A pin follows its binding, and the binding goes with its row.
    forget_pins_of_rows(conn, &rows, [left_after_count as i64])?;
    conn.prepare_cached(&format!("DELETE FROM items {rows}"))?.execute([left_after_count as i64])?;
    Ok(())
}

/// The root `item` is listed by ([`crate::listing_root`]'s rule), its rows read one by one up
/// from it: the drive's for an id with no row.
pub(super) fn find_listing_root(conn: &Connection, item: LocalItemId) -> Result<ListingRoot, TreeError> {
    let mut statement = conn.prepare_cached("SELECT target_item_id IS NOT NULL, COALESCE(cloud_parent_id, local_parent_id, synced_parent_id) FROM items WHERE local_item_id = ?1")?;
    let mut step = |id: LocalItemId| -> Result<Option<RootStep>, TreeError> {
        let found: Option<(bool, Option<i64>)> = statement.query_row([id.as_i64()], |row| Ok((row.get(0)?, row.get(1)?))).optional()?;
        Ok(found.map(|(is_shortcut, directory)| RootStep { is_shortcut, directory: directory.map(LocalItemId::new) }))
    };
    let Some(own) = step(item)? else { return Ok(ListingRoot::Drive) };
    walk_to_listing_root(own.directory, step)
}

/// The root of what is in `directory`: its own when it is a shortcut's row, else the one it is
/// in, by the walk of [`find_listing_root`] from the directory itself.
pub(super) fn find_listing_root_within(conn: &Connection, directory: LocalItemId) -> Result<ListingRoot, TreeError> {
    let mut statement = conn.prepare_cached("SELECT target_item_id IS NOT NULL, COALESCE(cloud_parent_id, local_parent_id, synced_parent_id) FROM items WHERE local_item_id = ?1")?;
    let step = |id: LocalItemId| -> Result<Option<RootStep>, TreeError> {
        let found: Option<(bool, Option<i64>)> = statement.query_row([id.as_i64()], |row| Ok((row.get(0)?, row.get(1)?))).optional()?;
        Ok(found.map(|(is_shortcut, directory)| RootStep { is_shortcut, directory: directory.map(LocalItemId::new) }))
    };
    walk_to_listing_root(Some(directory), step)
}

/// Every shortcut's row with its target, by local item id. Found by the index of such rows.
pub(super) fn list_shortcuts(conn: &Connection) -> Result<Vec<Shortcut>, TreeError> {
    let mut statement = conn.prepare_cached("SELECT local_item_id, target_drive_id, target_item_id FROM items INDEXED BY items_shortcut WHERE target_item_id IS NOT NULL ORDER BY local_item_id")?;
    let rows = statement.query_map([], |row| Ok((LocalItemId::new(row.get(0)?), row.get::<_, String>(1)?, row.get::<_, String>(2)?)))?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows.into_iter().filter_map(|(shortcut, drive, item)| Some(Shortcut { shortcut, target: CloudItemReference { drive_id: DriveId::new(drive)?, item_id: CloudItemId::new(item) } })).collect())
}

/// Whether the folder shows a shortcut below `directory`, at any depth: the directories above the
/// shortcuts shown, each read once.
pub(super) fn is_shortcut_shown_below(conn: &Connection, directory: LocalItemId) -> Result<bool, TreeError> {
    let sql = "WITH RECURSIVE above(id) AS (
            SELECT local_parent_id FROM items INDEXED BY items_shortcut WHERE target_item_id IS NOT NULL AND local_parent_id IS NOT NULL
            UNION SELECT items.local_parent_id FROM above JOIN items ON items.local_item_id = above.id WHERE items.local_parent_id IS NOT NULL
        ) SELECT EXISTS (SELECT 1 FROM above WHERE id = ?1)";
    Ok(conn.prepare_cached(sql)?.query_row([directory.as_i64()], |row| row.get(0))?)
}

/// Every row, by local item id.
pub(super) fn list_items(conn: &Connection) -> Result<Vec<Item>, TreeError> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM items ORDER BY local_item_id");
    let mut statement = conn.prepare_cached(&sql)?;
    let items = statement.query_map([], item_from)?.collect::<Result<Vec<_>, _>>()?;
    Ok(items)
}

/// The whole content of `item` is in the backing directory from now on, or is not.
pub(super) fn set_content_presence(conn: &Connection, item: LocalItemId, content_presence: ContentPresence) -> Result<(), TreeError> {
    conn.prepare_cached("UPDATE items SET content_presence = ?2 WHERE local_item_id = ?1")?.execute(params![item.as_i64(), content_presence.as_str()])?;
    Ok(())
}

/// How many rows have a local place: the items the folder shows, the root not among them.
pub(super) fn count_shown_items(conn: &Connection) -> Result<u64, TreeError> {
    let count: i64 = conn.prepare_cached("SELECT COUNT(*) FROM items INDEXED BY items_local_place WHERE local_parent_id IS NOT NULL")?.query_row([], |row| row.get(0))?;
    Ok(count.max(0) as u64)
}

/// Whether a pin holds for `item`: of the rows from `item` up, by the directories the
/// folder shows it in, the nearest whose item id of the cloud has a mark in `pins` has a
/// pin, and no exception. The way up is as long as every walk of the rows.
pub(super) fn find_is_pinned(conn: &Connection, item: LocalItemId) -> Result<bool, TreeError> {
    Ok(conn.prepare_cached(&is_pinned_sql())?.query_row([item.as_i64()], |row| row.get(0))?)
}

/// Whether a pin would hold for `item` with no mark of its own: [`find_is_pinned`] by
/// the directories above it alone. What a mark of the item is decided against
/// (`item_pins::decide_own_pin_mark`).
pub(super) fn find_is_pinned_above(conn: &Connection, item: LocalItemId) -> Result<bool, TreeError> {
    Ok(conn.prepare_cached(&nearest_pin_mark_sql(1))?.query_row([item.as_i64()], |row| row.get(0))?)
}

/// SQL for "does a pin hold for the item `?1`": [`nearest_pin_mark_sql`] from the item
/// itself.
pub(super) fn is_pinned_sql() -> String {
    nearest_pin_mark_sql(0)
}

/// SQL for "is the nearest mark at the item `?1` or above it a pin", where the item
/// itself is at depth 0 and only the rows from `least_depth` up are asked. The joins are
/// CROSS JOINs to keep their order: the few rows from the item up to the root, each row's
/// binding, its mark. Left to choose, SQLite reads every bound row of `items` and asks of
/// each whether it is above (measured on a folder of 30 000 items: 1.8 ms an answer
/// against 0.006 ms), and a file manager asks this of every file of a directory it shows.
fn nearest_pin_mark_sql(least_depth: u32) -> String {
    format!(
        "WITH RECURSIVE above(id, depth) AS (
             SELECT local_item_id, 0 FROM items WHERE local_item_id = ?1 AND local_parent_id IS NOT NULL
             UNION ALL
             SELECT items.local_parent_id, above.depth + 1 FROM above JOIN items ON items.local_item_id = above.id WHERE items.local_parent_id IS NOT NULL AND above.depth <= {})
         SELECT COALESCE((SELECT pins.is_kept FROM above CROSS JOIN items ON items.local_item_id = above.id CROSS JOIN pins ON pins.drive_id = items.cloud_drive_id AND pins.id = items.cloud_item_id
                          WHERE above.depth >= {least_depth} ORDER BY above.depth LIMIT 1), 0)",
        crate::MAX_CHAIN
    )
}

/// SQL for the rows a pin holds for, as `held(id)`: from each row the folder shows that
/// has a pin, down by what the folder shows in it, and not into a row that has an
/// exception.
const HELD_BY_PIN: &str = "WITH RECURSIVE held(id) AS (
             SELECT items.local_item_id FROM pins JOIN items ON items.cloud_drive_id = pins.drive_id AND items.cloud_item_id = pins.id WHERE pins.is_kept = 1 AND (items.local_parent_id IS NOT NULL OR items.local_item_id = 1)
             UNION
             SELECT child.local_item_id FROM held JOIN items child INDEXED BY items_local_place ON child.local_parent_id = held.id
                 WHERE NOT EXISTS (SELECT 1 FROM pins WHERE pins.drive_id = child.cloud_drive_id AND pins.id = child.cloud_item_id AND pins.is_kept = 0))";

/// SQL for "a file a pin holds for (`held`, [`HELD_BY_PIN`]) that agrees on everything and
/// whose content is not on disk": what is listed and what is counted are the same rows.
fn pinned_file_to_download() -> String {
    format!(
        "local_item_id IN (SELECT id FROM held)
             AND kind = 'file' AND content_presence = 'not-on-disk' AND local_parent_id IS NOT NULL AND cloud_parent_id IS NOT NULL
             AND unsent_since IS NULL AND NOT {CHANGED_IN_CLOUD}"
    )
}

/// [`ItemStore::list_pinned_files_to_download`](super::ItemStore::list_pinned_files_to_download):
/// from each pinned row the folder shows, down by what the folder shows in it.
pub(super) fn list_pinned_files_to_download(conn: &Connection, after: Option<LocalItemId>, limit: usize) -> Result<Vec<Item>, TreeError> {
    let sql = format!("{HELD_BY_PIN} SELECT {ITEM_COLUMNS} FROM items WHERE {} AND local_item_id > ?1 ORDER BY local_item_id LIMIT ?2", pinned_file_to_download());
    let mut statement = conn.prepare_cached(&sql)?;
    let items = statement.query_map(params![after.map_or(0, LocalItemId::as_i64), limit as i64], item_from)?.collect::<Result<Vec<_>, _>>()?;
    Ok(items)
}

/// [`ItemReader::count_pinned_files_to_download`](super::ItemReader::count_pinned_files_to_download):
/// how many rows [`list_pinned_files_to_download`] would list with no limit, and the sum of
/// the sizes of their contents; no row is read whole.
pub(super) fn count_pinned_files_to_download(conn: &Connection) -> Result<(u64, u64), TreeError> {
    let sql = format!("{HELD_BY_PIN} SELECT COUNT(*), COALESCE(SUM(cloud_size), 0) FROM items WHERE {}", pinned_file_to_download());
    let (count, bytes): (i64, i64) = conn.prepare_cached(&sql)?.query_row([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok((count.max(0) as u64, bytes.max(0) as u64))
}

/// [`ItemReader::sum_pinned_file_sizes`](super::ItemReader::sum_pinned_file_sizes): the
/// sizes the folder shows of the files a pin holds for (`held`, [`HELD_BY_PIN`]), summed;
/// no row is read whole.
pub(super) fn sum_pinned_file_sizes(conn: &Connection) -> Result<u64, TreeError> {
    let sql = format!("{HELD_BY_PIN} SELECT COALESCE(SUM(local_size), 0) FROM items WHERE local_item_id IN (SELECT id FROM held) AND kind = 'file'");
    let bytes: i64 = conn.prepare_cached(&sql)?.query_row([], |row| row.get(0))?;
    Ok(bytes.max(0) as u64)
}

/// SQL for "the folder shows the item, and its own placement says the folder cannot show
/// it". The index `items_shown_against_placement` holds these rows, and a query finds them
/// by it when it asks in these words.
pub(crate) const SHOWN_AGAINST_PLACEMENT: &str = "local_parent_id IS NOT NULL AND placement != 'placed'";

/// The items the folder shows whose own placement says it cannot: at most `limit` of them by
/// local item id, after the item `after` when one is given. Found by the index of such rows.
pub(super) fn list_shown_items_that_cannot_be_shown(conn: &Connection, after: Option<LocalItemId>, limit: usize) -> Result<Vec<Item>, TreeError> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM items INDEXED BY items_shown_against_placement WHERE {SHOWN_AGAINST_PLACEMENT} AND local_item_id > ?1 ORDER BY local_item_id LIMIT ?2");
    let mut statement = conn.prepare_cached(&sql)?;
    let items = statement.query_map(params![after.map_or(0, LocalItemId::as_i64), limit as i64], item_from)?.collect::<Result<Vec<_>, _>>()?;
    Ok(items)
}
