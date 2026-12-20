//! What the tree holds: an item as `items` holds it — its ids, its versions, and the sync
//! state they give —, an entry of the cloud's delta, and the words the store keeps for a
//! kind, a placement and whether a content is on disk.

use std::ffi::OsString;

use crate::cloud_file_system::CloudFileSystemId;

pub use k1drive_cloud::{ChangeCursor, ChangePageEnd, CloudChange, CloudContent, CloudItemId, CloudItemKind, CloudItemReference, CloudItemState, ContentHash, ContentTag, DriveId, ItemTag, Placement, SkipReason};

/// A row's `placement` while the item is in the folder, as stored.
pub(crate) const PLACED: &str = "placed";
/// What a row's `placement` begins with while the item is not: a
/// [`SkipReason`]'s word follows.
const SKIPPED: &str = "skipped:";

/// A row's `kind`, as stored.
pub(crate) const FILE: &str = "file";
/// An item's kind in `items`, as stored: a file is [`FILE`].
const DIRECTORY: &str = "directory";
/// A row's `content_presence` in `items`, as stored.
pub(crate) const ON_DISK: &str = "on-disk";
pub(crate) const NOT_ON_DISK: &str = "not-on-disk";

/// Where `name` is in `list`, a list of column names as a `SELECT` takes
/// it. Used for constants only, so a name the list does not have fails the
/// build, not a query.
pub(crate) const fn column(list: &str, name: &str) -> usize {
    match find(list, Some(name)) {
        (Some(at), _) => at,
        (None, _) => panic!("the list has no such column"),
    }
}

/// The place of `name` among the names of `list`, and how many names were
/// read: all of them when `name` is not there.
const fn find(list: &str, name: Option<&str>) -> (Option<usize>, usize) {
    let list = list.as_bytes();
    let (mut at, mut count) = (0, 0);
    while at < list.len() {
        if list[at] == b',' || list[at].is_ascii_whitespace() {
            at += 1;
            continue;
        }
        let start = at;
        while at < list.len() && list[at] != b',' && !list[at].is_ascii_whitespace() {
            at += 1;
        }
        if let Some(name) = name {
            let name = name.as_bytes();
            let mut same = at - start == name.len();
            let mut i = 0;
            while same && i < name.len() {
                same = list[start + i] == name[i];
                i += 1;
            }
            if same {
                return (Some(count), count + 1);
            }
        }
        count += 1;
    }
    (None, count)
}

/// A placement as `items` stores it.
pub(crate) fn encode_placement(placement: Placement) -> String {
    match placement {
        Placement::Placed => PLACED.into(),
        Placement::Skipped(reason) => format!("{SKIPPED}{}", reason.as_str()),
    }
}

/// What a stored placement says. Anything that does not begin as a
/// skipped one reads as placed — a word that cannot be read never
/// takes an object out of the folder — and a skip with a reason nobody
/// knows as [`SkipReason::Unsupported`].
pub(crate) fn decode_placement(value: &str) -> Placement {
    match value.strip_prefix(SKIPPED) {
        None => Placement::Placed,
        Some(reason) => Placement::Skipped(SkipReason::parse(reason).unwrap_or(SkipReason::Unsupported)),
    }
}

/// Whether the cloud's item id is one the folder takes: an id that is empty, `.`, `..`,
/// or holds a `/` or a NUL could name something else, and the listing does not show its
/// item (`SkipReason::Unsupported`).
pub fn usable_id(id: &str) -> bool {
    !id.is_empty() && id != "." && id != ".." && !id.contains('/') && !id.contains('\0')
}

/// The permanent number the client gives an item: the key of its row in `items`, and the
/// kernel's node id of what the folder shows. Never reused, never changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LocalItemId(i64);

impl LocalItemId {
    /// The root of the folder: the number FUSE gives the root.
    pub const ROOT: Self = Self(1);

    pub fn new(number: i64) -> Self {
        Self(number)
    }

    pub fn as_i64(self) -> i64 {
        self.0
    }
}

impl std::fmt::Display for LocalItemId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// The kind of an item, in the filesystem's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemKind {
    File,
    Directory,
}

