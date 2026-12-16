//! OneDrive as a cloud drive (`docs/design/cloud-services.md` §3): [`OneDrive`], the
//! `konedrive_cloud::CloudDrive` of one drive over Graph's client ([`DriveClient`]).
//!
//! **State owned:** the drive the token reaches, once read: an item whose answer names no
//! drive is of it, and it is read when an answer first needs it. The download address of
//! each item a program reads, and when it was given: Graph hands out an address that works
//! for about an hour, and a read of 32 KiB should not cost a request for one each time
//! ([`ADDRESS_KEPT`]).
//!
//! **Answers for:** the request of each operation (`crate::drive`), the guard it makes of a
//! precondition (`write_guard`), the state it makes of an answer (`item_state`), its error
//! (`answer_error`), and the notification socket (`notification_channel`). An expired
//! download address is asked again once, by each read; a thumbnail Graph will not make at
//! 512 pixels is asked at its own size `large`.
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

mod answer_error;
mod item_state;
mod notification_channel;
mod write_guard;

use std::collections::HashMap;
use std::ffi::OsStr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use bytes::Bytes;
use konedrive_cloud::{
    ByteRange, ByteRanges, CaseOnlyRename, ChangeCursor, ChangeFeedFrom, ChangePage, ChangePageEnd, CloudCapabilities, CloudDrive, CloudError, CloudIdentity, CloudItemId, CloudItemState, ContentHasher,
    ContentRead, ContentTag, DriveId, FileRevision, HashKind, ItemMove, NameFold, NameRefusal, NameRule, PushChannel, PushChannelOffer, Quota, QuotaState, RevisionId, Thumbnail, ThumbnailSize,
    UnfinishedUpload, UploadPartAnswer, UploadProgress, UploadSession, UploadTarget, WriteKind, WritePrecondition,
};
use url::Url;

use crate::drive::{self, ChunkOutcome, DeltaFrom, DeltaNext, DriveClient, DriveError, DriveItem, ItemChange, Status, CHUNK_SIZE};
use crate::quickxor::QuickXor;
use answer_error::{read_error, write_error};
use item_state::{to_change, to_item_state};
use notification_channel::NotificationChannel;
use write_guard::if_match;

/// What OneDrive declares (`docs/design/cloud-services.md` §4).
static CAPABILITIES: CloudCapabilities = CloudCapabilities {
    name_rule: NameRule::Unique(NameFold::LowerCaseComposed),
    hash_kind: HashKind::QuickXor,
    unfinished_upload: UnfinishedUpload::HoldsItsName,
    push_channel: PushChannelOffer::Offered,
    byte_ranges: ByteRanges::Served,
    case_only_rename: CaseOnlyRename::Direct,
    upload_part_size: CHUNK_SIZE,
};

/// How long a download address is used before a new one is asked for. Graph's last about an
/// hour; one that stops working sooner is asked for again at once.
const ADDRESS_KEPT: Duration = Duration::from_secs(30 * 60);

/// Graph's size of a thumbnail asked by its pixels: one that fits in a square of them.
const THUMBNAIL_FALLBACK: &str = "large";

/// One OneDrive drive: the account's own, which Graph's client reaches as `me/drive`.
pub struct OneDrive {
    client: DriveClient,
    /// The drive the token reaches, once read ([`known_drive`](Self::known_drive)).
    drive_id: OnceLock<DriveId>,
    addresses: Mutex<HashMap<String, (String, Instant)>>,
}

