//! OneDrive as a cloud drive (`docs/design/cloud-services.md` §3): [`OneDrive`], the
//! `k1drive_cloud::CloudDrive` of one drive over Graph's client ([`DriveClient`]).
//!
//! **State owned:** the drive the token reaches, once read: an item whose answer names no
//! drive is of it, and it is read when an answer first needs it. The address of who signed in,
//! once read: a shared folder's rights are the permissions that name it. The download address of
//! each item a program reads, and when it was given: Graph hands out an address that works
//! for about an hour, and a read of 32 KiB should not cost a request for one each time
//! ([`ADDRESS_KEPT`]).
//!
//! **Answers for:** the request of each operation and the guard of its precondition
//! (`crate::drive`), the state it makes of an answer (`item_state`), its error
//! (`answer_error`), and the notification socket (`notification_channel`). An expired
//! download address is asked again once, by each read; a thumbnail Graph will not make at
//! 512 pixels is asked at its own size `large`. A OneNote notebook is a file whose content is a
//! web link to its page, made here (`web_link`): Graph is asked for no content of it.
//!
//! **Tested without the rest**, against wiremock, an operation each:
// test: the_drive_and_who_signed_in_are_read_from_graph
// test: a_page_of_the_feed_is_its_changes_and_where_it_goes_on
// test: an_item_is_read_by_its_id_and_by_its_name_and_none_is_nothing_there
// test: a_content_is_read_with_its_tag_and_hash_and_an_expired_address_is_asked_again
// test: a_range_is_read_from_the_address_kept_and_one_that_fails_is_asked_afresh
// test: each_write_is_guarded_as_its_kind_says_and_answers_the_items_state
// test: a_write_whose_drive_cannot_be_read_after_it_is_uncertain
// test: an_upload_goes_by_parts_and_says_where_the_session_stands
// test: a_refused_write_is_its_cloud_error
// test: a_thumbnail_refused_at_512_pixels_is_asked_at_graphs_large_size
// test: a_files_revisions_are_listed_and_one_is_restored_guarded
// test: an_items_page_and_the_roots_are_each_one_request
// test: a_notebook_is_read_as_the_file_that_opens_it_and_moved_and_removed_as_any_item
// test: the_kind_of_account_is_its_own_drives_type
// test: a_drive_by_its_id_is_asked_under_its_own_address
// test: a_folders_feed_is_its_delta_with_the_shortcuts_header
// test: an_items_access_is_what_the_permissions_naming_the_person_allow

mod answer_error;
mod item_state;
mod notification_channel;
mod web_link;

use std::collections::HashMap;
use std::ffi::OsStr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use k1drive_cloud::{
    AccountKind, ByteRange, ItemAccess, ItemShare, ByteRanges, CaseOnlyRename, ChangeCursor, ChangeFeedFrom, ChangePage, ChangePageEnd, CloudCapabilities, CloudDrive, CloudError, CloudIdentity, CloudItemId, CloudItemState, ContentHasher,
    ContentRead, ContentTag, DriveId, FileRevision, HashKind, ItemMove, NameFold, NameRefusal, NameRule, PushChannel, PushChannelOffer, Quota, QuotaState, RevisionId, Thumbnail, ThumbnailSize,
    UnfinishedUpload, UploadPart, UploadPartAnswer, UploadSession, UploadTarget, WriteKind, WritePrecondition,
};
use url::Url;

use crate::drive::item::valid_size;
use crate::drive::{self, if_match, DeltaFrom, DeltaNext, DeltaPage, DriveAddress, DriveClient, DriveError, DriveItem, FragmentOutcome, ItemChange, Permission, Status, FRAGMENT_SIZE};
use crate::quickxor::QuickXor;
use answer_error::{folder_read_error, read_error, write_error};
use item_state::{to_change, to_item_state};
use notification_channel::NotificationChannel;

