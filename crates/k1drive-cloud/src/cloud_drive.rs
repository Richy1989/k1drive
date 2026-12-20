//! One drive at a service, as the daemon asks it ([`CloudDrive`],
//! `docs/design/cloud-services.md` §3.1). Made for an account's drive with the account's
//! tokens, its `HttpClient`, its [`TransferPool`](crate::transfer_pool::TransferPool) and its
//! [`Reachability`](crate::reachability::Reachability), which every implementation reports
//! into; it holds no state of the folder.
//!
//! **State owned:** none here: an implementation's own (OneDrive's download addresses and
//! their cache).
//!
//! **Tested without the rest:** nothing to test: no function decides here.

use std::ffi::OsStr;
use std::sync::Weak;

use async_trait::async_trait;
use url::Url;

use crate::change_feed::{ChangeFeedFrom, ChangePage};
use crate::cloud_capabilities::CloudCapabilities;
use crate::cloud_error::CloudError;
use crate::cloud_item::{CloudItemId, CloudItemState, DriveId};
use crate::content_read::{ByteRange, ContentHasher, ContentRead};
use crate::drive_account::{CloudIdentity, Quota};
use crate::item_access::ItemShare;
use crate::item_extras::{FileRevision, PushChannel, RevisionId, Thumbnail, ThumbnailSize};
use crate::item_write::{ItemMove, UploadPartAnswer, UploadSession, UploadTarget, WriteKind, WritePrecondition};
use crate::known_folders::KnownFolders;
use crate::name_refusal::NameRefusal;
use crate::upload_part::UploadPart;

/// One drive at a service. Each write answers the item as the service has it after it.
#[async_trait]
pub trait CloudDrive: Send + Sync {
    /// What the service declares.
    fn capabilities(&self) -> &CloudCapabilities;
    /// Why the service would refuse `name`, before a request is spent on it.
    fn refuse_name(&self, name: &OsStr) -> Option<NameRefusal>;
    /// A hasher of the service's hash kind, for bytes from the content's start.
    fn content_hasher(&self) -> Box<dyn ContentHasher>;
    /// A hasher of the part of a content that begins at `offset`, to be combined with the
    /// others ([`ContentHasher::combine`]); `None` where the kind allows no part.
    fn content_hasher_at(&self, offset: u64) -> Option<Box<dyn ContentHasher>>;
    /// Whether `found` still is the item `precondition` describes, as a write of `kind` guarded
    /// with it would find it: what a step whose answer was lost reads of the item.
    fn meets_precondition(&self, found: &CloudItemState, precondition: &WritePrecondition, kind: WriteKind) -> bool;

    // Who the token reaches, and room.
    /// Who the token signs in as.
    async fn read_identity(&self) -> Result<CloudIdentity, CloudError>;
    /// The drive the token reaches, alone: one request, which each listing cycle asks.
    async fn read_drive_id(&self) -> Result<DriveId, CloudError>;
    async fn read_quota(&self) -> Result<Quota, CloudError>;

    // The change feed, and single items.
    /// Hands over what the folder knows of the drive, before its changes are read: for a service
    /// that finds them by comparing. Held weakly, for the store closes when the folder stops. A
    /// service with a feed of its own needs none.
    fn compare_with(&self, _known: Weak<dyn KnownFolders>) {}
    async fn read_changes(&self, from: &ChangeFeedFrom) -> Result<ChangePage, CloudError>;
    /// The feed of the folder `folder` and of what is below it, as [`read_changes`](Self::read_changes)
    /// is of the drive: the content of a shortcut's target (`docs/design/shared-folders.md` §3.4).
    /// The folder's own entry is in it, as a change of an item. Optional.
    async fn read_folder_changes(&self, _folder: &CloudItemId, _from: &ChangeFeedFrom) -> Result<ChangePage, CloudError> {
        Err(CloudError::Unsupported)
    }
    /// What the signed-in person may do with `item`, and whose it is: a shared folder's rights
    /// and owner (`docs/design/shared-folders.md` §3.6). Optional.
    async fn read_access(&self, _item: &CloudItemId) -> Result<ItemShare, CloudError> {
        Err(CloudError::Unsupported)
    }
    async fn read_item(&self, item: &CloudItemId) -> Result<CloudItemState, CloudError>;
    /// Recheck an outdated listing entry. Only services whose individual lookup can
    /// establish a deletion may return NotFound here.
    async fn reread_listed_item(&self, item: &CloudItemId) -> Result<CloudItemState, CloudError> {
        self.read_item(item).await
    }
    /// `found`, as just read, with a hash that is the service's own, of the bytes it has: asked
    /// before the hash is taken for proof that a content whose answer was lost arrived. For a
    /// service that keeps the hash a client told it, which may be of other bytes; the hash of the
    /// others is their own already.
    async fn confirm_content(&self, found: CloudItemState) -> Result<CloudItemState, CloudError> {
        Ok(found)
    }
    /// [`confirm_content`](Self::confirm_content) where `may_change` says whether a request may
    /// change something at the service now, if only the hash it keeps. It is asked again right
    /// before each such request, and while it answers no, only requests that change nothing are
    /// made. A service whose `confirm_content` changes something says so here.
    async fn confirm_content_while(&self, found: CloudItemState, may_change: &(dyn Fn() -> bool + Send + Sync)) -> Result<CloudItemState, CloudError> {
        let _ = may_change;
        self.confirm_content(found).await
    }
    /// The item under `name` in `parent`, `None` where there is none.
    async fn read_child(&self, parent: &CloudItemId, name: &str) -> Result<Option<CloudItemState>, CloudError>;

