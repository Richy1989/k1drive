//! What the daemon's methods and properties answer with more than one value in a row, by
//! name. Each is the D-Bus structure its interface's XML gives (`dbus/io.github.kartas39.K1Drive.*.xml`),
//! field for field in the order written here. A client reads every one of them; the daemon
//! answers with [`Conflict`] and [`Event`], and with tuples of the same fields for the rest.

use serde::{Deserialize, Serialize};
use zbus::{OwnedVariant, Type, Variant};

/// A download or an upload under way (`Transfers.Downloads`, `Transfers.Uploads`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Variant, OwnedVariant)]
pub struct Transfer {
    /// The transfer's own number, one way's alone, never given twice while the daemon runs:
    /// what `Transfers.DownloadEnded` and `UploadEnded` name it by. Its path may change while
    /// it runs (an upload of a file renamed meanwhile).
    pub id: u64,
    /// The file's full path.
    pub path: String,
    /// Bytes moved so far, and the file's size.
    pub done: u64,
    pub total: u64,
}

/// A folder shared with the account that it added to its files (`Folder.SharedFolders`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Variant, OwnedVariant)]
pub struct SharedFolder {
    /// Its full path here: the shortcut's place.
    pub path: String,
    /// Its owner's name; empty until read.
    pub owner: String,
    /// `write`, `read` or `unknown`.
    pub access: String,
    /// `syncing`, `unreachable`, `not-granted` or `changes-not-listed`.
    pub state: String,
}

/// What was removed here in a folder shared with the account and waits for the person's answer
/// (`UploadQueue.RemovalsToConfirm`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Variant, OwnedVariant)]
pub struct RemovalsToConfirm {
    /// The shared folder's full path here, as `Folder.SharedFolders` names it.
    pub path: String,
    /// How many files and folders of it wait.
    pub count: u32,
}

/// A change waiting to be uploaded (`UploadQueue.Changes`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Change {
    pub seq: u64,
    pub kind: String,
    /// The full path.
    pub path: String,
    pub state: String,
    /// Bytes sent, and bytes in all.
    pub sent: u64,
    pub total: u64,
    /// Why it waits, as stored; empty when nothing holds it.
    pub reason: String,
    /// Unix seconds of the next try; 0 when none is planned.
    pub next_try: i64,
}

/// An item OneDrive has and the folder cannot hold (`Folder.Skipped`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct NotInFolder {
    /// The full path, as OneDrive has the item.
    pub path: String,
    /// Why the folder cannot hold it, as stored.
    pub reason: String,
    /// Empty for an item that is not on this computer; for one that still
    /// is, what keeps it (`k1drive_reason::WaitsFor`, as stored, its path
    /// a full one).
    pub waits: String,
    /// Empty for an item that is not on this computer; for one that still
    /// is, its full path here.
    pub here: String,
}

/// A file kept back from OneDrive, and why (`UploadQueue.NotUploaded`, and the items of
/// `UploadQueue.NotUploadedFiles`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct KeptBack {
    /// The full path.
    pub path: String,
    /// The reason as stored.
    pub reason: String,
}

/// One reason things are kept back for (`UploadQueue.NotUploadedSummary`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct KeptBackReason {
    /// `one-action`, `per-file`, `never` or `waiting`.
    pub group: String,
    pub reason: String,
    pub count: u32,
    pub bytes: u64,
}

/// The files kept back for one reason (`UploadQueue.NotUploadedFiles`): at most as many as
/// were asked for, and how many there are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct KeptBackFiles {
    pub items: Vec<KeptBack>,
    pub total: u32,
}

/// A local version the folder kept (`Conflicts.List`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Conflict {
    /// Unix seconds.
    pub at: i64,
    /// Where the file was, and where the kept version is: full paths.
    pub original: String,
    pub kept: String,
    /// How it was kept: `copy` (beside the file), the one way there is.
    pub how: String,
}


/// Something that happened in a folder (`ActivityLog.Recent`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Event {
    /// Unix seconds.
    pub at: i64,
    pub kind: String,
    /// The full path.
    pub path: String,
    /// Empty when there is nothing more to say.
    pub detail: String,
}

/// What `Files.FreeUp` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Freed {
    /// Files freed, and their bytes.
    pub files: u32,
    pub bytes: u64,
    /// Downloaded files left as they are: being downloaded, open for writing, or changed
    /// here and not uploaded yet.
    pub pinned: u32,
}

/// One revision OneDrive keeps of a file (`Files.Revisions`): an earlier content of it, or
/// its current one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct FileRevision {
    /// OneDrive's id of the revision ("3.0"): what `Files.RestoreRevision` names.
    pub id: String,
    /// When it was saved, in Unix seconds; 0 when not said.
    pub modified_at: i64,
    /// Who saved it; empty when not said.
    pub modified_by: String,
    /// Its size in bytes; -1 when not said.
    pub size: i64,
}

/// What `Files.Revisions` answers: the file's eTag in OneDrive now, which a restore names,
/// and its revisions, newest first: the first is its current content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct FileRevisions {
    pub etag: String,
    pub revisions: Vec<FileRevision>,
}

/// What an item takes, or what is below a directory (`Files.SpaceBreakdown`): bytes and files,
/// in the cloud and on this device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct SpaceUsage {
    pub cloud_bytes: u64,
    pub device_bytes: u64,
    pub cloud_files: u64,
    pub device_files: u64,
}

/// [`SpaceEntry::kind`] of a file.
pub const SPACE_FILE: &str = "file";
/// [`SpaceEntry::kind`] of a directory.
pub const SPACE_DIRECTORY: &str = "directory";
/// [`SpaceEntry::kind`] of the items of a directory too small to be shown one by one.
pub const SPACE_SMALLER_ITEMS: &str = "smaller-items";

/// One entry of `Files.SpaceBreakdown`, after the entry it is in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct SpaceEntry {
    /// The entry it is in, counted from 1 in the order of the answer; 0 for the directory asked.
    pub parent: u32,
    /// Empty for smaller items.
    pub name: String,
    /// [`SPACE_FILE`], [`SPACE_DIRECTORY`] or [`SPACE_SMALLER_ITEMS`].
    pub kind: String,
    /// How many smaller items; 0 for the rest.
    pub items: u64,
    pub usage: SpaceUsage,
}

/// What `Files.SpaceBreakdown` answers: what the directory takes, and its entries.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct SpaceBreakdown {
    pub usage: SpaceUsage,
    pub entries: Vec<SpaceEntry>,
}

/// What `Folder.FreeUpSpace` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct FreedSpace {
    /// Files freed, and their bytes.
    pub files: u32,
    pub bytes: u64,
}

#[cfg(test)]
mod tests;
