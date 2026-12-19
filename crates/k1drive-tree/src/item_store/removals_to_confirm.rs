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
// test: the_removals_of_a_shared_folder_wait_for_an_answer_each_with_its_shortcut
// test: what_is_removed_in_the_accounts_own_drive_or_was_not_sent_yet_is_not_asked
// test: a_file_replaced_by_another_is_not_asked
// test: nothing_is_asked_once_the_shortcut_was_removed_here
// test: a_confirmed_removal_waits_no_more_and_one_made_again_is_asked_anew
// test: a_restored_removal_is_an_item_of_the_cloud_the_folder_does_not_show_yet
// test: an_answer_is_for_one_shared_folder

use std::collections::HashMap;

use rusqlite::{Connection, Transaction};

use super::item_reader::ItemReader;
use super::item_row::{find_item, find_listing_root_within, item_from, left_here, list_children_with_folded_name, list_holding_shown_at_shortcut, ITEM_COLUMNS};
use super::step_commit::commit_forget_synced_version;
use super::ItemStore;
use crate::listing_root::{directory_of, ListingRoot};
use crate::model::{Item, LocalItemId};
use crate::step_memory::{confirm_removal, find_item_memory};
use crate::sync_plan::{decide_shared_removal, ItemVersions, SharedRemoval, SharedRemovalCase};
use crate::{meta, FoldedName, TreeError};

/// A removal made here that waits for the person's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemovalToConfirm {
    /// The row of the shortcut of the shared folder the item is in.
    pub shortcut: LocalItemId,
    pub item: LocalItemId,
}

impl ItemReader<'_> {
    /// Every removal that waits for the person's answer, in the order they were made. A walk
    /// over the unsent removals of items of the drives the shortcuts point to, each with its
    /// step memory and its way up to the shortcut, a directory's once.
    pub fn list_removals_to_confirm(&self) -> Result<Vec<RemovalToConfirm>, TreeError> {
        Ok(list_removals_to_confirm(self.conn())?.into_iter().map(|(shortcut, item)| RemovalToConfirm { shortcut, item: item.local_item_id }).collect())
    }
}

impl ItemStore<'_> {
    /// The person's answer *Delete* for the shared folder of `shortcut`: every removal in it
    /// that waits for an answer now is sent to the owner's drive from the next plan on. How
    /// many those are.
    pub fn confirm_removals(&mut self, shortcut: LocalItemId) -> Result<usize, TreeError> {
        self.write(|tx| {
            let removed = list_removals_of(tx, shortcut)?;
            for item in &removed {
                // The row was read in this transaction: the removal is the one answered for.
                let _ = confirm_removal(tx, item.local_item_id)?;
            }
            Ok(removed.len())
        })
    }

    /// The person's answer *Restore* for the shared folder of `shortcut`: every removal in it
    /// that waits for an answer now is taken back, and the next plans show the items again,
    /// as files that are in the cloud only. How many those are.
    pub fn restore_removed(&mut self, shortcut: LocalItemId) -> Result<usize, TreeError> {
        self.write(|tx| {
            let removed = list_removals_of(tx, shortcut)?;
            for item in &removed {
                // The row was read in this transaction: the commit finds it as it is.
                let _ = commit_forget_synced_version(tx, &ItemVersions::of(item), true)?;
            }
            Ok(removed.len())
        })
    }
}

/// The removals that wait for an answer in the shared folder of `shortcut`.
fn list_removals_of(tx: &Transaction<'_>, shortcut: LocalItemId) -> Result<Vec<Item>, TreeError> {
    Ok(list_removals_to_confirm(tx)?.into_iter().filter(|(of, _)| *of == shortcut).map(|(_, item)| item).collect())
}

/// [`ItemReader::list_removals_to_confirm`], each with its row.
fn list_removals_to_confirm(conn: &Connection) -> Result<Vec<(LocalItemId, Item)>, TreeError> {
    let sql = format!(
        "SELECT {ITEM_COLUMNS} FROM items INDEXED BY items_unsent WHERE unsent_since IS NOT NULL AND NOT {} AND local_parent_id IS NULL AND synced_parent_id IS NOT NULL
            AND cloud_parent_id IS NOT NULL AND cloud_drive_id IN (SELECT target_drive_id FROM items INDEXED BY items_shortcut WHERE target_item_id IS NOT NULL) ORDER BY unsent_since",
        left_here("")
    );
    let removed = conn.prepare_cached(&sql)?.query_map([], item_from)?.collect::<Result<Vec<Item>, _>>()?;
    let rule = meta::name_rule(conn)?;
    let holding_shown_at_shortcut = list_holding_shown_at_shortcut(conn)?;
    let mut shortcut_of: HashMap<LocalItemId, Option<LocalItemId>> = HashMap::new();
    let mut waiting = Vec::new();
    for item in removed.into_iter().filter(|item| !holding_shown_at_shortcut.contains(&item.local_item_id)) {
        let (Some(directory), Some(place)) = (directory_of(&item), item.synced_place.clone()) else { continue };
        let shortcut = match shortcut_of.get(&directory) {
            Some(shortcut) => *shortcut,
            None => {
                let shortcut = find_shown_shortcut(conn, directory)?;
                shortcut_of.insert(directory, shortcut);
                shortcut
            }
        };
        let Some(shortcut) = shortcut else { continue };
        let shown_with_its_name = list_children_with_folded_name(conn, place.parent_local_item_id, &FoldedName::of(&place.name, rule))?;
        let is_confirmed = find_item_memory(conn, item.local_item_id)?.is_removal_confirmed;
        if decide_shared_removal(SharedRemovalCase::of_owners_item(&item, is_confirmed, shown_with_its_name.iter())) == SharedRemoval::WaitsForAnswer {
            waiting.push((shortcut, item));
        }
    }
    Ok(waiting)
}

/// The shortcut whose shared folder `directory` is or is in, when the folder shows the
/// shortcut's directory.
fn find_shown_shortcut(conn: &Connection, directory: LocalItemId) -> Result<Option<LocalItemId>, TreeError> {
    match find_listing_root_within(conn, directory)? {
        ListingRoot::Drive => Ok(None),
        ListingRoot::Shortcut(shortcut) => Ok(find_item(conn, shortcut)?.filter(|row| row.local.is_some()).map(|_| shortcut)),
    }
}

#[cfg(test)]
mod tests;