    // Bytes.
    /// `range` of the content the service has now, with what it says of that content.
    async fn read_content(&self, item: &CloudItemId, range: ByteRange) -> Result<ContentRead, CloudError>;
    /// `range` of the content, as cheaply as the service serves it: a program reads a file a
    /// piece at a time. The read may say nothing of the content.
    async fn read_content_range(&self, item: &CloudItemId, range: ByteRange) -> Result<ContentRead, CloudError>;
    /// Forgets what the drive keeps to serve `item`'s ranges, after a range whose bytes were
    /// not the content asked for: the next range is asked afresh.
    fn forget_content_range(&self, item: &CloudItemId);

    // Writes.
    /// An id the service makes a new item with, asked for before the item is made: the step
    /// keeps it with its request, makes the item with it, and reads a lost answer by it
    /// (`docs/design/google-drive.md` §3.2). `None`, with no request, where the service takes
    /// none (OneDrive).
    async fn request_item_id(&self) -> Result<Option<CloudItemId>, CloudError>;
    /// A new directory of `name` in `parent`, made with `requested_id` where the step asked for
    /// one ([`request_item_id`](Self::request_item_id)).
    async fn make_directory(&self, parent: &CloudItemId, name: &str, requested_id: Option<&CloudItemId>) -> Result<CloudItemState, CloudError>;
    /// An empty content sent whole: a new empty file, or an existing file emptied.
    async fn send_empty_file(&self, target: &UploadTarget, mtime: i64) -> Result<CloudItemState, CloudError>;
    async fn open_upload(&self, target: &UploadTarget, size: u64, mtime: i64) -> Result<UploadSession, CloudError>;
    /// `part` of `session`'s content, read while it is sent ([`UploadPart::reads`]), once.
    /// `target` is the one the session was opened for, given again with each part, after a
    /// restart too: a service that holds a write to its precondition by a read reads the item
    /// by it just before the last part (Google Drive); one that holds it in the request needs it
    /// not. A read that fails gives the request up: [`CloudError::UploadPartNotRead`].
    async fn send_upload_part(&self, target: &UploadTarget, session: &UploadSession, part: &UploadPart) -> Result<UploadPartAnswer, CloudError>;
    /// Where the session stands: the offset it expects next, or the item when it holds the
    /// whole content already (its last part went in, and the answer to it was lost).
    async fn read_upload_progress(&self, session: &UploadSession) -> Result<UploadPartAnswer, CloudError>;
    /// The session at `address` given up, where the service has a way to.
    async fn cancel_upload(&self, address: &str) -> Result<(), CloudError>;
    async fn move_item(&self, item: &CloudItemId, to: &ItemMove, precondition: &WritePrecondition) -> Result<CloudItemState, CloudError>;
    async fn remove_item(&self, item: &CloudItemId, precondition: &WritePrecondition) -> Result<(), CloudError>;
    /// A directory removed with all it holds, unguarded.
    async fn remove_directory(&self, item: &CloudItemId) -> Result<(), CloudError>;

    // Optional: `CloudError::Unsupported` where the service has none.
    async fn read_thumbnail(&self, item: &CloudItemId, size: ThumbnailSize) -> Result<Thumbnail, CloudError>;
    async fn list_revisions(&self, item: &CloudItemId) -> Result<Vec<FileRevision>, CloudError>;
    async fn restore_revision(&self, item: &CloudItemId, revision: &RevisionId, precondition: &WritePrecondition) -> Result<(), CloudError>;
    /// The item's page at the service, `None` where it gives none.
    async fn read_web_page(&self, item: &CloudItemId) -> Result<Option<Url>, CloudError>;
    /// The page of the drive's root folder, what the account's folder itself shows: one
    /// request, by the address the service gives its root. `None` where it gives none.
    async fn read_root_web_page(&self) -> Result<Option<Url>, CloudError>;
    async fn open_push_channel(&self) -> Result<Box<dyn PushChannel>, CloudError>;
}
