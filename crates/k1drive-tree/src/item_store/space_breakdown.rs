//! What the space below a directory of the folder is made of, level by level
//! ([`SpaceBreakdown`]): what the window's Space page shows of a folder, read from the rows,
//! never by a walk of the folder (`docs/design/desktop.md` §4, "The Space page").
//!
//! **State owned:** none; the decision of what is too small to be shown (`SmallestEntry`) and
//! the readers. What is below each directory comes from its sums (`directory_usages`),
//! which the connection that reads the space keeps while the store does not change; the rows of
//! the directories shown are read at each question, for their names and their files.
//!
//! **What is counted.** Only what the folder shows. A file the cloud has counts its cloud size
//! and one file in the cloud. A file whose whole content is on disk counts one file on this
//! device, and its local size rounded up to the block of the backing directory's filesystem: its
//! size in whole blocks, not the blocks it has, which are fewer for a file with holes. So a file
//! made here and not uploaded counts on this device alone, and one that is not downloaded in the
//! cloud alone.
//! A directory counts what is below it at any depth. What is in a folder shared with the account
//! counts on this device alone: it is in its owner's storage (`docs/design/shared-folders.md` §3.8).
//!
//! **What is sent.** The directory's first level whole, since a table lists it; below it, down
//! to the levels asked, each item that is at least the share asked of the directory, in the
//! cloud or on this device. What is smaller is one entry of smaller items in its directory.
//!
//! **Tested without the rest:**
// test: a_directory_counts_what_is_below_it_at_any_depth_in_the_cloud_and_on_this_device
// test: only_the_levels_asked_are_entries_and_the_last_one_holds_what_is_below_it
// test: a_file_not_uploaded_counts_on_this_device_alone_and_one_not_downloaded_in_the_cloud_alone
// test: what_is_in_a_shared_folder_counts_on_this_device_alone
// test: below_the_first_level_what_is_too_small_on_both_sides_is_one_entry_of_its_directory
// test: an_item_big_on_this_device_alone_is_kept
// test: a_name_that_is_not_utf8_is_told_as_text_and_the_rest_is_counted
// test: what_is_too_small_is_so_in_the_cloud_and_on_this_device_both
// test: the_sums_are_kept_until_the_store_changes
// test: a_store_that_writes_on_the_same_connection_is_counted_at_each_question
// test: the_reading_of_the_space_and_the_other_reads_do_not_wait_for_each_other

use std::path::{Path, PathBuf};

