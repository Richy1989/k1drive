//! The marks an entry of the backing directory carries: which file or directory of the cloud it
//! belongs to, and whether it is that file's downloaded copy.
//!
//! A shortcut's directory is marked with the shared folder it shows
//! (`user.k1drive.cloud-file-system`): in a store that was lost the start-up check makes that folder
//! again from the mark, and binds what is in the directory in its drive
//! (`docs/design/shared-folders.md` §3.3).
//!
//! A downloaded copy is a regular file that is marked with its cloud id and marked whole.
//! Any other file at the path of a cloud file is not its copy — one the user put there
//! while nothing was mounted, the copy of another cloud file, a placeholder an older
//! k1drive left — and is never shown as its content, and never removed as its copy.

use std::fs::File;
use std::io;
use std::path::Path;

use k1drive_fs::placeholder::{self, State, XATTR_CLOUD_FILE_SYSTEM, XATTR_CONTENT_TAG, XATTR_ITEM_ID, XATTR_STATE};
use k1drive_tree::{CloudItemId, CloudItemReference, DriveId};

use super::BackingDirectory;

/// The marks a file or directory on disk carries: the cloud id it is marked with, and the
/// state it is marked with, each as it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::mount) struct DiskMarks {
    cloud_id: Option<Vec<u8>>,
    state: Option<Vec<u8>>,
}

impl DiskMarks {
    /// The marks of whatever is at `path`, a path of the filesystem: of the backing
    /// directory through its descriptor, or of a folder no mount lies over yet.
    pub(in crate::mount) fn read(path: &Path) -> Self {
        DiskMarks { cloud_id: xattr::get(path, XATTR_ITEM_ID).ok().flatten(), state: xattr::get(path, XATTR_STATE).ok().flatten() }
    }

    /// [`read`](Self::read), which says so when the marks could not be read: only an
    /// attribute that is not there is no mark. Whatever else the filesystem answers — it
    /// denies the reading, as it does of what the user may not read, or fails at it — says
    /// nothing of the entry: it is not unmarked, its marks are not known.
    pub(in crate::mount) fn try_read(path: &Path) -> std::io::Result<Self> {
        Ok(DiskMarks { cloud_id: xattr::get(path, XATTR_ITEM_ID)?, state: xattr::get(path, XATTR_STATE)? })
    }

    /// The cloud id it is marked with.
    pub(in crate::mount) fn cloud_id(&self) -> Option<String> {
        self.cloud_id.as_deref().map(|id| String::from_utf8_lossy(id).into_owned())
    }

    /// Whether it is marked whole.
    pub(in crate::mount) fn is_whole(&self) -> bool {
        self.state.as_deref() == Some(State::Hydrated.as_str().as_bytes())
    }

    /// The one test of a downloaded copy: marked with the cloud id `cloud_id`, and
    /// marked whole. The start-up check goes by it.
    pub(in crate::mount) fn is_downloaded_copy_of(&self, cloud_id: &str) -> bool {
        self.cloud_id.as_deref() == Some(cloud_id.as_bytes()) && self.is_whole()
    }
}

impl BackingDirectory {
    /// The cloud id the entry at `rel` is marked with.
    pub(in crate::mount) fn read_cloud_id(&self, rel: &Path) -> Option<String> {
        self.read_attribute(rel, XATTR_ITEM_ID)
    }

    /// Marks the entry at `rel` with the cloud id `id` and nothing else: it belongs to
    /// that file or directory of the cloud from here on, and is no whole copy of what the cloud
    /// has of it. Also an entry that has no write bit: the bit is lifted for the call.
    pub(in crate::mount) fn mark_with_cloud_id(&self, rel: &Path, id: &str) -> io::Result<()> {
        let entry = File::open(self.resolve_path(rel))?;
        placeholder::with_owner_write(&entry, || xattr::FileExt::set_xattr(&entry, XATTR_ITEM_ID, id.as_bytes()))
    }

    /// The shared folder the directory at `rel` is marked as showing: a shortcut's directory.
    pub(in crate::mount) fn read_shared_folder(&self, rel: &Path) -> Option<CloudItemReference> {
        let mark = self.read_attribute(rel, XATTR_CLOUD_FILE_SYSTEM)?;
        let (drive, folder) = mark.split_once('/')?;
        Some(CloudItemReference { drive_id: DriveId::new(drive)?, item_id: CloudItemId::new(folder) })
    }

    /// Marks the directory at `rel`, a shortcut's, as showing the shared folder `folder`.
    pub(in crate::mount) fn mark_shared_folder(&self, rel: &Path, folder: &CloudItemReference) -> io::Result<()> {
        let entry = File::open(self.resolve_path(rel))?;
        let mark = format!("{}/{}", folder.drive_id.as_str(), folder.item_id.as_str());
        placeholder::with_owner_write(&entry, || xattr::FileExt::set_xattr(&entry, XATTR_CLOUD_FILE_SYSTEM, mark.as_bytes()))
    }

    /// Takes the cloud id off the entry at `rel`: it is the user's own from here on.
    pub(in crate::mount) fn clear_cloud_id(&self, rel: &Path) {
        let _ = xattr::remove(self.resolve_path(rel), XATTR_ITEM_ID);
    }

    /// Marks the file at `rel` as the whole content of the cloud file `id`: its downloaded
    /// copy from here on.
    pub(in crate::mount) fn mark_downloaded_copy(&self, rel: &Path, id: &str) -> io::Result<()> {
        let path = self.resolve_path(rel);
        xattr::set(&path, XATTR_ITEM_ID, id.as_bytes())?;
        xattr::set(&path, XATTR_STATE, State::Hydrated.as_str().as_bytes())
    }

    /// The content tag the file at `rel` is marked with: the version of the cloud file its
    /// downloaded copy holds. Only an attribute that is not there is no mark; whatever else
    /// the filesystem answers is an error.
    pub(in crate::mount) fn read_content_tag_mark(&self, rel: &Path) -> io::Result<Option<String>> {
        Ok(xattr::get(self.resolve_path(rel), XATTR_CONTENT_TAG)?.map(|content_tag| String::from_utf8_lossy(&content_tag).into_owned()))
    }

    /// Takes off the entry at `rel` the marks that say which item of the cloud it is and
    /// which content of it: the cloud id first, then the state, the content tag and the shared
    /// folder it shows. It is the user's own from here on. What else k1drive keeps on it stays, its pin among it.
    /// Also off a downloaded copy, which has no write bit: the bit is lifted for the call.
    pub(in crate::mount) fn remove_cloud_marks(&self, rel: &Path) -> io::Result<()> {
        let entry = File::open(self.resolve_path(rel))?;
        placeholder::with_owner_write(&entry, || {
            for mark in [XATTR_ITEM_ID, XATTR_STATE, XATTR_CONTENT_TAG, XATTR_CLOUD_FILE_SYSTEM] {
                match xattr::FileExt::remove_xattr(&entry, mark) {
                    Ok(()) => {}
                    Err(e) if e.raw_os_error() == Some(libc::ENODATA) => {}
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
