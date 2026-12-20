//! Nextcloud as a cloud drive: [`NextcloudDrive`], the `k1drive_cloud::CloudDrive` of one
//! person's files over the server's WebDAV ([`WebDavClient`]).
//!
//! What reads is here; what changes something at the server is in `writing`.
//!
//! **State owned:** the drive's id, once read; the reading of its changes (`change_feed`); and
//! where the files read a piece at a time are, with the tag of the content being read.
//!
//! **Answers for:** the server is asked by path, and the folder knows items by id. A path is
//! believed only when the item there has the id asked for; else the item is looked for by its id
//! ([`locate`](NextcloudDrive::locate)). Only the search by its id says that it is not there: one
//! that moves while it is looked for is asked for again later. Bytes are given only of the content that was asked for,
//! by its tag.
//!
//! **Tested without the rest**, against the fake server:
// test: who_is_signed_in_and_how_full_the_drive_is
// test: an_item_is_found_by_its_id_wherever_it_moved
// test: another_item_at_the_path_is_not_taken_for_the_one_asked_for
// test: a_child_is_read_by_its_name
// test: a_content_is_read_with_what_tells_it
// test: pieces_of_a_file_are_read_from_where_it_is_now
// test: a_small_picture_is_read_where_the_server_makes_one
// test: an_item_that_moves_as_it_is_read_is_not_gone
// test: an_item_is_not_read_from_a_server_put_back_from_a_backup
// test: a_failed_search_is_no_evidence_of_deletion
// test: an_outdated_item_missing_by_id_waits_for_a_folder_listing

mod change_feed;
mod item_state;
mod writing;

use std::collections::HashMap;
use std::ffi::OsStr;
use std::sync::{Mutex, OnceLock, Weak};

use async_trait::async_trait;
use k1drive_cloud::{
    ByteRange, ByteRanges, CaseOnlyRename, ChangeFeedFrom, ChangePage, CloudCapabilities, CloudDrive, CloudError, CloudIdentity, CloudItemId, CloudItemState, ContentHasher, ContentRead, ContentTag,
    DriveId, FileRevision, HashKind, ItemMove, KnownFolders, NameFold, NameRefusal, NameRule, PushChannel, PushChannelOffer, Quota, QuotaState, RevisionId, Thumbnail, ThumbnailSize, UnfinishedUpload, UploadPart,
    UploadPartAnswer, UploadSession, UploadTarget, WriteKind, WritePrecondition,
};
use url::Url;

use crate::sha1_hasher::Sha1Hasher;
use crate::webdav::multistatus::{DavEntry, DavKind};
use crate::webdav::WebDavClient;
use change_feed::ChangeFeed;
use item_state::to_item_state;

/// What Nextcloud declares. A server tells `A` and `a` apart on most disks and not on all:
/// the cautious rule foresees, and two names the server has that fold to one are shown as two.
static CAPABILITIES: CloudCapabilities = CloudCapabilities {
    name_rule: NameRule::Unique(NameFold::LowerCaseComposed),
    hash_kind: HashKind::Sha1,
    unfinished_upload: UnfinishedUpload::HoldsNothing,
    push_channel: PushChannelOffer::NotOffered,
    byte_ranges: ByteRanges::Served,
    case_only_rename: CaseOnlyRename::Direct,
    upload_part_size: writing::PART_SIZE,
};

/// 16 random digits, for a name no other has.
fn random_name() -> Result<String, CloudError> {
    let mut random = [0u8; 8];
    getrandom::fill(&mut random).map_err(|e| CloudError::Failed(format!("no random number: {e}")))?;
    Ok(format!("{:016x}", u64::from_le_bytes(random)))
}

/// The item is at the server, and not where the server just said it is.
fn moving() -> CloudError {
    CloudError::Transient("the item moved at the server while it was read".into())
}

/// How many files read a piece at a time are kept in mind.
const MAX_OPEN_READS: usize = 256;

/// Who takes the hash of the bytes the server has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HashBy {
    /// The server, which keeps it in place of the one it was told; where it takes none, it is taken
    /// here.
    Server,
    /// This computer, of a download: nothing changes at the server.
    Download,
}

/// An item where it is now.
struct Located {
    path: String,
    entry: DavEntry,
}