/// What OneDrive declares (`docs/design/cloud-services.md` §4).
static CAPABILITIES: CloudCapabilities = CloudCapabilities {
    name_rule: NameRule::Unique(NameFold::LowerCaseComposed),
    hash_kind: HashKind::QuickXor,
    unfinished_upload: UnfinishedUpload::HoldsItsName,
    push_channel: PushChannelOffer::Offered,
    byte_ranges: ByteRanges::Served,
    case_only_rename: CaseOnlyRename::Direct,
    upload_part_size: FRAGMENT_SIZE,
};

/// How long a download address is used before a new one is asked for. Graph's last about an
/// hour; one that stops working sooner is asked for again at once.
const ADDRESS_KEPT: Duration = Duration::from_secs(30 * 60);

/// Graph's size of a thumbnail asked by its pixels: one that fits in a square of them.
const THUMBNAIL_FALLBACK: &str = "large";

/// One OneDrive drive the account's token reaches: its own, which Graph's client reaches as
/// `me/drive`, or another by its id (`drives/{id}`, `docs/design/account-drives.md` §2.1).
pub struct OneDrive {
    client: DriveClient,
    /// The drive's id: a drive by its id has it from the start; the own drive's is read once
    /// ([`known_drive`](Self::known_drive)).
    drive_id: OnceLock<DriveId>,
    addresses: Mutex<HashMap<String, (String, Instant)>>,
    /// The address of who signed in, read when a shared folder's rights are first asked.
    signed_in_address: OnceLock<String>,
}

impl OneDrive {
    pub fn new(client: DriveClient) -> Self {
        let drive_id = OnceLock::new();
        if let DriveAddress::ById(id) = client.address() {
            let _ = drive_id.set(id.clone());
        }
        Self { client, drive_id, addresses: Mutex::default(), signed_in_address: OnceLock::new() }
    }

    /// The changes a page of a delta says, and where it goes on.
    async fn change_page_of(&self, page: DeltaPage) -> Result<ChangePage, CloudError> {
        let own = self.known_drive(page.items.iter().any(|item| item.deleted.is_none() && names_no_drive(item))).await?;
        let changes = page.items.iter().map(|item| to_change(item, own.as_ref())).collect::<Result<_, _>>().map_err(CloudError::Failed)?;
        let end = match page.next {
            DeltaNext::Page(link) => ChangePageEnd::NextPage(ChangeCursor::new(link)),
            DeltaNext::Done(link) => ChangePageEnd::UpToDate(ChangeCursor::new(link)),
        };
        Ok(ChangePage { changes, end })
    }

    /// Who signed in, by the address `/me` gives: read once.
    async fn signed_in_address(&self) -> Result<String, CloudError> {
        if let Some(address) = self.signed_in_address.get() {
            return Ok(address.clone());
        }
        let me = self.client.me().await.map_err(read_error)?;
        Ok(self.signed_in_address.get_or_init(|| me.email).clone())
    }

    /// The drive an item that names none is of: the token's, read when an answer first
    /// needs it (`is_needed`, [`names_no_drive`]); `None` while none needed it.
    async fn known_drive(&self, is_needed: bool) -> Result<Option<DriveId>, CloudError> {
        match self.drive_id.get() {
            Some(id) => Ok(Some(id.clone())),
            None if is_needed => self.read_drive_id().await.map(Some),
            None => Ok(None),
        }
    }

    /// The state `answer` says, as a write's answer: one that cannot be read leaves the
    /// write's fate to be read, and so does a read of the drive it needs that fails, for the
    /// write is done whatever that read answers.
    async fn written_state(&self, answer: &DriveItem) -> Result<CloudItemState, CloudError> {
        let own = self.known_drive(names_no_drive(answer)).await.map_err(|error| CloudError::Transient(format!("the drive of the written item could not be read: {error}")))?;
        to_item_state(answer, own.as_ref()).map_err(CloudError::Transient)
    }

    /// The item `id` as a read sees it: removed is not there.
    async fn read_state(&self, found: DriveItem) -> Result<CloudItemState, CloudError> {
        if found.deleted.is_some() {
            return Err(CloudError::NotFound);
        }
        let own = self.known_drive(names_no_drive(&found)).await?;
        to_item_state(&found, own.as_ref()).map_err(CloudError::Failed)
    }

