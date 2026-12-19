//! What the space below a directory of the folder is made of, level by level
//! ([`SpaceBreakdown`]): what the window's Space page shows of a folder, read from the rows in
//! one statement, never by a walk of the folder (`docs/design/desktop.md` §4, "The Space page").
//!
//! **State owned:** none; one reader of the rows ([`ItemReader::read_space_breakdown`]) and the
//! decision of what of its answer is too small to be shown (`break_down`).
//!
//! **What is counted.** Only what the folder shows. A file the cloud has counts its cloud size
//! and one file in the cloud. A file whose whole content is on disk counts one file on this
//! device, and its local size rounded up to the block of the backing directory's filesystem: its
//! size in whole blocks, not the blocks it has, which are fewer for a file with holes. So a file
//! made here and not uploaded counts on this device alone, and one that is not downloaded in the
//! cloud alone.
//! A directory counts what is below it at any depth.
//!
//! **What is sent.** The directory's first level whole, since a table lists it; below it, down
//! to the levels asked, each item that is at least the share asked of the directory, in the
//! cloud or on this device. What is smaller is one entry of smaller items in its directory.
//!
//! **Tested without the rest:**
// test: a_directory_counts_what_is_below_it_at_any_depth_in_the_cloud_and_on_this_device
// test: only_the_levels_asked_are_entries_and_the_last_one_holds_what_is_below_it
// test: a_file_not_uploaded_counts_on_this_device_alone_and_one_not_downloaded_in_the_cloud_alone
// test: below_the_first_level_what_is_too_small_on_both_sides_is_one_entry_of_its_directory
// test: an_item_big_on_this_device_alone_is_kept
// test: a_name_that_is_not_utf8_is_told_as_text_and_the_rest_is_counted

use rusqlite::params;

use super::ItemReader;
use crate::model::{ItemKind, LocalItemId, ON_DISK};
use crate::path_column::path_from;
use crate::{TreeError, MAX_CHAIN};

/// The space an item takes, or what is below a directory: bytes and files, in the cloud and
/// on this device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpaceUsage {
    pub cloud_bytes: u64,
    /// What the files whose content is on disk take on the backing directory's filesystem.
    pub device_bytes: u64,
    pub cloud_files: u64,
    pub device_files: u64,
}

impl SpaceUsage {
    fn add(&mut self, other: SpaceUsage) {
        self.cloud_bytes += other.cloud_bytes;
        self.device_bytes += other.device_bytes;
        self.cloud_files += other.cloud_files;
        self.device_files += other.device_files;
    }
}

/// What an entry of a breakdown is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceEntryKind {
    File,
    Directory,
    /// The items of a directory too small to be shown one by one: how many there are.
    SmallerItems { items: u64 },
}

/// One entry of a [`SpaceBreakdown`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceEntry {
    /// The entry it is in: its place among the entries, always before it; `None` for the
    /// directory asked.
    pub parent: Option<usize>,
    /// Its name, to be shown: what is not UTF-8 in it is replaced. Empty for smaller items.
    pub name: String,
    pub kind: SpaceEntryKind,
    pub usage: SpaceUsage,
}

/// What the space below a directory is made of: its usage, and its entries, each after the
/// entry it is in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpaceBreakdown {
    pub usage: SpaceUsage,
    pub entries: Vec<SpaceEntry>,
}

/// What a breakdown is asked with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpaceQuestion {
    /// How many levels below the directory are entries; the last one holds what is below it.
    pub levels: u32,
    /// Below the first level, the least an item is of the directory, in the cloud or on this
    /// device, to be an entry of its own.
    pub smallest_share: f64,
    /// The block of the backing directory's filesystem, in bytes, which a file on disk takes a
    /// whole number of.
    pub block_size: u64,
}

/// One item of the levels asked, as the statement reads it, with what is below it when it is on
/// the last of them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SpaceRow {
    item: i64,
    parent: i64,
    level: u32,
    kind: ItemKind,
    name: String,
    usage: SpaceUsage,
}

/// SQL for what the row `row` (`i.` or the empty text) counts, as the four columns
/// `cloud_bytes, device_bytes, cloud_file, device_file`; the block size is `?4`.
fn counted(row: &str) -> String {
    let file = ItemKind::File.as_str();
    format!(
        "CASE WHEN {row}kind = '{file}' AND {row}cloud_size IS NOT NULL THEN {row}cloud_size ELSE 0 END,
         CASE WHEN {row}kind = '{file}' AND {row}content_presence = '{ON_DISK}' THEN (coalesce({row}local_size, 0) + ?4 - 1) / ?4 * ?4 ELSE 0 END,
         ({row}kind = '{file}' AND {row}cloud_size IS NOT NULL),
         ({row}kind = '{file}' AND {row}content_presence = '{ON_DISK}')"
    )
}