impl ItemKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ItemKind::File => FILE,
            ItemKind::Directory => DIRECTORY,
        }
    }

    /// What a stored kind says. Any word but a directory's reads as a file.
    pub(crate) fn decode(value: &str) -> Self {
        if value == DIRECTORY {
            ItemKind::Directory
        } else {
            ItemKind::File
        }
    }
}

/// The directory an item is in and its name there. The parent is named by the client's own
/// number on every side, so that places of the two sides can be compared. The name is kept as
/// it was given, bytes that are not UTF-8 included, and never changed to compare it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ItemPlace {
    pub parent_local_item_id: LocalItemId,
    pub name: OsString,
}

/// What tells one content of a file from another, with its size and its modification time
/// (`mtime` in whole Unix seconds, `mtime_nsec` the rest of it: 0 for a time the cloud gave).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ContentVersion {
    /// Told by what the cloud gave or the client computed from the bytes: the hash of the
    /// drive's kind and the content tag. Either may be missing; a copy on disk whose row was
    /// lost has the content tag it is marked with and no hash.
    Hashed { size: u64, mtime: i64, mtime_nsec: u32, hash: Option<ContentHash>, content_tag: Option<ContentTag> },
    /// Changed by a program here, with no hash known yet: told by a number the client raises
    /// each time a program begins to change the content.
    ChangedHere { size: u64, mtime: i64, mtime_nsec: u32, change_count: u64 },
}

impl ContentVersion {
    pub fn size(&self) -> u64 {
        match self {
            ContentVersion::Hashed { size, .. } | ContentVersion::ChangedHere { size, .. } => *size,
        }
    }

    /// The size of a content of the cloud that has `content_tag`, as this one says it: this one's,
    /// when both have the same tag, for the tag changes with every change of the content. What a
    /// size is known by where the cloud gives a file no valid one (#412).
    pub fn find_size_of(&self, content_tag: Option<&ContentTag>) -> Option<u64> {
        match self {
            ContentVersion::Hashed { size, content_tag: Some(own), .. } if content_tag == Some(own) => Some(*size),
            ContentVersion::Hashed { .. } | ContentVersion::ChangedHere { .. } => None,
        }
    }

    /// The modification time: whole Unix seconds, and the nanoseconds beyond them.
    pub fn mtime(&self) -> (i64, u32) {
        match self {
            ContentVersion::Hashed { mtime, mtime_nsec, .. } | ContentVersion::ChangedHere { mtime, mtime_nsec, .. } => (*mtime, *mtime_nsec),
        }
    }

    /// How many times a program began to change the content since a hash was last known: 0
    /// for a hashed content.
    pub fn change_count(&self) -> u64 {
        match self {
            ContentVersion::Hashed { .. } => 0,
            ContentVersion::ChangedHere { change_count, .. } => *change_count,
        }
    }
}

/// What an item is on one side: its place, and for a file its content. The root of the
/// folder has no place; every other item has one. A file has a content and a directory has
/// none. What kind the item is, is the item's ([`Item::kind`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemVersion {
    pub place: Option<ItemPlace>,
    pub content: Option<ContentVersion>,
}

/// Whether the whole content of a file the folder shows is in the backing directory. A stable
/// state: a download or an upload in progress is not written into it. An item that is no file
/// of the folder is `NotOnDisk`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContentPresence {
    OnDisk,
    NotOnDisk,
}

impl ContentPresence {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ContentPresence::OnDisk => ON_DISK,
            ContentPresence::NotOnDisk => NOT_ON_DISK,
        }
    }

    /// What a stored presence says. Any word but `on-disk` reads as not on disk: a word that
    /// cannot be read never says content is here that may not be.
    pub(crate) fn decode(value: &str) -> Self {
        if value == ON_DISK {
            ContentPresence::OnDisk
        } else {
            ContentPresence::NotOnDisk
        }
    }
}