    /// The file `id`, read afresh: what its content is, and where that is served from.
    async fn read_file(&self, id: &str) -> Result<(DriveItem, ContentSource), CloudError> {
        let found = self.client.item(id).await.map_err(content_error)?;
        if found.deleted.is_some() {
            return Err(CloudError::NotFound);
        }
        if let Some(page) = web_link::page_of(&found).map(str::to_owned) {
            return Ok((found, ContentSource::WebLink { page }));
        }
        if found.file.is_none() {
            return Err(CloudError::NotFound);
        }
        let address = match &found.download_url {
            Some(url) => url.clone(),
            None => self.client.content_url(id).await.map_err(content_error)?,
        };
        Ok((found, ContentSource::Download { address }))
    }
}

/// Where the content of a file is served from.
enum ContentSource {
    /// Graph, from this address, which works for about an hour.
    Download { address: String },
    /// Nowhere: the file is a OneNote notebook, and its content a web link to `page`.
    WebLink { page: String },
}

/// The bytes in `range` of the web link to `page` that the notebook `found` is.
fn read_web_link(found: &DriveItem, page: &str, range: ByteRange) -> ContentRead {
    k1drive_cloud::web_link::read(page, range, found.mtime(), &mut QuickXor::new())
}

#[async_trait]
impl CloudDrive for OneDrive {
    fn capabilities(&self) -> &CloudCapabilities {
        &CAPABILITIES
    }

    fn refuse_name(&self, name: &OsStr) -> Option<NameRefusal> {
        crate::names::refuse_name(name)
    }

    fn content_hasher(&self) -> Box<dyn ContentHasher> {
        Box::new(QuickXor::new())
    }

    fn content_hasher_at(&self, offset: u64) -> Option<Box<dyn ContentHasher>> {
        Some(Box::new(QuickXor::at(offset)))
    }

    fn meets_precondition(&self, found: &CloudItemState, precondition: &WritePrecondition, kind: WriteKind) -> bool {
        precondition.is_met_by(found, kind)
    }

    /// `GET /me`, then the `driveType` of the account's own drive, whatever drive this is: the
    /// kind of account (`docs/design/account-drives.md` §2.1). A type that cannot be read, or one
    /// of no account, says no kind; who signed in is read all the same. After `/me`, not beside
    /// it: a `/me` that fails sends no other request, so none goes on to renew a rejected token
    /// once the account was signed out.
    async fn read_identity(&self) -> Result<CloudIdentity, CloudError> {
        let me = self.client.me().await.map_err(read_error)?;
        let kind = self.client.own_drive_type().await.ok().and_then(|drive_type| account_kind_of(&drive_type));
        Ok(CloudIdentity { display_name: me.display_name, address: me.email, kind })
    }

    async fn read_drive_id(&self) -> Result<DriveId, CloudError> {
        let id = self.client.drive_id().await.map_err(read_error)?;
        let id = DriveId::new(id).ok_or_else(|| CloudError::Failed("Microsoft Graph did not say which drive this is".into()))?;
        // The first one read is the drive's: a token that reaches another drive later is
        // another account's, which the listing finds by this very read.
        let _ = self.drive_id.set(id.clone());
        Ok(id)
    }

    async fn read_quota(&self) -> Result<Quota, CloudError> {
        let quota = self.client.quota().await.map_err(read_error)?;
        Ok(Quota {
            total: quota.total,
            used: quota.used,
            remaining: quota.remaining,
            state: QuotaState::parse(&quota.state),
            in_recycle_bin: quota.deleted,
            // OneDrive says nothing of what its other services take.
            in_other_services: None,
        })
    }

    async fn read_changes(&self, from: &ChangeFeedFrom) -> Result<ChangePage, CloudError> {
        let page = self.client.delta(&delta_from(from)).await.map_err(read_error)?;
        self.change_page_of(page).await
    }

