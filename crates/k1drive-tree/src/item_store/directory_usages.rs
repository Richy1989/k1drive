//! What is below each directory the folder shows, at any depth: the sums the window's Space
//! page is made of, counted in one pass over the rows.
//!
//! **State owned:** [`DirectoryUsages`], a directory's local item id to the bytes and files
//! below it, for one state of the store and one block size. The connection that reads the
//! space keeps the last one ([`TreeStore::read_space_breakdown`](crate::TreeStore)); nothing of
//! it is written to the store.
//!
//! **Why a pass over every row.** A statement per directory asks the index as many times as
//! there are directories, and grouping a recursive statement costs more still; the rows read one
//! after another are the cheapest way to all the sums, and then no directory is counted again
//! until the store changes. Files are added to their directory and not kept.
//!
//! **Tested without the rest:**
// test: a_directory_has_what_is_below_it_at_any_depth_and_an_empty_one_nothing
// test: the_usages_are_of_one_state_of_the_store_and_one_block_size

use std::collections::HashMap;

use super::space_breakdown::{read_file_usage, SpaceUsage, COUNTED_COLUMNS};
use super::ItemReader;
use crate::model::{ItemKind, LocalItemId};
use crate::{TreeError, MAX_CHAIN};

/// The space below each directory the folder shows, in one state of the store.
#[derive(Debug)]
pub(crate) struct DirectoryUsages {
    /// The state they were counted in, by the number its connection gives it
    /// ([`TreeStore::data_version`](crate::TreeStore::data_version)).
    data_version: i64,
    /// The block a file on disk was counted in.
    block_size: u64,
    /// A directory with no file below it has no entry.
    by_directory: HashMap<LocalItemId, SpaceUsage>,
}

impl DirectoryUsages {
    /// What is below `directory` at any depth.
    pub(super) fn find(&self, directory: LocalItemId) -> SpaceUsage {
        self.by_directory.get(&directory).copied().unwrap_or_default()
    }

    /// The block a file on disk is counted in.
    pub(super) fn block_size(&self) -> u64 {
        self.block_size
    }

    /// Whether they are what would be counted now, in the state `data_version` of the store, in
    /// blocks of `block_size`.
    pub(super) fn is_counted_in(&self, data_version: i64, block_size: u64) -> bool {
        self.data_version == data_version && self.block_size == block_size
    }

    /// Adds `usage` to what is below `directory`, as no store says: a test tells by it that the
    /// kept usages answered.
    #[cfg(test)]
    pub(super) fn add_below(&mut self, directory: LocalItemId, usage: SpaceUsage) {
        self.by_directory.entry(directory).or_default().add(usage);
    }
}

/// What is below each directory at any depth, out of what its own files take (`own`) and the
/// directory each is in (`parents`). Pure.
fn sum_up(own: &HashMap<LocalItemId, SpaceUsage>, parents: &HashMap<LocalItemId, LocalItemId>) -> HashMap<LocalItemId, SpaceUsage> {
    let mut below: HashMap<LocalItemId, SpaceUsage> = HashMap::new();
    for (directory, usage) in own {
        let mut at = Some(directory);
        for _ in 0..MAX_CHAIN {
            let Some(directory) = at else { break };
            below.entry(*directory).or_default().add(*usage);
            at = parents.get(directory);
        }
    }
    below
}

impl ItemReader<'_> {
    /// The usages of every directory in the state `data_version`, which is this read
    /// transaction's, with files on disk counted in blocks of `block_size`: one pass over the
    /// rows, then [`sum_up`].
    pub(super) fn read_directory_usages(&self, data_version: i64, block_size: u64) -> Result<DirectoryUsages, TreeError> {
        let mut own: HashMap<LocalItemId, SpaceUsage> = HashMap::new();
        let mut parents: HashMap<LocalItemId, LocalItemId> = HashMap::new();
        // Through an index each row would be looked for by its key: the table is read as it lies.
        let mut statement = self.conn().prepare_cached(&format!("SELECT local_item_id, local_parent_id, kind, {COUNTED_COLUMNS} FROM items NOT INDEXED WHERE local_parent_id IS NOT NULL"))?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let parent = LocalItemId::new(row.get(1)?);
            match ItemKind::decode(&row.get::<_, String>(2)?) {
                ItemKind::File => own.entry(parent).or_default().add(read_file_usage(row, 3, block_size)?),
                ItemKind::Directory => {
                    parents.insert(LocalItemId::new(row.get(0)?), parent);
                }
            }
        }
        Ok(DirectoryUsages { data_version, block_size, by_directory: sum_up(&own, &parents) })
    }
}

#[cfg(test)]
mod tests;
