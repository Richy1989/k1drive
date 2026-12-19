//! Which change below a shortcut, a folder shared with the account, the mount takes
//! (`docs/design/shared-folders.md` §3.5, §3.6): none in a folder shared to view only or in one
//! whose changes are not listed (`EROFS`, and no write bits), and no rename from one listing root
//! into another: the service moves nothing across drives. A file or a directory is answered
//! `EXDEV`, so that a program copies and removes, as between two folders of two accounts; a
//! shortcut's own directory `EPERM`, and so a directory of the account's own files that holds a
//! shortcut, since a copy would put the files of one owner into the folder of another and then
//! remove them where they are.
//!
//! **State owned:** none: which shortcuts take no change is `ShortcutStates`', the root an item
//! is in the rows'.
//!
//! **Tested without the rest**, a test per case:
// test: an_item_below_a_shortcut_that_takes_no_change_is_read_only_and_any_other_as_its_folder
// test: a_rename_between_two_roots_is_copied_by_the_program_and_of_a_shortcut_refused
// test: a_directory_of_the_accounts_that_holds_a_shortcut_is_refused_into_a_shared_folder_alone

use std::collections::BTreeSet;

use k1drive_tree::{ItemKind, ItemReader, ListingRoot, LocalItemId, TreeError};

use super::access_mode_switch::AccessMode;

/// The access mode of an item in `root`, the folder's being `folder` and the shortcuts whose
/// items take no change `unwritable`: read-only below such a shortcut, the folder's otherwise.
/// Pure.
pub(super) fn decide_item_writability(folder: AccessMode, root: ListingRoot, unwritable: &BTreeSet<LocalItemId>) -> AccessMode {
    match root {
        ListingRoot::Shortcut(shortcut) if unwritable.contains(&shortcut) => AccessMode::ReadOnly,
        ListingRoot::Shortcut(_) | ListingRoot::Drive => folder,
    }
}

/// What is renamed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RenamedItem {
    /// The directory of a shortcut itself.
    Shortcut,
    /// A directory that holds a shortcut, at any depth.
    DirectoryWithShortcut,
    /// Any other directory, or a file.
    DirectoryOrFile,
}

/// What a rename is between the listing roots it goes from and to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RenameAcross {
    /// Within one root.
    Within,
    /// Across two, of a file or a directory: `EXDEV`.
    CopiedByProgram,
    /// Across two, with another owner's files: `EPERM`.
    Refused,
}

/// What a rename of `renamed` is, from a directory whose content is in `source` into one whose
/// content is in `target`. Pure.
pub(super) fn decide_rename_across(renamed: RenamedItem, source: ListingRoot, target: ListingRoot) -> RenameAcross {
    match renamed {
        _ if source == target => RenameAcross::Within,
        RenamedItem::Shortcut => RenameAcross::Refused,
        RenamedItem::DirectoryWithShortcut if source == ListingRoot::Drive => RenameAcross::Refused,
        RenamedItem::DirectoryWithShortcut | RenamedItem::DirectoryOrFile => RenameAcross::CopiedByProgram,
    }
}

/// The root a change of the item `id` of `kind` is made in: of a directory, the root of what is
/// in it (a shortcut's row is the root of what is in it); of a file, its own.
pub(super) fn find_root_of_change(reader: &ItemReader<'_>, id: LocalItemId, kind: ItemKind) -> Result<ListingRoot, TreeError> {
    match kind {
        ItemKind::Directory => reader.find_listing_root_within(id),
        ItemKind::File => reader.find_listing_root(id),
    }
}

#[cfg(test)]
mod tests;