    async fn read_folder_changes(&self, folder: &CloudItemId, from: &ChangeFeedFrom) -> Result<ChangePage, CloudError> {
        let page = self.client.folder_delta(folder.as_str(), &delta_from(from)).await.map_err(folder_read_error)?;
        self.change_page_of(page).await
    }

    async fn read_access(&self, item: &CloudItemId) -> Result<ItemShare, CloudError> {
        let permissions = self.client.permissions(item.as_str()).await.map_err(folder_read_error)?;
        let access = decide_item_access(&permissions, &self.signed_in_address().await?);
        Ok(ItemShare { access, owner: find_owner_name(&permissions) })
    }

    async fn read_item(&self, item: &CloudItemId) -> Result<CloudItemState, CloudError> {
        let found = self.client.item(item.as_str()).await.map_err(read_error)?;
        self.read_state(found).await
    }

    async fn read_child(&self, parent: &CloudItemId, name: &str) -> Result<Option<CloudItemState>, CloudError> {
        match self.client.child(parent.as_str(), name).await {
            Ok(found) => match self.read_state(found).await {
                Err(CloudError::NotFound) => Ok(None),
                read => read.map(Some),
            },
            Err(DriveError::NotFound) => Ok(None),
            Err(e) => Err(read_error(e)),
        }
    }

    async fn read_content(&self, item: &CloudItemId, range: ByteRange) -> Result<ContentRead, CloudError> {
        let mut is_fresh_address = false;
        loop {
            let (found, source) = self.read_file(item.as_str()).await?;
            let address = match source {
                ContentSource::Download { address } => address,
                ContentSource::WebLink { page } => return Ok(read_web_link(&found, &page, range)),
            };
            match self.client.download(&address, range.from, range.end).await {
                Ok(download) => {
                    return Ok(ContentRead {
                        served_from: download.served_from,
                        size: valid_size(found.size),
                        mtime: found.mtime(),
                        content_tag: found.c_tag.clone().map(ContentTag::new),
                        hash: item_state::content_hash_of(&found),
                        stream: download.stream,
                    })
                }
                // An address lives about an hour: a fresh one, once.
                Err(DriveError::UrlExpired) if !is_fresh_address => is_fresh_address = true,
                Err(e) => return Err(content_error(e)),
            }
        }
    }

    async fn read_content_range(&self, item: &CloudItemId, range: ByteRange) -> Result<ContentRead, CloudError> {
        let id = item.as_str();
        let remembered = || crate::lock(&self.addresses).get(id).filter(|(_, since)| since.elapsed() < ADDRESS_KEPT).map(|(address, _)| address.clone());
        // The remembered address first; when it does not serve, a fresh one, once.
        for address in [remembered(), None] {
            let (address, is_fresh) = match address {
                Some(address) => (address, false),
                None => {
                    let (found, source) = self.read_file(id).await?;
                    let address = match source {
                        ContentSource::Download { address } => address,
                        ContentSource::WebLink { page } => return Ok(read_web_link(&found, &page, range)),
                    };
                    crate::lock(&self.addresses).insert(id.to_owned(), (address.clone(), Instant::now()));
                    (address, true)
                }
            };
            match self.client.download(&address, range.from, range.end).await {
                Ok(download) => return Ok(ContentRead { served_from: download.served_from, size: None, mtime: 0, content_tag: None, hash: None, stream: download.stream }),
                Err(e) if is_fresh => return Err(content_error(e)),
                Err(_) => self.forget_content_range(item),
            }
        }
        Err(CloudError::Transient(format!("no download address of {id} served")))
    }

    fn forget_content_range(&self, item: &CloudItemId) {
        crate::lock(&self.addresses).remove(item.as_str());
    }

    /// Graph makes every id itself.
    async fn request_item_id(&self) -> Result<Option<CloudItemId>, CloudError> {
        Ok(None)
    }

