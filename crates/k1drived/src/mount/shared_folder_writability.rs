//! Which change in a folder shared with the account the mount takes
//! (`docs/design/shared-folders.md` §3.5, §3.6): none in a folder shared to view only or in one
//! whose changes are not listed (`EROFS`, and no write bits), and no rename from one cloud file
//! system into another: the service moves nothing across drives. A file or a directory is answered
//! `EXDEV`, so that a program copies and removes, as between two folders of two accounts; a
//! shortcut's own directory `EPERM`, and so a directory of the account's own files that holds a
//! shortcut, since a copy would put the files of one owner into the folder of another and then
//! remove them where they are.
//!
//! **State owned:** none: which shared folders take no change is `SharedFolderStates`', the file
//! system an item is of its row's.
//!
//! **Tested without the rest**, a test per case:
// test: an_item_in_a_shared_folder_that_takes_no_change_is_read_only_and_any_other_as_its_folder
// test: a_rename_between_two_file_systems_is_copied_by_the_program_and_of_a_shortcut_refused
// test: a_directory_of_the_accounts_that_holds_a_shortcut_is_refused_into_a_shared_folder_alone

use std::collections::BTreeSet;

use k1drive_tree::{CloudFileSystemId, ItemReader, LocalItemId, TreeError};

use super::access_mode_switch::AccessMode;

/// The access mode of a change in `file_system`, the folder's being `folder` and the shared folders
/// that take no change `unwritable`: read-only in one of them, the folder's otherwise. Pure.
pub(super) fn decide_item_writability(folder: AccessMode, file_system: CloudFileSystemId, unwritable: &BTreeSet<CloudFileSystemId>) -> AccessMode {
    if unwritable.contains(&file_system) {
        AccessMode::ReadOnly
    } else {
        folder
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

/// What a rename is between the cloud file systems it goes from and to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RenameAcross {
    /// Within one.
    Within,
    /// Across two, of a file or a directory: `EXDEV`.
    CopiedByProgram,
    /// Across two, with another owner's files: `EPERM`.
    Refused,
}

/// What a rename of `renamed` is, from a directory whose content is in `source` into one whose
/// content is in `target`. Pure.
pub(super) fn decide_rename_across(renamed: RenamedItem, source: CloudFileSystemId, target: CloudFileSystemId) -> RenameAcross {
    match renamed {
        _ if source == target => RenameAcross::Within,
        RenamedItem::Shortcut => RenameAcross::Refused,
        RenamedItem::DirectoryWithShortcut if source == CloudFileSystemId::OWN => RenameAcross::Refused,
        RenamedItem::DirectoryWithShortcut | RenamedItem::DirectoryOrFile => RenameAcross::CopiedByProgram,
    }
}

/// The file system a change in the directory `directory` is made in. An id with no row is taken as
/// the account's own: the operation itself says that there is no such directory.
pub(super) fn find_file_system_inside(reader: &ItemReader<'_>, directory: LocalItemId) -> Result<CloudFileSystemId, TreeError> {
    Ok(reader.find_file_system_inside(directory)?.unwrap_or(CloudFileSystemId::OWN))
}

/// The file system a change of `item` itself is made in, with an id with no row as
/// [`find_file_system_inside`] takes it.
pub(super) fn find_file_system_of(reader: &ItemReader<'_>, item: LocalItemId) -> Result<CloudFileSystemId, TreeError> {
    Ok(reader.find_item(item)?.map_or(CloudFileSystemId::OWN, |row| row.cloud_file_system))
}

#[cfg(test)]
mod tests;
