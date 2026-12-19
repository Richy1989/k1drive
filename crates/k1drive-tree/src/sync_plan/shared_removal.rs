//! Whether a removal made here of an item of a shared folder is sent to its owner's drive, or
//! waits for the person to say so (`docs/design/shared-folders.md` §3.11): the owner's item is
//! deleted for everyone, and a program that moves a folder out removes what it copied file by
//! file before it removes the shortcut. No time ends the wait: the answer does, or the removal
//! of the shortcut's directory, behind which everything below waits
//! (`sync_plan/removed_directory`).
//!
//! **State owned:** none: the case is made of the rows and of what the steps remember.
//!
//! **Tested without the rest**, a test per case:
// test: a_removal_in_the_accounts_own_drive_is_sent
// test: a_removal_of_the_owners_item_waits_until_it_is_confirmed
// test: a_file_replaced_by_another_file_is_removed_without_asking
// test: a_directory_waits_while_anything_removed_with_it_is_not_confirmed
// test: a_file_is_replaced_by_a_file_shown_under_its_name_and_by_nothing_else

use crate::model::{Item, ItemKind};

/// A removal made here, as its sending is decided.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SharedRemovalCase {
    /// The item is listed by a shortcut's root: it is in the drive of the folder's owner. False
    /// for a shortcut's own row, which is the account's.
    pub(crate) is_in_shared_folder: bool,
    /// The person said that this removal is sent
    /// ([`ItemMemory::is_removal_confirmed`](crate::ItemMemory::is_removal_confirmed)).
    pub(crate) is_confirmed: bool,
    /// Another file has the removed file's place here ([`is_file_replaced`]).
    pub(crate) is_replaced: bool,
    /// Of a directory: something removed here with it waits for the answer by itself.
    pub(crate) has_unconfirmed_below: bool,
}

/// What becomes of a removal made here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SharedRemoval {
    /// Sent, as far as this rule goes.
    IsSent,
    /// It waits for the person's answer.
    WaitsForAnswer,
}

/// What becomes of the removal of `case`. The first that holds:
///
/// - an item of the account's own drive: sent;
/// - a directory with something removed with it that waits for the answer: it waits too. Its
///   removal would take that item, which the owner may have moved into it since the answer;
/// - confirmed, or a file replaced by another: sent. Whoever saves a file over another meant
///   the other to go, and the new one could not have the name in the cloud before it;
/// - otherwise it waits for the answer.
pub(crate) fn decide_shared_removal(case: SharedRemovalCase) -> SharedRemoval {
    match case {
        SharedRemovalCase { is_in_shared_folder: false, .. } => SharedRemoval::IsSent,
        SharedRemovalCase { has_unconfirmed_below: true, .. } => SharedRemoval::WaitsForAnswer,
        SharedRemovalCase { is_confirmed: true, .. } | SharedRemovalCase { is_replaced: true, .. } => SharedRemoval::IsSent,
        SharedRemovalCase { .. } => SharedRemoval::WaitsForAnswer,
    }
}

/// Whether `item` was removed here: the cloud has it, the folder does not show it, and the two
/// sides agreed on a place of it.
pub(crate) fn is_removed_here(item: &Item) -> bool {
    item.local.is_none() && item.cloud.is_some() && item.synced_place.is_some()
}

/// Whether the file `removed` was replaced by another: `shown_with_its_name`, what the folder
/// shows under its name, as the cloud compares names, in the directory it was in here, has a
/// file among it.
pub(crate) fn is_file_replaced<'a>(removed: &Item, mut shown_with_its_name: impl Iterator<Item = &'a Item>) -> bool {
    removed.kind == ItemKind::File && shown_with_its_name.any(|shown| shown.kind == ItemKind::File)
}

#[cfg(test)]
mod tests;