    /// `requested_id` is never one: [`request_item_id`](Self::request_item_id) gives none.
    async fn make_directory(&self, parent: &CloudItemId, name: &str, _requested_id: Option<&CloudItemId>) -> Result<CloudItemState, CloudError> {
        let made = self.client.create_folder(parent.as_str(), name).await.map_err(write_error)?;
        self.written_state(&made).await
    }

    async fn send_empty_file(&self, target: &UploadTarget, mtime: i64) -> Result<CloudItemState, CloudError> {
        let sent = self.client.upload_empty(target, mtime).await.map_err(write_error)?;
        self.written_state(&sent).await
    }

    async fn open_upload(&self, target: &UploadTarget, size: u64, mtime: i64) -> Result<UploadSession, CloudError> {
        self.client.create_upload_session(target, size, mtime).await.map_err(write_error)
    }

    /// The session holds the target's precondition by itself: OneDrive refuses the last part into
    /// an item whose content changed since the session opened (`docs/design/writes.md` §4.3).
    async fn send_upload_part(&self, _target: &UploadTarget, session: &UploadSession, part: &UploadPart) -> Result<UploadPartAnswer, CloudError> {
        match self.client.send_fragment(session, part).await.map_err(write_error)? {
            FragmentOutcome::More(progress) => Ok(UploadPartAnswer::More(progress)),
            FragmentOutcome::Done(answer) => Ok(UploadPartAnswer::Done(Box::new(self.written_state(&answer).await?))),
        }
    }

    /// Never `Done`: OneDrive ends a session at its last part, and a session ended is gone
    /// (`UploadSessionEnded`).
    async fn read_upload_progress(&self, session: &UploadSession) -> Result<UploadPartAnswer, CloudError> {
        Ok(UploadPartAnswer::More(self.client.upload_status(&session.address).await.map_err(write_error)?))
    }

    async fn cancel_upload(&self, address: &str) -> Result<(), CloudError> {
        self.client.cancel_upload(address).await.map_err(write_error)
    }

    async fn move_item(&self, item: &CloudItemId, to: &ItemMove, precondition: &WritePrecondition) -> Result<CloudItemState, CloudError> {
        let change = ItemChange { name: to.name.as_deref(), parent_id: to.parent.as_ref().map(CloudItemId::as_str), modified: to.mtime };
        let moved = self.client.update_item(item.as_str(), &if_match(precondition, WriteKind::Item), &change).await.map_err(write_error)?;
        self.written_state(&moved).await
    }

    async fn remove_item(&self, item: &CloudItemId, precondition: &WritePrecondition) -> Result<(), CloudError> {
        self.client.delete_item(item.as_str(), &if_match(precondition, WriteKind::Item)).await.map_err(write_error)
    }

    async fn remove_directory(&self, item: &CloudItemId) -> Result<(), CloudError> {
        self.client.delete_folder(item.as_str()).await.map_err(write_error)
    }

    async fn read_thumbnail(&self, item: &CloudItemId, size: ThumbnailSize) -> Result<Thumbnail, CloudError> {
        let pixels = format!("c{0}x{0}", size.pixels);
        let mut answer = self.client.thumbnail(item.as_str(), &pixels).await;
        // Graph answers 406 at a size it will not make for some items: its own size, scaled
        // down by the caller as any other.
        if matches!(answer, Ok(drive::Thumbnail::Refused(Status::NOT_ACCEPTABLE))) {
            answer = self.client.thumbnail(item.as_str(), THUMBNAIL_FALLBACK).await;
        }
        match answer.map_err(read_error)? {
            drive::Thumbnail::Image(bytes) => Ok(Thumbnail::Image(bytes)),
            drive::Thumbnail::None => Ok(Thumbnail::None),
            drive::Thumbnail::Refused(status) => Ok(Thumbnail::Refused(status.to_string())),
        }
    }