impl OneDrive {
    pub fn new(client: DriveClient) -> Self {
        Self { client, drive_id: OnceLock::new(), addresses: Mutex::default() }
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

    /// The file `id`, read afresh: what its content is, and where it is downloaded from.
    async fn read_file(&self, id: &str) -> Result<(DriveItem, String), CloudError> {
        let found = self.client.item(id).await.map_err(content_error)?;
        if found.deleted.is_some() || found.file.is_none() {
            return Err(CloudError::NotFound);
        }
        let address = match &found.download_url {
            Some(url) => url.clone(),
            None => self.client.content_url(id).await.map_err(content_error)?,
        };
        Ok((found, address))
    }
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

    async fn read_identity(&self) -> Result<CloudIdentity, CloudError> {
        let me = self.client.me().await.map_err(read_error)?;
        Ok(CloudIdentity { display_name: me.display_name, address: me.email })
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
        Ok(Quota { total: quota.total, used: quota.used, remaining: quota.remaining, state: QuotaState::parse(&quota.state) })
    }

    async fn read_changes(&self, from: &ChangeFeedFrom) -> Result<ChangePage, CloudError> {
        let from = match from {
            ChangeFeedFrom::Beginning => DeltaFrom::Start,
            ChangeFeedFrom::Cursor(cursor) => DeltaFrom::Link(cursor.as_str().to_owned()),
        };
        let page = self.client.delta(&from).await.map_err(read_error)?;
        let own = self.known_drive(page.items.iter().any(|item| item.deleted.is_none() && names_no_drive(item))).await?;
        let changes = page.items.iter().map(|item| to_change(item, own.as_ref())).collect::<Result<_, _>>().map_err(CloudError::Failed)?;
        let end = match page.next {
            DeltaNext::Page(link) => ChangePageEnd::NextPage(ChangeCursor::new(link)),
            DeltaNext::Done(link) => ChangePageEnd::UpToDate(ChangeCursor::new(link)),
        };
        Ok(ChangePage { changes, end })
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
            let (found, address) = self.read_file(item.as_str()).await?;
            match self.client.download(&address, range.from, range.end).await {
                Ok(download) => {
                    return Ok(ContentRead {
                        served_from: download.served_from,
                        size: found.size,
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
                    let (_, address) = self.read_file(id).await?;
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
        let guard = guard_of(target);
        let sent = self.client.upload_empty(to_graph_target(target, &guard), mtime).await.map_err(write_error)?;
        self.written_state(&sent).await
    }

    async fn open_upload(&self, target: &UploadTarget, size: u64, mtime: i64) -> Result<UploadSession, CloudError> {
        let guard = guard_of(target);
        let opened = self.client.create_upload_session(to_graph_target(target, &guard), mtime).await.map_err(write_error)?;
        Ok(UploadSession { address: opened.url, expires_at: opened.expires, size: Some(size) })
    }

    /// The session holds the target's precondition by itself: OneDrive refuses the last part into
    /// an item whose content changed since the session opened (`docs/design/writes.md` §4.3).
    async fn send_upload_part(&self, _target: &UploadTarget, session: &UploadSession, offset: u64, size: u64, part: Bytes) -> Result<UploadPartAnswer, CloudError> {
        match self.client.upload_chunk(&session.address, offset, size, part.to_vec()).await.map_err(write_error)? {
            ChunkOutcome::More(progress) => Ok(UploadPartAnswer::More(UploadProgress { next_offset: progress.next, expires_at: progress.expires })),
            ChunkOutcome::Done(answer) => Ok(UploadPartAnswer::Done(Box::new(self.written_state(&answer).await?))),
        }
    }

    async fn read_upload_progress(&self, session: &UploadSession) -> Result<UploadProgress, CloudError> {
        let progress = self.client.upload_status(&session.address).await.map_err(write_error)?;
        Ok(UploadProgress { next_offset: progress.next, expires_at: progress.expires })
    }

    async fn cancel_upload(&self, session: &UploadSession) -> Result<(), CloudError> {
        self.client.cancel_upload(&session.address).await.map_err(write_error)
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

/// The page `item`'s answer gives, `None` for none or one that is no address.
fn web_page_of(item: DriveItem) -> Option<Url> {
    item.web_url.filter(|address| !address.is_empty()).and_then(|address| Url::parse(&address).ok())
}

/// Whether `item`'s answer names no drive it is in: the root's, and an answer of a write.
fn names_no_drive(item: &DriveItem) -> bool {
    item.parent_reference.as_ref().and_then(|parent| parent.drive_id.as_ref()).is_none()
}

/// What a content sent into `target` is guarded with: nothing for a new file.
fn guard_of(target: &UploadTarget) -> String {
    match target {
        UploadTarget::NewFile { .. } => String::new(),
        UploadTarget::Existing { precondition, .. } => if_match(precondition, WriteKind::Content),
    }
}

/// `target` as Graph's client names it, `guard` its `If-Match`.
fn to_graph_target<'a>(target: &'a UploadTarget, guard: &'a str) -> drive::UploadTarget<'a> {
    match target {
        UploadTarget::NewFile { parent, name, .. } => drive::UploadTarget::New { parent_id: parent.as_str(), name },
        UploadTarget::Existing { item, .. } => drive::UploadTarget::Existing { id: item.as_str(), if_match: guard },
    }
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