/// One item: a file or directory the folder shows or the cloud has. A row of `items`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub local_item_id: LocalItemId,
    /// The binding: which item of the cloud this is. No other item has the same.
    pub cloud_item: Option<CloudItemReference>,
    /// A file or a directory: known when the row is made, and never changed. A file replaced
    /// by a directory is another item.
    pub kind: ItemKind,
    /// What the folder shows of the item; `None` when it does not show it.
    pub local: Option<ItemVersion>,
    /// What the cloud had of the item when it was last asked; `None` when the cloud does not
    /// have it, or the client was never told what it has. The root's has no place, and is
    /// there once the root is bound.
    pub cloud: Option<ItemVersion>,
    /// The item tag the cloud gave with that version: what a write to the cloud is guarded
    /// with.
    pub cloud_item_tag: Option<ItemTag>,
    /// The MIME type the cloud gives for the content of a file it has, as a
    /// listing said it: what tells an image or a video, for a thumbnail. `None` for a
    /// directory, for an item the cloud does not have, and until a listing said it.
    pub cloud_mime: Option<String>,
    /// The place the two sides last agreed on.
    pub synced_place: Option<ItemPlace>,
    /// The content the two sides last agreed on.
    pub synced_content: Option<ContentVersion>,
    pub content_presence: ContentPresence,
    /// The content a file had before its first writer opened it; held until the last writer
    /// closes.
    pub content_before_write: Option<ContentVersion>,
    /// Whether the folder can show the item at all, as the cloud's listing said of the item
    /// itself: an item below a directory that cannot be shown cannot be shown either, which
    /// [`ItemStore::find_folder_visibility`](crate::ItemStore::find_folder_visibility) asks. `Placed` for an
    /// item the cloud does not have.
    pub placement: Placement,
    /// The upload rules ignore the item's own name. Whether the item is left here is not
    /// stored: [`ItemStore::is_ignored`](crate::ItemStore::is_ignored) derives it.
    pub is_name_ignored: bool,
    /// The count of confirmations at which the cloud last confirmed something of the item to
    /// a step of the client; 0 when it never did. The stamp of the guard against an outdated
    /// listing: what a listing fetched before that count says of the item may be older than
    /// what was confirmed.
    pub confirmed_at_count: u64,
    /// The owner's executable bit of a file, as a program set it through the mount (chmod,
    /// or the mode a file was made with): the folder shows the file with it. The cloud
    /// keeps no modes, so it is this computer's alone and no part of any version: it stays
    /// with the item through a rename and a move, and no step sends it. Never set for a
    /// directory. Read with the row; written by
    /// [`ItemStore::set_executable_bit`](crate::ItemStore::set_executable_bit) alone, never
    /// by a write of the whole row.
    pub is_executable: bool,
    /// A stamp from one counter of the store, given when the item's local version first came
    /// to differ from what the two sides last agreed on — in its place or its content, or
    /// by one of the two being there and the other not — and `None` while they agree. The
    /// order in which what is unsent came to be so. The store keeps it with every write of
    /// either ([`ItemStore::list_unsent`](crate::ItemStore::list_unsent)); nothing writes
    /// it by itself. An item that is left here has it too: the stamp says what differs, and
    /// the reader of what is unsent leaves such an item out.
    pub unsent_since: Option<u64>,
    /// The number the folder shows the cloud's item under, where another item of the
    /// directory has its name in the cloud (`duplicate_number::show_with_number`): the row's
    /// cloud name is the name shown, number and all. `None` for an item shown under the
    /// cloud's own name, and for one the cloud does not have.
    pub duplicate_number: Option<u32>,
    /// The web link extension the cloud name ends with (`.gsheet.html`): the item is a web
    /// link, a file of a few hundred bytes that opens its page, whose content no step
    /// writes (`docs/design/google-drive.md` §5). `None` for every other item, and for one
    /// the cloud does not have.
    pub cloud_web_link_extension: Option<String>,
    /// The cloud file system the item is of: that inside the directory it is in, the cloud's
    /// where the cloud has it, else the folder's (`crate::cloud_file_system`). Its listing is the
    /// one that says the item is gone.
    pub cloud_file_system: CloudFileSystemId,
}

