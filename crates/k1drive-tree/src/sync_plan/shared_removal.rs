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
// test: a_confirmed_directory_waits_for_what_was_removed_with_it_and_is_not_confirmed
// test: the_case_of_an_owners_item_is_said_by_its_kind_the_answer_and_what_has_its_name

use crate::model::{Item, ItemKind, LocalItemId};

/// A removal made here, as its sending is decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SharedRemovalCase {
    /// The item is of the account's own drive, as a shortcut's own row is. An item of a shared
    /// folder that was not removed here is given as one: nobody is asked about it.
    OfAccount,
    /// A file of a shared folder, whose removal the person confirmed
    /// ([`ItemMemory::is_removal_confirmed`](crate::ItemMemory::is_removal_confirmed)).
    FileConfirmed,
    /// A file of a shared folder that another file replaced: the folder shows a file under its
    /// name, as the cloud compares names, in the directory it was in here.
    FileReplaced,
    /// Any other file of a shared folder.
    FileNotConfirmed,
    /// A directory of a shared folder, whose removal and that of all that was removed with it the
    /// person confirmed.
    DirectoryConfirmed,
    /// A directory of a shared folder, whose removal the person confirmed and that of this item,
    /// removed with it, they did not.
    DirectoryConfirmedAbove(LocalItemId),
    /// Any other directory of a shared folder.
    DirectoryNotConfirmed,
}

impl SharedRemovalCase {
    /// The case of `removed`, an item of a shared folder that was removed here, by itself:
    /// `is_confirmed`, whether the person confirmed its removal; `shown_with_its_name`, what the
    /// folder shows under its name, as the cloud compares names, in the directory it was in here.
    pub(crate) fn of_owners_item<'a>(removed: &Item, is_confirmed: bool, mut shown_with_its_name: impl Iterator<Item = &'a Item>) -> Self {
        match removed.kind {
            ItemKind::File if is_confirmed => Self::FileConfirmed,
            ItemKind::File if shown_with_its_name.any(|shown| shown.kind == ItemKind::File) => Self::FileReplaced,
            ItemKind::File => Self::FileNotConfirmed,
            ItemKind::Directory if is_confirmed => Self::DirectoryConfirmed,
            ItemKind::Directory => Self::DirectoryNotConfirmed,
        }
    }

    /// The case of a directory once `below`, removed here with it, was found to wait for the
    /// answer by itself: the owner may have moved it into the directory since the answer.
    pub(crate) fn with_unconfirmed_below(self, below: LocalItemId) -> Self {
        match self {
            Self::DirectoryConfirmed => Self::DirectoryConfirmedAbove(below),
            Self::OfAccount | Self::FileConfirmed | Self::FileReplaced | Self::FileNotConfirmed | Self::DirectoryConfirmedAbove(_) | Self::DirectoryNotConfirmed => self,
        }
    }
}

/// What becomes of a removal made here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SharedRemoval {
    /// Sent, as far as this rule goes.
    IsSent,
    /// It waits for the person's answer.
    WaitsForAnswer,
    /// It was answered for, and waits for this item, whose removal waits for the answer and
    /// would go with it.
    WaitsForAnswerOf(LocalItemId),
}

/// What becomes of the removal of `case`. Sent: of an item of the account's own drive; one the
/// person confirmed, of a directory with all that was removed with it, which its removal takes;
/// and of a file replaced by another: whoever saves a file over another meant the other to go, and
/// the new one could not have the name in the cloud before it. Any other waits for the answer, its
/// own or that of what was removed with it.
pub(crate) fn decide_shared_removal(case: SharedRemovalCase) -> SharedRemoval {
    match case {
        SharedRemovalCase::OfAccount | SharedRemovalCase::FileConfirmed | SharedRemovalCase::FileReplaced | SharedRemovalCase::DirectoryConfirmed => SharedRemoval::IsSent,
        SharedRemovalCase::FileNotConfirmed | SharedRemovalCase::DirectoryNotConfirmed => SharedRemoval::WaitsForAnswer,
        SharedRemovalCase::DirectoryConfirmedAbove(below) => SharedRemoval::WaitsForAnswerOf(below),
    }
}

/// Whether `item` was removed here: the cloud has it, the folder does not show it, and the two
/// sides agreed on a place of it.
pub(crate) fn is_removed_here(item: &Item) -> bool {
    item.local.is_none() && item.cloud.is_some() && item.synced_place.is_some()
}

#[cfg(test)]
mod tests;