/// The statement: every item below `?1`, with `top`, the item of the levels asked (`?2`) it is
/// counted in, itself down to the last of them; then one row for each of those, its own columns
/// and the sums of what is counted in it, parents first.
fn statement() -> String {
    let directory = ItemKind::Directory.as_str();
    format!(
        "WITH RECURSIVE below(id, parent, level, top, kind, name, cloud_bytes, device_bytes, cloud_file, device_file) AS (
             SELECT local_item_id, local_parent_id, 1, local_item_id, kind, local_name, {first}
               FROM items WHERE local_parent_id = ?1
             UNION ALL
             SELECT i.local_item_id, i.local_parent_id, b.level + 1, CASE WHEN b.level < ?2 THEN i.local_item_id ELSE b.top END,
                    i.kind, i.local_name, {deeper}
               FROM below b JOIN items i ON i.local_parent_id = b.id
              WHERE b.kind = '{directory}' AND b.level < ?3)
         SELECT top, max(CASE WHEN id = top THEN parent END), max(CASE WHEN id = top THEN level END),
                max(CASE WHEN id = top THEN kind END), max(CASE WHEN id = top THEN name END),
                sum(cloud_bytes), sum(device_bytes), sum(cloud_file), sum(device_file)
           FROM below GROUP BY top ORDER BY 3, 1",
        first = counted(""),
        deeper = counted("i."),
    )
}

impl ItemReader<'_> {
    /// What the space below `directory` is made of, as `question` asks it: one statement over
    /// the rows, then [`break_down`]. A directory with nothing below it, a file and an item that
    /// is not there have no entries and nothing counted.
    pub fn read_space_breakdown(&self, directory: LocalItemId, question: SpaceQuestion) -> Result<SpaceBreakdown, TreeError> {
        let levels = question.levels.max(1);
        let mut statement = self.conn().prepare_cached(&statement())?;
        let read = statement.query_map(params![directory.as_i64(), levels, MAX_CHAIN as i64, question.block_size.max(1) as i64], |row| {
            let number = |at: usize| -> rusqlite::Result<u64> { Ok(row.get::<_, Option<i64>>(at)?.unwrap_or(0).max(0) as u64) };
            Ok(SpaceRow {
                item: row.get(0)?,
                parent: row.get(1)?,
                level: row.get(2)?,
                kind: ItemKind::decode(&row.get::<_, String>(3)?),
                name: path_from(row.get_ref(4)?).to_string_lossy().into_owned(),
                usage: SpaceUsage { cloud_bytes: number(5)?, device_bytes: number(6)?, cloud_files: number(7)?, device_files: number(8)? },
            })
        })?;
        let rows = read.collect::<Result<Vec<_>, _>>()?;
        Ok(break_down(rows, directory.as_i64(), question.smallest_share))
    }
}

/// The breakdown of `directory` out of `rows`, parents first: each directory's usage is what is
/// counted in it and below it; below the first level, an item smaller than `smallest_share` of
/// the whole in the cloud and on this device both goes into its directory's smaller items, with
/// whatever is below it.
fn break_down(rows: Vec<SpaceRow>, directory: i64, smallest_share: f64) -> SpaceBreakdown {
    let place_of: std::collections::HashMap<i64, usize> = rows.iter().enumerate().map(|(at, row)| (row.item, at)).collect();
    let parents: Vec<Option<usize>> = rows.iter().map(|row| (row.parent != directory).then(|| place_of.get(&row.parent).copied()).flatten()).collect();
    let mut usages: Vec<SpaceUsage> = rows.iter().map(|row| row.usage).collect();
    for at in (0..rows.len()).rev() {
        if let Some(parent) = parents[at] {
            let usage = usages[at];
            usages[parent].add(usage);
        }
    }
    let mut whole = SpaceUsage::default();
    for (at, row) in rows.iter().enumerate() {
        if row.level == 1 {
            whole.add(usages[at]);
        }
    }

    let least = |bytes: u64| (bytes as f64 * smallest_share).ceil() as u64;
    let (least_cloud, least_device) = (least(whole.cloud_bytes), least(whole.device_bytes));
    let is_seen = |usage: &SpaceUsage| (usage.cloud_bytes > 0 && usage.cloud_bytes >= least_cloud) || (usage.device_bytes > 0 && usage.device_bytes >= least_device);

    let mut new_place: Vec<Option<usize>> = vec![None; rows.len()];
    let mut entries = Vec::new();
    // The smaller items of a kept entry (or of the directory asked, `None`), by that entry.
    let mut smaller: Vec<(Option<usize>, u64, SpaceUsage)> = Vec::new();
    let mut smaller_of: std::collections::HashMap<Option<usize>, usize> = std::collections::HashMap::new();
    for (at, row) in rows.into_iter().enumerate() {
        let parent = match parents[at] {
            None => None,
            Some(parent) => match new_place[parent] {
                Some(kept) => Some(kept),
                // Its directory went into smaller items, and it with it.
                None => continue,
            },
        };
        if row.level > 1 && !is_seen(&usages[at]) {
            let place = *smaller_of.entry(parent).or_insert_with(|| {
                smaller.push((parent, 0, SpaceUsage::default()));
                smaller.len() - 1
            });
            let (_, items, usage) = &mut smaller[place];
            *items += 1;
            usage.add(usages[at]);
            continue;
        }
        new_place[at] = Some(entries.len());
        let kind = match row.kind {
            ItemKind::File => SpaceEntryKind::File,
            ItemKind::Directory => SpaceEntryKind::Directory,
        };
        entries.push(SpaceEntry { parent, name: row.name, kind, usage: usages[at] });
    }
    for (parent, items, usage) in smaller {
        entries.push(SpaceEntry { parent, name: String::new(), kind: SpaceEntryKind::SmallerItems { items }, usage });
    }
    SpaceBreakdown { usage: whole, entries }
}

#[cfg(test)]
mod tests;