use super::directory_usages::DirectoryUsages;
use super::ItemReader;
use crate::model::{ItemKind, LocalItemId, ON_DISK};
use crate::path_column::path_from;
use crate::{Store, TreeError, TreeStore, MAX_CHAIN};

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
    pub(super) fn add(&mut self, other: SpaceUsage) {
        self.cloud_bytes += other.cloud_bytes;
        self.device_bytes += other.device_bytes;
        self.cloud_files += other.cloud_files;
        self.device_files += other.device_files;
    }

    /// What of it is on this device, with nothing in the cloud.
    pub(super) fn clear_cloud_figures(self) -> SpaceUsage {
        SpaceUsage { cloud_bytes: 0, cloud_files: 0, ..self }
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

/// The columns a file's usage is read from ([`read_file_usage`]).
pub(super) const COUNTED_COLUMNS: &str = "cloud_size, content_presence, local_size";

/// What the file of `row` counts, whose [`COUNTED_COLUMNS`] begin at the column `first`, with its
/// content on disk in whole blocks of `block_size`.
pub(super) fn read_file_usage(row: &rusqlite::Row<'_>, first: usize, block_size: u64) -> rusqlite::Result<SpaceUsage> {
    let size = |at: usize| -> rusqlite::Result<Option<u64>> { Ok(row.get::<_, Option<i64>>(at)?.map(|size| size.max(0) as u64)) };
    let cloud_size = size(first)?;
    let is_on_disk = row.get_ref(first + 1)?.as_str()? == ON_DISK;
    let device_bytes = if is_on_disk { size(first + 2)?.unwrap_or(0).next_multiple_of(block_size) } else { 0 };
    Ok(SpaceUsage { cloud_bytes: cloud_size.unwrap_or(0), device_bytes, cloud_files: u64::from(cloud_size.is_some()), device_files: u64::from(is_on_disk) })
}

/// The least an item below the first level takes to be an entry of its own.
#[derive(Debug, Clone, Copy)]
struct SmallestEntry {
    cloud_bytes: u64,
    device_bytes: u64,
}

impl SmallestEntry {
    /// `share` of `whole`, what the directory asked takes.
    fn of(whole: SpaceUsage, share: f64) -> Self {
        let least = |bytes: u64| ((bytes as f64 * share).ceil() as u64).max(1);
        SmallestEntry { cloud_bytes: least(whole.cloud_bytes), device_bytes: least(whole.device_bytes) }
    }

    /// Whether an item of `usage` is an entry: it is big enough in the cloud or on this device.
    fn is_reached_by(self, usage: SpaceUsage) -> bool {
        usage.cloud_bytes >= self.cloud_bytes || usage.device_bytes >= self.device_bytes
    }
}

impl ItemReader<'_> {
    /// What the space below `directory` is made of, as `question` asks it: `usages` says what is
    /// below each directory, and the rows of the directories shown, a level at a time, what is in
    /// them. A directory with nothing below it, a file and an item that is not there have no
    /// entries and nothing counted.
    fn read_space_breakdown(&self, usages: &DirectoryUsages, directory: LocalItemId, question: SpaceQuestion) -> Result<SpaceBreakdown, TreeError> {
        let usage = usages.find(directory);
        let smallest = SmallestEntry::of(usage, question.smallest_share);
        let mut children = self.conn().prepare_cached(&format!("SELECT local_item_id, kind, local_name, {COUNTED_COLUMNS} FROM items WHERE local_parent_id = ?1"))?;
        let mut entries = Vec::new();
        // The directories whose rows are entries of the level, each with its own entry.
        let mut directories = vec![(directory, None)];
        for level in 1..=question.levels.clamp(1, MAX_CHAIN as u32) {
            for (directory, parent) in std::mem::take(&mut directories) {
                let (mut items, mut smaller) = (0, SpaceUsage::default());
                let mut rows = children.query([directory.as_i64()])?;
                while let Some(row) = rows.next()? {
                    let item = LocalItemId::new(row.get(0)?);
                    let (kind, usage) = match ItemKind::decode(&row.get::<_, String>(1)?) {
                        ItemKind::File => (SpaceEntryKind::File, usages.count_in(directory, read_file_usage(row, 3, usages.block_size())?)),
                        ItemKind::Directory => (SpaceEntryKind::Directory, usages.find(item)),
                    };
                    if level > 1 && !smallest.is_reached_by(usage) {
                        items += 1;
                        smaller.add(usage);
                        continue;
                    }
                    if kind == SpaceEntryKind::Directory {
                        directories.push((item, Some(entries.len())));
                    }
                    entries.push(SpaceEntry { parent, name: path_from(row.get_ref(2)?).to_string_lossy().into_owned(), kind, usage });
                }
                if items > 0 {
                    entries.push(SpaceEntry { parent, name: String::new(), kind: SpaceEntryKind::SmallerItems { items }, usage: smaller });
                }
            }
            if directories.is_empty() {
                break;
            }
        }
        Ok(SpaceBreakdown { usage, entries })
    }
}

impl TreeStore {
    /// [`Store::read_space_breakdown`] on this connection, in one read transaction. The sums of
    /// the directories are counted when the store changed since the last question, and kept for
    /// the next: only by a connection that reads alone, whose [`data_version`](Self::data_version)
    /// changes with every commit. One that writes is not told of its own.
    fn read_space_breakdown(&mut self, path: &Path, question: SpaceQuestion) -> Result<Option<SpaceBreakdown>, TreeError> {
        let block_size = question.block_size.max(1);
        let kept = self.directory_usages.take();
        let (usages, breakdown) = self.read_items(|reader| {
            // The transaction's first read: the number is of the state all the others read.
            let data_version = self.data_version()?;
            let usages = match kept.filter(|kept| kept.is_counted_in(data_version, block_size)) {
                Some(kept) => kept,
                None => reader.read_directory_usages(data_version, block_size)?,
            };
            let item = reader.find_item_by_path(path)?;
            let breakdown = item.map(|item| reader.read_space_breakdown(&usages, item.local_item_id, question)).transpose()?;
            Ok((usages, breakdown))
        })?;
        self.directory_usages = self.conn.is_readonly(rusqlite::MAIN_DB)?.then_some(usages);
        Ok(breakdown)
    }
}

impl Store {
    /// What the space below the item the folder shows at `path`, relative to the root, is made
    /// of; `None` for a name the folder does not show. The first question and the first after a
    /// change of the store go over every row, so it is read on a read-only connection of its own:
    /// the plan's reads and the bus's other questions do not wait for it.
    pub async fn read_space_breakdown(&self, path: PathBuf, question: SpaceQuestion) -> Result<Option<SpaceBreakdown>, TreeError> {
        self.call_space_reading_connection(move |store: &mut TreeStore| store.read_space_breakdown(&path, question)).await
    }
}

#[cfg(test)]
mod tests;