/// One person's files at a Nextcloud server.
pub struct NextcloudDrive {
    client: WebDavClient,
    id: OnceLock<DriveId>,
    feed: ChangeFeed,
    /// The path and the tag each file read a piece at a time has.
    open_reads: Mutex<HashMap<String, (String, String)>>,
}

impl NextcloudDrive {
    pub fn new(client: WebDavClient) -> Self {
        Self { client, id: OnceLock::new(), feed: ChangeFeed::default(), open_reads: Mutex::default() }
    }

    async fn drive_id(&self) -> Result<DriveId, CloudError> {
        match self.id.get() {
            Some(id) => Ok(id.clone()),
            None => self.read_drive_id().await,
        }
    }

    /// The item `id`, read where it was last seen, or looked for by its id.
    async fn locate(&self, id: &CloudItemId) -> Result<Located, CloudError> {
        let last_path = self.feed.last_path_of(id).await?;
        let id = id.as_str();
        if let Some(path) = last_path {
            if let Some(found) = self.read_at(path, id).await? {
                return Ok(found);
            }
        }
        match self.client.find_path(id).await? {
            Some(path) => self.read_at(path, id).await?.ok_or_else(moving),
            None => Err(CloudError::NotFound),
        }
    }

    /// The item at `path` if it is `id`.
    async fn read_at(&self, path: String, id: &str) -> Result<Option<Located>, CloudError> {
        match self.client.read_entry(&path).await {
            Ok(entry) if entry.id == id => Ok(Some(Located { path, entry })),
            Ok(_) | Err(CloudError::NotFound) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The state of `found`, its folder's id read at its path.
    async fn state_of(&self, found: &Located) -> Result<CloudItemState, CloudError> {
        let drive = self.drive_id().await?;
        if found.path.is_empty() {
            return Ok(to_item_state(&found.entry, &drive, None, ""));
        }
        let (folder, name) = found.path.rsplit_once('/').unwrap_or(("", &found.path));
        let folder = self.client.read_entry(folder).await.map_err(|error| if matches!(error, CloudError::NotFound) { moving() } else { error })?;
        Ok(to_item_state(&found.entry, &drive, Some(&folder.id), name))
    }

    /// The bytes of `range` at `path`, if they are of the content whose tag is `etag`.
    async fn download(&self, path: &str, etag: &str, range: ByteRange) -> Result<Option<ContentRead>, CloudError> {
        let download = self.client.download(path, range.from, range.end).await?;
        let is_empty = range.end.is_some_and(|end| end <= range.from);
        if !is_empty && download.etag.as_deref() != Some(etag) {
            return Ok(None);
        }
        Ok(Some(ContentRead { served_from: download.served_from, size: None, mtime: 0, content_tag: Some(ContentTag::from(etag)), hash: None, stream: download.stream }))
    }
}

#[async_trait]
impl CloudDrive for NextcloudDrive {
    fn capabilities(&self) -> &CloudCapabilities {
        &CAPABILITIES
    }

    /// The names every Nextcloud refuses; a server may be set to refuse more.
    fn refuse_name(&self, name: &OsStr) -> Option<NameRefusal> {
        let Some(name) = name.to_str() else { return Some(NameRefusal::NotUtf8) };
        let lower = name.to_lowercase();
        if name.contains('\\') {
            Some(NameRefusal::Characters)
        } else if lower == ".htaccess" || lower.ends_with(".part") || lower.ends_with(".filepart") {
            Some(NameRefusal::Reserved)
        } else {
            None
        }
    }

    fn content_hasher(&self) -> Box<dyn ContentHasher> {
        Box::new(Sha1Hasher::new())
    }

    /// SHA-1 has no part that begins at an offset.
    fn content_hasher_at(&self, _offset: u64) -> Option<Box<dyn ContentHasher>> {
        None
    }

    fn meets_precondition(&self, found: &CloudItemState, precondition: &WritePrecondition, kind: WriteKind) -> bool {
        precondition.is_met_by(found, kind)
    }

    async fn read_identity(&self) -> Result<CloudIdentity, CloudError> {
        let user = self.client.read_user().await?;
        Ok(CloudIdentity { display_name: user.display_name, address: format!("{}@{}", user.id, self.client.server().name()), kind: None })
    }

    /// The server and the user on it: a server gives its drives no id of their own.
    async fn read_drive_id(&self) -> Result<DriveId, CloudError> {
        // The first request of every cycle of the listing.
        self.client.check_wait()?;
        let user = self.client.read_user().await?;
        let id = DriveId::new(format!("{}/{}", self.client.server().name(), user.id)).ok_or_else(|| CloudError::Failed("Nextcloud did not say whose files these are".into()))?;
        let _ = self.id.set(id.clone());
        Ok(id)
    }

    async fn read_quota(&self) -> Result<Quota, CloudError> {
        let user = self.client.read_user().await?;
        Ok(match user.limit {
            Some(limit) => Quota { total: limit, used: user.used, remaining: Some(limit.saturating_sub(user.used)), state: QuotaState::NotSaid, in_recycle_bin: None, in_other_services: None },
            None => Quota { total: 0, used: user.used, remaining: None, state: QuotaState::Unlimited, in_recycle_bin: None, in_other_services: None },
        })
    }

    fn compare_with(&self, known: Weak<dyn KnownFolders>) {
        self.feed.compare_with(known);
    }

    async fn read_changes(&self, from: &ChangeFeedFrom) -> Result<ChangePage, CloudError> {
        let drive = self.drive_id().await?;
        self.feed.read(&self.client, &drive, from).await
    }

    async fn read_item(&self, item: &CloudItemId) -> Result<CloudItemState, CloudError> {
        // What a server put back from a backup has, or lacks, is not the item as it is.
        match self.locate(item).await {
            Ok(found) => {
                self.feed.check_server_state(&self.client, Some(&found.entry)).await?;
                self.state_of(&found).await
            }
            Err(CloudError::NotFound) => {
                self.feed.check_server_state(&self.client, None).await?;
                Err(CloudError::NotFound)
            }
            Err(error) => Err(error),
        }
    }

    async fn reread_listed_item(&self, item: &CloudItemId) -> Result<CloudItemState, CloudError> {
        // An outdated page has already invalidated its folder tags. Let the next
        // pass list those folders and check missing ids together before removing.
        match self.read_item(item).await {
            Err(CloudError::NotFound) => Err(moving()),
            answer => answer,
        }
    }

    /// The server keeps the hash a client told it, and checks nothing.
    async fn confirm_content(&self, found: CloudItemState) -> Result<CloudItemState, CloudError> {
        self.with_own_hash(found, HashBy::Server).await
    }

    async fn confirm_content_while(&self, found: CloudItemState, may_change: &(dyn Fn() -> bool + Send + Sync)) -> Result<CloudItemState, CloudError> {
        self.with_own_hash_while(found, HashBy::Server, may_change).await
    }

    async fn read_child(&self, parent: &CloudItemId, name: &str) -> Result<Option<CloudItemState>, CloudError> {
        // No item has such a name, and in an address these would lead elsewhere.
        if matches!(name, "" | "." | "..") || name.contains('/') {
            return Ok(None);
        }
        let folder = self.locate(parent).await?;
        let path = if folder.path.is_empty() { name.to_owned() } else { format!("{}/{name}", folder.path) };
        match self.client.read_entry(&path).await {
            Ok(entry) => {
                self.feed.check_server_state(&self.client, Some(&entry)).await?;
                Ok(Some(to_item_state(&entry, &self.drive_id().await?, Some(&folder.entry.id), name)))
            }
            // Not there, unless it was the folder that went elsewhere.
            Err(CloudError::NotFound) => match self.read_at(folder.path, parent.as_str()).await? {
                Some(folder) => {
                    self.feed.check_server_state(&self.client, Some(&folder.entry)).await?;
                    Ok(None)
                }
                None => Err(moving()),
            },
            Err(error) => Err(error),
        }
    }

    async fn read_content(&self, item: &CloudItemId, range: ByteRange) -> Result<ContentRead, CloudError> {
        let found = self.locate(item).await?;
        let DavKind::File { size, sha1, .. } = &found.entry.kind else {
            return Err(CloudError::NotFound);
        };
        // A stored digest can reject a damaged download because the downloader
        // hashes the actual bytes. It never proves that an upload arrived.
        let hash = sha1.as_deref().map(k1drive_cloud::ContentHash::from);
        match self.download(&found.path, &found.entry.etag, range).await? {
            Some(read) => Ok(ContentRead { size: Some(*size), mtime: found.entry.mtime, hash, ..read }),
            None => Err(CloudError::Transient("the file changed at the server while it was being read".into())),
        }
    }

    async fn read_content_range(&self, item: &CloudItemId, range: ByteRange) -> Result<ContentRead, CloudError> {
        let known = crate::lock(&self.open_reads).get(item.as_str()).cloned();
        if let Some((path, etag)) = known {
            match self.download(&path, &etag, range).await {
                Ok(Some(read)) => return Ok(read),
                // Changed, or moved: found afresh below.
                Ok(None) | Err(CloudError::NotFound) => self.forget_content_range(item),
                Err(error) => return Err(error),
            }
        }
        let found = self.locate(item).await?;
        match self.download(&found.path, &found.entry.etag, range).await? {
            Some(read) => {
                let mut open_reads = crate::lock(&self.open_reads);
                if open_reads.len() >= MAX_OPEN_READS {
                    open_reads.clear();
                }
                open_reads.insert(item.as_str().to_owned(), (found.path, found.entry.etag));
                Ok(read)
            }
            None => Err(CloudError::Transient("the file changed at the server while it was being read".into())),
        }
    }

    fn forget_content_range(&self, item: &CloudItemId) {
        crate::lock(&self.open_reads).remove(item.as_str());
    }

    /// Nextcloud gives an id when the item is made.
    async fn request_item_id(&self) -> Result<Option<CloudItemId>, CloudError> {
        Ok(None)
    }

    async fn make_directory(&self, parent: &CloudItemId, name: &str, _requested_id: Option<&CloudItemId>) -> Result<CloudItemState, CloudError> {
        self.make_folder(parent, name).await
    }

    async fn send_empty_file(&self, target: &UploadTarget, mtime: i64) -> Result<CloudItemState, CloudError> {
        self.send_empty(target, mtime).await
    }

    async fn open_upload(&self, target: &UploadTarget, size: u64, mtime: i64) -> Result<UploadSession, CloudError> {
        self.open_session(target, size, mtime).await
    }

    async fn send_upload_part(&self, target: &UploadTarget, session: &UploadSession, part: &UploadPart) -> Result<UploadPartAnswer, CloudError> {
        self.send_part(target, session, part).await
    }

    async fn read_upload_progress(&self, session: &UploadSession) -> Result<UploadPartAnswer, CloudError> {
        self.read_progress(session).await
    }

    async fn cancel_upload(&self, address: &str) -> Result<(), CloudError> {
        self.drop_session(address).await
    }

    async fn move_item(&self, item: &CloudItemId, to: &ItemMove, precondition: &WritePrecondition) -> Result<CloudItemState, CloudError> {
        self.move_to(item, to, precondition).await
    }

    async fn remove_item(&self, item: &CloudItemId, precondition: &WritePrecondition) -> Result<(), CloudError> {
        self.remove(item, precondition).await
    }

    async fn remove_directory(&self, item: &CloudItemId) -> Result<(), CloudError> {
        self.remove_folder(item).await
    }

    async fn read_thumbnail(&self, item: &CloudItemId, size: ThumbnailSize) -> Result<Thumbnail, CloudError> {
        Ok(self.client.preview(item.as_str(), size.pixels).await?.map_or(Thumbnail::None, Thumbnail::Image))
    }

    async fn list_revisions(&self, _item: &CloudItemId) -> Result<Vec<FileRevision>, CloudError> {
        Err(CloudError::Unsupported)
    }

    async fn restore_revision(&self, _item: &CloudItemId, _revision: &RevisionId, _precondition: &WritePrecondition) -> Result<(), CloudError> {
        Err(CloudError::Unsupported)
    }

    async fn read_web_page(&self, item: &CloudItemId) -> Result<Option<Url>, CloudError> {
        Ok(Some(self.client.server().under(["index.php", "f", item.as_str()])))
    }

    async fn read_root_web_page(&self) -> Result<Option<Url>, CloudError> {
        Ok(Some(self.client.server().under(["index.php", "apps", "files"])))
    }

    async fn open_push_channel(&self) -> Result<Box<dyn PushChannel>, CloudError> {
        Err(CloudError::Unsupported)
    }
}

#[cfg(test)]
mod tests;
