//! A file system in the cloud that the account syncs ([`CloudFileSystem`]): the account's own
//! drive from its root, or a folder shared with the account that it has a shortcut to
//! (`docs/design/shared-folders.md` §3.3). One listing lists one, and a rename stays within one.
//!
//! **State owned:** none: the rows of `cloud_file_systems` as one read gave them
//! ([`CloudFileSystems`]), and what is asked of them and of a row of `items`.
//!
//! **The rule.** An item is of the file system inside its directory
//! ([`CloudFileSystems::find_inside`]): the one shown at the directory, else the directory's own.
//! Whoever writes an item's row writes that into it (`Item::cloud_file_system`), and whoever asks
//! whose an item is reads the row. The row of a shortcut's directory is of the account's own, as
//! its name and place are the shortcut's; what is in it is of the folder shown there.
//!
//! **Tested without the rest:**
// test: what_is_in_a_directory_is_of_the_file_system_shown_at_it_else_of_the_directorys_own
// test: what_is_sent_into_a_shortcuts_directory_goes_into_the_shared_folder
// test: a_folder_is_inside_another_through_any_between_them

use crate::model::{CloudItemReference, Item, LocalItemId};

/// The key of a [`CloudFileSystem`] in the store: never given a second time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CloudFileSystemId(i64);

impl CloudFileSystemId {
    /// The account's own drive, which every store has from its making.
    pub const OWN: Self = Self(1);

    pub const fn new(id: i64) -> Self {
        Self(id)
    }

    pub(crate) const fn as_i64(self) -> i64 {
        self.0
    }
}

impl std::fmt::Display for CloudFileSystemId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

/// One file system in the cloud that the account syncs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudFileSystem {
    pub id: CloudFileSystemId,
    /// The folder it is: the account's drive and its root, or the target of a shortcut.
    pub folder: CloudItemReference,
    /// The row of the directory it is shown at: the root's, or the shortcut's.
    pub shown_at: LocalItemId,
    /// The shared folder whose listing has `folder` in it too: the owner moved the one into the
    /// other. It is shown at its own shortcut alone ([`Item::is_shown_at_shortcut`]).
    pub inside: Option<CloudFileSystemId>,
}

/// The file systems of the account, as one read of the store gave them
/// ([`ItemReader::read_cloud_file_systems`](crate::ItemReader::read_cloud_file_systems)), by id.
/// The account's own is among them once its drive and root are known.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloudFileSystems(Vec<CloudFileSystem>);

impl CloudFileSystems {
    pub fn new(file_systems: Vec<CloudFileSystem>) -> Self {
        Self(file_systems)
    }

    pub fn find(&self, id: CloudFileSystemId) -> Option<&CloudFileSystem> {
        self.0.iter().find(|file_system| file_system.id == id)
    }

    /// The folders shared with the account.
    pub fn list_shared_folders(&self) -> impl Iterator<Item = &CloudFileSystem> {
        self.0.iter().filter(|file_system| file_system.id != CloudFileSystemId::OWN)
    }

    /// The shared folder shown at `directory`, when that is a shortcut's row.
    pub fn find_shown_at(&self, directory: LocalItemId) -> Option<&CloudFileSystem> {
        self.list_shared_folders().find(|shared| shared.shown_at == directory)
    }

    /// The file system that is `folder`.
    pub fn find_of_folder(&self, folder: &CloudItemReference) -> Option<&CloudFileSystem> {
        self.0.iter().find(|file_system| file_system.folder == *folder)
    }

    /// The file system inside `directory`: what every item in it is of, by the rule of the module.
    pub fn find_inside(&self, directory: &Item) -> CloudFileSystemId {
        self.find_shown_at(directory.local_item_id).map_or(directory.cloud_file_system, |shared| shared.id)
    }

    /// The directory of the cloud that what is put into `directory` is sent into: the shared
    /// folder shown at it, else the one it is bound to itself.
    pub fn find_contents_binding<'a>(&'a self, directory: &'a Item) -> Option<&'a CloudItemReference> {
        self.find_shown_at(directory.local_item_id).map(|shared| &shared.folder).or(directory.cloud_item.as_ref())
    }

    /// Whether the folder of `inner` is in that of `outer`, at any depth: the listing of `outer`
    /// names what is in `inner` too.
    pub fn is_inside(&self, inner: CloudFileSystemId, outer: CloudFileSystemId) -> bool {
        let mut above = self.find(inner).and_then(|file_system| file_system.inside);
        for _ in 0..self.0.len() {
            match above {
                Some(found) if found == outer => return true,
                Some(found) => above = self.find(found).and_then(|file_system| file_system.inside),
                None => return false,
            }
        }
        false
    }
}

#[cfg(test)]
mod tests;
