//! The removals made here in the shared folders that wait for the person's answer
//! (`docs/design/shared-folders.md` §3.11): which they are, and what the two answers write.
//!
//! **State owned:** none. A removal that waits is a row of `items` with no local version that
//! the cloud has and something was agreed on of; the answer *Delete* is a fact of the step
//! memory under that change's stamp ([`ItemMemory::is_removal_confirmed`](crate::ItemMemory));
//! the answer *Restore* is kept nowhere: what was agreed on of the item is forgotten, as
//! [`RowStep::ForgetSyncedVersion`](crate::RowStep::ForgetSyncedVersion) forgets it, and the
//! next plan shows an item the cloud has.
//!
//! Whether one waits is the plan's decision
//! ([`shared_removal`](crate::sync_plan::decide_shared_removal)), asked here of the item by
//! itself; and of none whose shortcut was removed here too: those wait for the shortcut. Nor of a
//! folder that is shown at a shortcut of its own, or of a directory that holds one: no removal of
//! it is sent (`sync_plan/removed_directory`), and nothing is asked.
//!
//! **Tested without the rest**, against a store in memory:
// test: the_removals_of_a_shared_folder_wait_for_an_answer_each_with_its_folder
// test: what_is_removed_in_the_accounts_own_drive_or_was_not_sent_yet_is_not_asked
// test: a_file_replaced_by_another_is_not_asked
// test: nothing_is_asked_once_the_shortcut_was_removed_here
// test: a_confirmed_removal_waits_no_more_and_one_made_again_is_asked_anew
// test: a_restored_removal_is_an_item_of_the_cloud_the_folder_does_not_show_yet
// test: an_answer_is_for_one_shared_folder
// test: a_notebook_removed_with_its_directory_is_asked_about_and_what_is_in_it_is_not

use std::collections::HashSet;

use rusqlite::{Connection, Transaction};

use super::item_reader::ItemReader;
use super::cloud_file_systems::read_cloud_file_systems;
use super::item_row::{find_item, item_from, left_here, list_children_with_folded_name, list_holding_shown_at_shortcut, ITEM_COLUMNS};
use super::step_commit::commit_forget_synced_version;
use super::ItemStore;
use crate::cloud_file_system::CloudFileSystemId;
use crate::model::{Item, LocalItemId};
use crate::step_memory::{confirm_removal, find_item_memory};
use crate::sync_plan::{decide_shared_removal, ItemVersions, SharedRemoval, SharedRemovalCase};
use crate::{meta, FoldedName, TreeError};

/// A removal made here that waits for the person's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemovalToConfirm {
    /// The shared folder the item is in.
    pub shared_folder: CloudFileSystemId,
    pub item: LocalItemId,
}

impl ItemReader<'_> {
    /// Every removal that waits for the person's answer, in the order they were made: the unsent
    /// removals of items of the shared folders, each with its step memory.
    pub fn list_removals_to_confirm(&self) -> Result<Vec<RemovalToConfirm>, TreeError> {
        Ok(list_removals_to_confirm(self.conn())?.into_iter().map(|item| RemovalToConfirm { shared_folder: item.cloud_file_system, item: item.local_item_id }).collect())
    }
}

impl ItemStore<'_> {
    /// The person's answer *Delete* for `shared_folder`: every removal in it
    /// that waits for an answer now is sent to the owner's drive from the next plan on. How
    /// many those are.
    pub fn confirm_removals(&mut self, shared_folder: CloudFileSystemId) -> Result<usize, TreeError> {
        self.write(|tx| {
            let removed = list_removals_of(tx, shared_folder)?;
            for item in &removed {
                // The row was read in this transaction: the removal is the one answered for.
                let _ = confirm_removal(tx, item.local_item_id)?;
            }
            Ok(removed.len())
        })
    }

    /// The person's answer *Restore* for `shared_folder`: every removal in it
    /// that waits for an answer now is taken back, and the next plans show the items again,
    /// as files that are in the cloud only. How many those are.
    pub fn restore_removed(&mut self, shared_folder: CloudFileSystemId) -> Result<usize, TreeError> {
        self.write(|tx| {
            let removed = list_removals_of(tx, shared_folder)?;
            for item in &removed {
                // The row was read in this transaction: the commit finds it as it is.
                let _ = commit_forget_synced_version(tx, &ItemVersions::of(item), true)?;
            }
            Ok(removed.len())
        })
    }
}

/// The removals that wait for an answer in `shared_folder`.
fn list_removals_of(tx: &Transaction<'_>, shared_folder: CloudFileSystemId) -> Result<Vec<Item>, TreeError> {
    Ok(list_removals_to_confirm(tx)?.into_iter().filter(|item| item.cloud_file_system == shared_folder).collect())
}

/// The rows of [`ItemReader::list_removals_to_confirm`]: none of a folder whose shortcut the
/// folder does not show.
fn list_removals_to_confirm(conn: &Connection) -> Result<Vec<Item>, TreeError> {
    let mut shown = HashSet::new();
    for shared in read_cloud_file_systems(conn)?.list_shared_folders() {
        if find_item(conn, shared.shown_at)?.is_some_and(|row| row.local.is_some()) {
            shown.insert(shared.id);
        }
    }
    if shown.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT {ITEM_COLUMNS} FROM items INDEXED BY items_unsent WHERE unsent_since IS NOT NULL AND NOT {} AND local_parent_id IS NULL AND synced_parent_id IS NOT NULL
            AND cloud_parent_id IS NOT NULL AND cloud_file_system_id != ?1 ORDER BY unsent_since",
        left_here("")
    );
    let removed = conn.prepare_cached(&sql)?.query_map([CloudFileSystemId::OWN.as_i64()], item_from)?.collect::<Result<Vec<Item>, _>>()?;
    let rule = meta::name_rule(conn)?;
    let holding_shown_at_shortcut = list_holding_shown_at_shortcut(conn)?;
    let mut waiting = Vec::new();
    for item in removed.into_iter().filter(|item| shown.contains(&item.cloud_file_system) && !holding_shown_at_shortcut.contains(&item.local_item_id)) {
        let Some(place) = item.synced_place.clone() else { continue };
        let shown_with_its_name = list_children_with_folded_name(conn, place.parent_local_item_id, &FoldedName::of(&place.name, rule))?;
        let is_confirmed = find_item_memory(conn, item.local_item_id)?.is_removal_confirmed;
        if decide_shared_removal(SharedRemovalCase::of_owners_item(&item, is_confirmed, shown_with_its_name.iter())) == SharedRemoval::WaitsForAnswer {
            waiting.push(item);
        }
    }
    Ok(waiting)
}

#[cfg(test)]
mod tests;
