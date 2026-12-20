//! One interface for cloud drive services (`docs/design/cloud-services.md`): what the daemon
//! asks of a drive ([`CloudDrive`]), in the types it asks and is answered in, what a service
//! declares of itself ([`CloudCapabilities`]) and how a request fails ([`CloudError`]); and
//! the account's parts every implementation reports into, the transfer pool and whether the
//! service answers; and which services are built in. No network: each service's
//! implementation is a crate of its own (`k1drive-onedrive`, `k1drive-google-drive`).
//!
//! By module:
//!
//! - [`cloud_drive`]: the interface.
//! - [`cloud_item`]: an item's identity, state, content, tags and placement.
//! - [`change_feed`]: the drive's feed of changes.
//! - [`known_folders`]: what the folder knows of the drive, for a service without such a feed.
//! - [`content_read`]: a read of bytes, and the hash of a content.
//! - [`item_write`]: what a write carries and answers.
//! - [`item_access`]: what the signed-in person may do with an item.
//! - [`upload_part`]: a part of an upload, read from its content while it is sent.
//! - [`drive_account`]: who a drive is, and its quota.
//! - [`item_extras`]: thumbnails, revisions, the channel that says the drive changed.
//! - [`name_refusal`], [`cloud_error`], [`cloud_capabilities`].
//! - [`web_link`]: an item with no bytes of its own, shown as an HTML file that opens its page.
//! - [`cloud_service`]: the services built in, and what a sign-in to each needs.
//! - [`transfer_pool`]: how many requests an account has in flight.
//! - [`reachability`]: whether the service answers the account's requests.
//! - [`timestamps`]: the times an answer carries, as text.
//!
//! What only tests need (a pool that starts at a given size) is built with the feature
//! `testing`, and in this crate's own tests.

pub mod change_feed;
pub mod cloud_capabilities;
pub mod cloud_drive;
pub mod cloud_error;
pub mod cloud_item;
pub mod cloud_service;
pub mod content_read;
pub mod drive_account;
pub mod item_access;
pub mod item_extras;
pub mod item_write;
pub mod known_folders;
pub mod name_refusal;
pub mod reachability;
pub mod timestamps;
pub mod transfer_pool;
pub mod upload_part;
pub mod web_link;

pub use change_feed::{ChangeCursor, ChangeFeedFrom, ChangePage, ChangePageEnd, CloudChange};
pub use cloud_capabilities::{ByteRanges, CaseOnlyRename, CloudCapabilities, HashKind, NameFold, NameRule, PushChannelOffer, UnfinishedUpload};
pub use cloud_drive::CloudDrive;
pub use cloud_error::{CloudError, MAX_RETRY_AFTER};
pub use cloud_service::{CloudService, Registration, SignInRule, Use};
pub use cloud_item::{CloudContent, CloudItemId, CloudItemKind, CloudItemReference, CloudItemState, ContentHash, ContentTag, DriveId, ItemTag, Placement, SkipReason};
pub use content_read::{ByteRange, ContentHasher, ContentRead};
pub use drive_account::{AccountKind, CloudIdentity, Quota, QuotaState};
pub use item_access::{ItemAccess, ItemShare};
pub use item_extras::{FileRevision, PushChannel, PushHeard, RevisionId, Thumbnail, ThumbnailSize};
pub use item_write::{ItemMove, UploadPartAnswer, UploadProgress, UploadSession, UploadTarget, WriteGuard, WriteKind, WritePrecondition};
pub use known_folders::{KnownChild, KnownFolder, KnownFolders, KnownRoot, LeftOut, ServerState};
pub use name_refusal::NameRefusal;
pub use upload_part::{ContentNotRead, UploadContent, UploadPart};

/// `mutex`, locked; also after a holder of it panicked. What is done under a lock of this
/// crate is one assignment or one reading, so the data is whole either way.
pub(crate) fn lock<T: ?Sized>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