/// Whether the folder can show an item as the cloud has it
/// ([`ItemStore::find_folder_visibility`](crate::ItemStore::find_folder_visibility)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FolderVisibility {
    /// Its own placement says so, and that of every directory above it in the cloud, up to
    /// the root.
    CanBeShown,
    /// Its own placement, or that of a directory above it, says no: so it stays until
    /// the cloud says otherwise of that item or directory.
    CannotBeShown,
    /// A directory above it was never listed, or the rows above it do not end at the root:
    /// a listing that has not ended, or has not said it yet, will say.
    NotKnownYet,
    /// The cloud does not have the item, by its row.
    NotInCloud,
}

/// How a file the folder shows stands between the cloud and this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileSyncState {
    /// Made here; the cloud has no item for it.
    LocalOnly,
    /// In the cloud, and its content is not on disk.
    RemoteOnly,
    /// In the cloud, and its content here is not the one the two sides last agreed on.
    ModifiedHere,
    /// In the cloud, on disk, and the same on both sides.
    Synced,
}

impl Item {
    /// Whether the item is a folder inside a shared folder that a shortcut of the account's points
    /// to: the folder shows it, and what is in it, at that shortcut, and not here
    /// (`docs/design/shared-folders.md` §3.3).
    pub fn is_shown_at_shortcut(&self) -> bool {
        self.placement == Placement::Skipped(SkipReason::ShownAtShortcut)
    }

    /// Whether the cloud has the item as a web link ([`Item::cloud_web_link_extension`]):
    /// a file whose content no program writes.
    pub fn is_web_link(&self) -> bool {
        self.cloud_web_link_extension.is_some()
    }

    /// The sync state of the file the folder shows as this item: the first that holds of no
    /// binding, content not on disk, local content that is not the synced one, and synced.
    /// `None` for an item the folder does not show as a file.
    pub fn file_sync_state(&self) -> Option<FileSyncState> {
        let local = self.local.as_ref().filter(|_| self.kind == ItemKind::File)?;
        Some(if self.cloud_item.is_none() {
            FileSyncState::LocalOnly
        } else if self.content_presence == ContentPresence::NotOnDisk {
            FileSyncState::RemoteOnly
        } else if local.content != self.synced_content {
            FileSyncState::ModifiedHere
        } else {
            FileSyncState::Synced
        })
    }
}

/// One change of an item's local version, which a write operation of the mount hands the
/// store ([`ItemStore::apply`](crate::ItemStore::apply)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalVersionChange {
    /// A file or directory was made at `place`: a file with `content`, a directory with none.
    /// `is_name_ignored` is what the upload rules say of its name.
    /// `replaced` is the write operation's statement that the file is made where that file
    /// was removed here, whose removal is not sent yet: the made file takes over its
    /// binding, and the cloud sees one item whose content changed. The store checks the
    /// statement and finds no such item by itself.
    Made { kind: ItemKind, place: ItemPlace, content: Option<ContentVersion>, is_name_ignored: bool, replaced: Option<LocalItemId> },
    /// `item` was renamed or moved to `place`, where nothing is. `is_name_ignored` is what
    /// the upload rules say of its name there.
    Moved { item: LocalItemId, place: ItemPlace, is_name_ignored: bool },
    /// `replacing` was renamed over `replaced` and has its place now, and with its name what
    /// the upload rules say of that name: a file saved over another takes over its binding.
    SavedOver { replacing: LocalItemId, replaced: LocalItemId },
    /// `item` was removed from the folder.
    Removed { item: LocalItemId },
    /// The first writer opened the file `item`: its content begins to change.
    OpenedForWriting { item: LocalItemId },
    /// The last writer closed the file `item`, and its content is another now, of this size
    /// and modification time.
    ClosedChanged { item: LocalItemId, size: u64, mtime: i64, mtime_nsec: u32 },
    /// The last writer closed the file `item` and nothing was changed.
    ClosedUnchanged { item: LocalItemId },
    /// The file `item` was cut or grown to `size` with no writer's close to follow.
    Truncated { item: LocalItemId, size: u64, mtime: i64, mtime_nsec: u32 },
}

#[cfg(test)]
mod tests;