    async fn list_revisions(&self, item: &CloudItemId) -> Result<Vec<FileRevision>, CloudError> {
        let revisions = self.client.list_revisions(item.as_str()).await.map_err(read_error)?;
        Ok(revisions.into_iter().map(|revision| FileRevision { id: RevisionId::new(revision.id), modified_at: revision.modified_at, modified_by: revision.modified_by, size: revision.size }).collect())
    }

    async fn restore_revision(&self, item: &CloudItemId, revision: &RevisionId, precondition: &WritePrecondition) -> Result<(), CloudError> {
        self.client.restore_revision(item.as_str(), revision.as_str(), &if_match(precondition, WriteKind::Item)).await.map_err(write_error)
    }

    async fn read_web_page(&self, item: &CloudItemId) -> Result<Option<Url>, CloudError> {
        let found = self.client.item(item.as_str()).await.map_err(read_error)?;
        Ok(web_page_of(found))
    }

    async fn read_root_web_page(&self) -> Result<Option<Url>, CloudError> {
        let root = self.client.root_item().await.map_err(read_error)?;
        Ok(web_page_of(root))
    }

    async fn open_push_channel(&self) -> Result<Box<dyn PushChannel>, CloudError> {
        let channel = NotificationChannel::open(&self.client).await.map_err(CloudError::Transient)?;
        Ok(Box::new(channel))
    }
}

/// Where a delta of Graph starts, for a read of the feed from `from`.
fn delta_from(from: &ChangeFeedFrom) -> DeltaFrom {
    match from {
        ChangeFeedFrom::Beginning => DeltaFrom::Start,
        ChangeFeedFrom::Cursor(cursor) => DeltaFrom::Link(cursor.as_str().to_owned()),
    }
}

/// What the person whose address is `address` may do with an item whose permissions are
/// `permissions`: what the ones that name them allow, `write` and `owner` being a right to
/// change it; [`ItemAccess::Unknown`] when none names them, as for a link anyone may open.
/// Addresses are compared without their letters' case.
fn decide_item_access(permissions: &[Permission], address: &str) -> ItemAccess {
    let naming = permissions.iter().filter(|permission| !address.is_empty() && permission.addresses.iter().any(|named| named.eq_ignore_ascii_case(address)));
    let mut access = ItemAccess::Unknown;
    for permission in naming {
        if permission.roles.iter().any(|role| role == "write" || role == "owner") {
            return ItemAccess::Write;
        }
        access = ItemAccess::Read;
    }
    access
}

/// The name of the owner of an item whose permissions are `permissions`: the first name the one
/// with the role `owner` gives.
fn find_owner_name(permissions: &[Permission]) -> Option<String> {
    permissions.iter().filter(|permission| permission.roles.iter().any(|role| role == "owner")).find_map(|permission| permission.names.first().cloned())
}

/// The kind of account whose own drive is of `drive_type`: `personal`, or `business` for a work or
/// school account; a library's type (`documentLibrary`) and any other is no account's.
fn account_kind_of(drive_type: &str) -> Option<AccountKind> {
    match drive_type {
        "personal" => Some(AccountKind::Personal),
        "business" => Some(AccountKind::Organization),
        _ => None,
    }
}

/// The page `item`'s answer gives, `None` for none or one that is no address.
fn web_page_of(item: DriveItem) -> Option<Url> {
    item.web_url.filter(|address| !address.is_empty()).and_then(|address| Url::parse(&address).ok())
}

/// Whether `item`'s answer names no drive it is in: the root's, and an answer of a write.
fn names_no_drive(item: &DriveItem) -> bool {
    item.parent_reference.as_ref().and_then(|parent| parent.drive_id.as_ref()).is_none()
}

/// What a read of a content that failed with `error` leaves: a `429` or `503` that kept
/// coming is the account's wait, which Graph's client has waited out as far as it does and
/// told the pool, so none is named; anything else is as any read's.
fn content_error(error: DriveError) -> CloudError {
    match error.status().map(|status| status.code()) {
        Some(429 | 503) => CloudError::Throttled { retry_after: None },
        _ => read_error(error),
    }
}

#[cfg(test)]
mod tests;
