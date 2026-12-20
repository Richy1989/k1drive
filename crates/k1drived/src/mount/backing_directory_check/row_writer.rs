//! What the check writes rows through ([`RowWriter`]): the handle of the store and the
//! upload rules.
//!
//! What a finding writes is here, each write one operation of [`ItemStore`] in a transaction of its
//! own: a new item, a binding, a content, a row that leaves the folder. There is no write that
//! moves a row, and none that removes an item the cloud has: an item of the cloud leaves the folder
//! by [`ItemStore::clear_local_and_synced_version`] alone, which keeps its binding and sends
//! nothing. What is written is what the decision found; a finding that would remove an item the
//! cloud has is refused here. Nothing here asks which write comes first: the order is
//! [`PlaceWalk`](super::place_walk::PlaceWalk)'s.

use k1drive_tree::{CloudFileSystemId, ContentPresence, ContentVersion, DriveId, ItemKind, ItemPlace, ItemStore, LocalItemId, LocalVersionChange, CloudItemId, CloudItemReference, TreeError};

use super::backing_directory_contents::BackingDirectoryEntry;
use super::disk_finding::{CopyWholeness, DiskContent, DiskFinding, ItemBinding, UnresolvedReason};
use crate::mount::upload_rules::UploadRules;

/// The reason a path is left with when the store refused its write.
fn to_refused(error: TreeError) -> UnresolvedReason {
    UnresolvedReason::Refused(error.to_string())
}

/// The content a file is made with: of a file bound by its mark that is marked whole and
/// with a content tag, the one that content tag tells, with no hash, for the plan to compare with
/// the cloud's; of any other, one changed here. A directory has none.
pub(super) fn tell_made_content(entry: &BackingDirectoryEntry, finding: DiskFinding) -> Option<ContentVersion> {
    let (size, mtime, mtime_nsec) = (entry.file.size, entry.file.mtime, entry.file.mtime_nsec);
    (entry.kind == ItemKind::File).then(|| match &entry.file.content_tag {
        Some(content_tag) if finding == DiskFinding::MarkedWithoutRow && entry.wholeness == CopyWholeness::Whole => ContentVersion::Hashed { size, mtime, mtime_nsec, hash: None, content_tag: Some(content_tag.as_str().into()) },
        _ => ContentVersion::ChangedHere { size, mtime, mtime_nsec, change_count: 1 },
    })
}

pub(super) struct RowWriter<'a, 'store> {
    item_store: &'a mut ItemStore<'store>,
    /// What says of a made item's name whether it is ignored.
    upload_rules: &'a UploadRules,
}

impl<'a, 'store> RowWriter<'a, 'store> {
    pub(super) fn new(item_store: &'a mut ItemStore<'store>, upload_rules: &'a UploadRules) -> Self {
        RowWriter { item_store, upload_rules }
    }

    /// A new item for `entry`, at its name in `directory`, a file with `content`, its
    /// content on disk.
    pub(super) fn make(&mut self, directory: LocalItemId, entry: &BackingDirectoryEntry, content: Option<ContentVersion>) -> Result<LocalItemId, UnresolvedReason> {
        let place = ItemPlace { parent_local_item_id: directory, name: entry.name.clone() };
        let is_name_ignored = self.upload_rules.is_name_ignored(&entry.name);
        self.item_store.apply(&LocalVersionChange::Made { kind: entry.kind, place, content, is_name_ignored, replaced: None }).map_err(to_refused)
    }

    /// `item`, which was made for an entry marked with the item id `cloud_id` that no
    /// row has, is that item of the cloud, of the drive `drive`. The cloud file system it is of.
    pub(super) fn bind(&mut self, item: LocalItemId, drive: &DriveId, cloud_id: &str) -> Result<CloudFileSystemId, UnresolvedReason> {
        let reference = CloudItemReference { drive_id: drive.clone(), item_id: CloudItemId::new(cloud_id) };
        self.item_store.bind_item(item, &reference).map_err(to_refused)?;
        let row = self.item_store.find_item(item).map_err(to_refused)?;
        row.map(|row| row.cloud_file_system).ok_or_else(|| UnresolvedReason::Refused(format!("item {item}, which was bound, has no row")))
    }

    /// `directory`, which was made and bound for an entry marked with the shared folder `folder`,
    /// shows that folder.
    pub(super) fn show_shared_folder(&mut self, directory: LocalItemId, folder: &CloudItemReference) -> Result<(), UnresolvedReason> {
        self.item_store.show_shared_folder_by_mark(directory, folder).map_err(to_refused)
    }

    /// What a finding of a file's content writes to the row of `item`, whose content on
    /// disk is `file`. `was_open_for_writing` and `was_on_disk` are what the row said when
    /// it was read. A row a writer held open is never found unchanged
    /// (`disk_finding::WriterAtStop`): it is written as a close that changed the file
    /// writes it, and no longer keeps the content of before the write.
    pub(super) fn write_content(&mut self, item: LocalItemId, finding: DiskFinding, file: &DiskContent, was_open_for_writing: bool, was_on_disk: bool) -> Result<(), UnresolvedReason> {
        match finding {
            DiskFinding::ContentChanged => {
                // Another content, its count raised: by the open that the stopped daemon
                // wrote, or by one written here with the close.
                let closed = LocalVersionChange::ClosedChanged { item, size: file.size, mtime: file.mtime, mtime_nsec: file.mtime_nsec };
                let changes = if was_open_for_writing { vec![closed] } else { vec![LocalVersionChange::OpenedForWriting { item }, closed] };
                self.item_store.apply_all(&changes).map_err(to_refused)?;
                if !was_on_disk {
                    self.item_store.set_content_presence(item, ContentPresence::OnDisk).map_err(to_refused)?;
                }
                Ok(())
            }
            DiskFinding::CopyLandedBeforeRow => self.item_store.set_content_presence(item, ContentPresence::OnDisk).map_err(to_refused),
            _ => Ok(()),
        }
    }

    /// `item`, which the folder shows nothing in any more, leaves the folder as `finding`
    /// says: an item of the cloud is not shown any more and keeps its binding, and the row
    /// of an item the cloud never had goes. `binding` is the item's as its row says it: a
    /// finding that would remove an item the cloud has is refused, and writes nothing.
    pub(super) fn take_from_folder(&mut self, item: LocalItemId, finding: DiskFinding, binding: ItemBinding) -> Result<(), UnresolvedReason> {
        match (finding, binding) {
            (DiskFinding::NotShownAnyMore, ItemBinding::Bound) => self.item_store.clear_local_and_synced_version(item),
            (DiskFinding::Removed, ItemBinding::Unbound) => self.item_store.apply(&LocalVersionChange::Removed { item }).map(|_| ()),
            (finding, binding) => Err(TreeError::Refused(format!("{finding:?} takes no item that is {binding:?} from the folder").into())),
        }
        .map_err(to_refused)
    }
}
