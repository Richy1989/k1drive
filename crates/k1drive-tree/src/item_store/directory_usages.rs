//! What is below each directory the folder shows, at any depth: the sums the window's Space
//! page is made of, counted in one pass over the rows.
//!
//! **State owned:** [`DirectoryUsages`], a directory's local item id to the bytes and files
//! below it, and the directories of the folders shared with the account, for one state of the store and one block size. The
//! connection that reads the space keeps the last one
//! ([`TreeStore::read_space_breakdown`](crate::TreeStore)); nothing of it is written to the
//! store.
//!
//! **Why a pass over every row.** A statement per directory asks the index as many times as
//! there are directories, and grouping a recursive statement costs more still; the rows read one
//! after another are the cheapest way to all the sums, and then no directory is counted again
//! until the store changes. Files are added to their directory and not kept.
//!
//! **Tested without the rest:**
// test: a_directory_has_what_is_below_it_at_any_depth_and_an_empty_one_nothing
// test: a_shortcut_and_every_directory_below_it_are_shared_and_the_one_it_is_in_is_not
// test: the_usages_are_of_one_state_of_the_store_and_one_block_size

use std::collections::{HashMap, HashSet};

use super::space_breakdown::{read_file_usage, SpaceUsage, COUNTED_COLUMNS};
use super::ItemReader;
use crate::cloud_file_system::CloudFileSystemId;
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
    /// The directories of the folders shared with the account, each shortcut's own among them.
    in_shared_folders: HashSet<LocalItemId>,
}

impl DirectoryUsages {
    /// What is below `directory` at any depth.
    pub(super) fn find(&self, directory: LocalItemId) -> SpaceUsage {
        self.by_directory.get(&directory).copied().unwrap_or_default()
    }

    /// What a file in `directory` that takes `usage` counts: on this device alone in a folder
    /// shared with the account, whose files are in their owner's storage.
    pub(super) fn count_in(&self, directory: LocalItemId, usage: SpaceUsage) -> SpaceUsage {
        if self.in_shared_folders.contains(&directory) { usage.clear_cloud_figures() } else { usage }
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
    /// rows, then [`sum_up`]. A directory is of a folder shared with the account by the cloud file
    /// system inside it.
    pub(super) fn read_directory_usages(&self, data_version: i64, block_size: u64) -> Result<DirectoryUsages, TreeError> {
        let mut own: HashMap<LocalItemId, SpaceUsage> = HashMap::new();
        let mut parents: HashMap<LocalItemId, LocalItemId> = HashMap::new();
        let mut in_shared_folders: HashSet<LocalItemId> = HashSet::new();
        // Through an index each row would be looked for by its key: the table is read as it lies.
        let mut statement = self.conn().prepare_cached(&format!(
            "SELECT local_item_id, local_parent_id, kind, cloud_file_system_id != ?1 OR local_item_id IN (SELECT shown_at_id FROM cloud_file_systems WHERE cloud_file_systems.cloud_file_system_id != ?1), {COUNTED_COLUMNS}
             FROM items NOT INDEXED WHERE local_parent_id IS NOT NULL"
        ))?;
        let mut rows = statement.query([CloudFileSystemId::OWN.as_i64()])?;
        while let Some(row) = rows.next()? {
            let parent = LocalItemId::new(row.get(1)?);
            match ItemKind::decode(&row.get::<_, String>(2)?) {
                ItemKind::File => own.entry(parent).or_default().add(read_file_usage(row, 4, block_size)?),
                ItemKind::Directory => {
                    let directory = LocalItemId::new(row.get(0)?);
                    parents.insert(directory, parent);
                    if row.get(3)? {
                        in_shared_folders.insert(directory);
                    }
                }
            }
        }
        for directory in &in_shared_folders {
            if let Some(usage) = own.get_mut(directory) {
                *usage = usage.clear_cloud_figures();
            }
        }
        Ok(DirectoryUsages { data_version, block_size, by_directory: sum_up(&own, &parents), in_shared_folders })
    }
}

#[cfg(test)]
mod tests;
