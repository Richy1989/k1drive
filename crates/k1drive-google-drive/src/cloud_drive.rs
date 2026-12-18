//! Google Drive as a cloud drive (`docs/design/google-drive.md` §3): [`GoogleDrive`], the
//! `k1drive_cloud::CloudDrive` of one account's My Drive over the Drive API's client
//! ([`DriveApiClient`]).
//!
//! **State owned:** the id of My Drive's root, once read: the drive's id, and what every state
//! is made with. The walk under way (`my_drive_walk`). The ids asked of Google and not yet handed
//! out. Nothing of an upload: each part is given the target its session was opened for.
//!
//! **Answers for:** the request of each operation (`crate::drive_api`), the read just before a
//! guarded write (`read_before_write`) — an upload's last part's too, for Google takes the
//! content only then —, the state it makes of an answer (`item_state`), its
//! error (`answer_error`), the web links (`web_link`) and the full listing (`my_drive_walk`).
//! A create Google answers `409` with the requested id went through: the item is read by that id.
//!
//! **Tested without the rest**, against wiremock, an operation each:
// test: the_drive_who_signed_in_and_how_full_it_is_are_read_from_google
// test: a_full_listing_walks_my_drive_then_reads_the_changes_made_meanwhile
// test: a_batch_google_answers_with_nothing_is_read_again_folder_by_folder
// test: a_batch_of_folders_with_no_files_is_read_folder_by_folder_and_the_walk_goes_on
// test: a_walk_stopped_mid_batch_begins_the_batch_again
// test: a_page_of_the_feed_is_its_changes_and_an_unknown_cursor_is_expired
// test: an_item_is_read_by_its_id_and_by_its_name_and_a_trashed_one_is_not_there
// test: a_content_is_read_with_its_hash_and_a_web_links_is_made_here
// test: ids_are_asked_in_tens_and_a_create_answered_409_is_read_by_its_id
// test: a_write_is_refused_when_the_item_is_no_longer_what_the_step_planned_from
// test: a_move_sends_a_web_links_name_without_its_extension
// test: an_upload_gone_on_with_after_a_restart_reads_the_item_again_before_its_last_part
// test: an_upload_gone_on_with_after_a_restart_ends_when_the_item_did_not_change
// test: a_content_written_into_a_google_document_is_refused
// test: a_thumbnail_is_fetched_with_the_token_at_the_size_asked
// test: a_web_page_is_read_with_the_items_id_as_google_answers_only_the_fields_asked

mod answer_error;
mod item_state;
mod my_drive_walk;
mod web_link;

use std::ffi::OsStr;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use async_trait::async_trait;
use k1drive_cloud::timestamps::format_rfc3339;
use k1drive_cloud::{
    ByteRange, ByteRanges, CaseOnlyRename, ChangeCursor, ChangeFeedFrom, ChangePage, ChangePageEnd, CloudCapabilities, CloudChange, CloudDrive, CloudError, CloudIdentity, CloudItemId, CloudItemKind,
    CloudItemState, ContentHasher, ContentRead, ContentTag, DriveId, FileRevision, HashKind, ItemMove, NameRefusal, NameRule, PushChannel, PushChannelOffer, Quota, QuotaState, RevisionId, Thumbnail,
    ThumbnailSize, UnfinishedUpload, UploadPart, UploadPartAnswer, UploadProgress, UploadSession, UploadTarget, WriteKind, WritePrecondition,
};
use serde_json::{json, Map, Value};
use url::Url;

use crate::drive_api::file_resource::{FileResource, FOLDER_MIME_TYPE};
use crate::drive_api::reads::PAGE_SIZE;
use crate::drive_api::uploads::{SessionAnswer, SESSION_LIFETIME_SECONDS};
use crate::drive_api::writes::ContentTarget;
use crate::drive_api::{ApiError, DriveApiClient};
use crate::md5_hasher::Md5Hasher;
use answer_error::to_cloud_error;
use item_state::{to_change, to_item_state};
use my_drive_walk::{files_of_query, folders_query, my_drive_folders, FeedCursor, WalkMemory};

/// What Google Drive declares (`docs/design/google-drive.md` §3.4).
static CAPABILITIES: CloudCapabilities = CloudCapabilities {
    name_rule: NameRule::NotUnique,
    hash_kind: HashKind::Md5,
    unfinished_upload: UnfinishedUpload::HoldsNothing,
    push_channel: PushChannelOffer::NotOffered,
    byte_ranges: ByteRanges::Served,
    case_only_rename: CaseOnlyRename::Direct,
    upload_part_size: UPLOAD_PART_SIZE,
};

/// The size of an upload's part: a multiple of 256 KiB, as Google asks.
const UPLOAD_PART_SIZE: u64 = 10 * 1024 * 1024;

/// How many ids one request asks for.
const IDS_PER_REQUEST: u32 = 10;

/// What a content written into a Google document is refused with.
const WEB_LINK_CONTENT_REFUSAL: &str = "a Google document has no content of its own to replace: it is shown here as a link to its page";

/// One Google Drive: the account's My Drive.
pub struct GoogleDrive {
    client: DriveApiClient,
    /// The id of My Drive's root folder, once read: the drive's id ([`root`](Self::root)).
    root: OnceLock<DriveId>,
    walk: Mutex<WalkMemory>,
    ids: Mutex<Vec<String>>,
}

impl GoogleDrive {
    pub fn new(client: DriveApiClient) -> Self {
        Self { client, root: OnceLock::new(), walk: Mutex::default(), ids: Mutex::default() }
    }

    /// The id of My Drive's root folder, read when first needed.
    async fn root(&self) -> Result<DriveId, CloudError> {
        match self.root.get() {
            Some(root) => Ok(root.clone()),
            None => self.read_drive_id().await,
        }
    }

    /// The state of `file`, as a read sees it.
    async fn state_of(&self, file: &FileResource) -> Result<CloudItemState, CloudError> {
        let root = self.root().await?;
        Ok(to_item_state(file, &root, root.as_str()))
    }

    /// The state a write's answer says: a read of the root that fails leaves the write's fate to
    /// be read, for the write is done whatever that read answers.
    async fn written_state(&self, file: &FileResource) -> Result<CloudItemState, CloudError> {
        self.state_of(file).await.map_err(|error| CloudError::Transient(format!("the root of the written item's drive could not be read: {error}")))
    }

    /// The item `id` if it is not in the trash.
    async fn read_live(&self, id: &CloudItemId) -> Result<FileResource, CloudError> {
        let found = self.client.get_file(id.as_str()).await.map_err(to_cloud_error)?;
        match found.trashed {
            true => Err(CloudError::NotFound),
            false => Ok(found),
        }
    }

    /// The item `id`, read just before a write of `kind` that `precondition` guards: `ItemChanged`
    /// when it is not what the precondition says. A precondition with nothing to guard a write
    /// of that kind leaves the write unguarded.
    async fn read_before_write(&self, id: &CloudItemId, precondition: &WritePrecondition, kind: WriteKind) -> Result<(FileResource, CloudItemState), CloudError> {
        let found = self.read_live(id).await?;
        let state = self.state_of(&found).await?;
        if precondition.guard(kind).is_some() && !precondition.is_met_by(&state, kind) {
            return Err(CloudError::ItemChanged);
        }
        Ok((found, state))
    }

    /// The existing file `id`, read before its content is written: a web link's is refused.
    async fn read_before_content(&self, id: &CloudItemId, precondition: &WritePrecondition) -> Result<(), CloudError> {
        let (_, state) = self.read_before_write(id, precondition, WriteKind::Content).await?;
        match state.web_link_extension {
            Some(_) => Err(CloudError::Refused(WEB_LINK_CONTENT_REFUSAL.into())),
            None => Ok(()),
        }
    }

    /// The answer of a create made with `requested_id`: one Google refused with `409` was made
    /// already, by an earlier try whose answer was lost, and is read by that id.
    async fn created(&self, answer: Result<FileResource, ApiError>, requested_id: Option<&CloudItemId>) -> Result<CloudItemState, CloudError> {
        match (answer, requested_id) {
            (Ok(made), _) => self.written_state(&made).await,
            (Err(error), Some(id)) if error.status() == Some(409) => self.read_item(id).await,
            (Err(error), _) => Err(to_cloud_error(error)),
        }
    }

    /// The first page of a full listing: the root, and every folder of My Drive.
    async fn begin_walk(&self) -> Result<ChangePage, CloudError> {
        let start = self.client.start_page_token().await.map_err(to_cloud_error)?;
        let root = self.root().await?;
        let root_file = self.client.get_file(root.as_str()).await.map_err(to_cloud_error)?;
        let folders = self.list_folders().await?;
        let mine = my_drive_folders(root.as_str(), &folders.iter().map(|folder| (folder.id.clone(), folder.parents.first().cloned())).collect::<Vec<_>>());
        let mut changes = vec![CloudChange::Root(to_item_state(&root_file, &root, root.as_str()))];
        changes.extend(folders.iter().filter(|folder| mine.binary_search(&folder.id).is_ok()).map(|folder| CloudChange::Present(to_item_state(folder, &root, root.as_str()))));
        *crate::lock(&self.walk) = WalkMemory { start: start.clone(), folders: mine, next_page: None };
        Ok(ChangePage { changes, end: ChangePageEnd::NextPage(ChangeCursor::new(FeedCursor::Walk { start, after: None, page: 0, one_by_one_until: None }.write())) })
    }

    /// Every folder the account sees, not in the trash.
    async fn list_folders(&self) -> Result<Vec<FileResource>, CloudError> {
        let (query, mut folders, mut token) = (folders_query(), Vec::new(), None);
        loop {
            let page = self.client.list_files(&query, None, PAGE_SIZE, token.as_deref()).await.map_err(to_cloud_error)?;
            folders.extend(page.files);
            match page.next_page_token {
                Some(next) => token = Some(next),
                None => return Ok(folders),
            }
        }
    }

    /// A page of the files of the batch after the folder `after`, of the walk begun at `start`;
    /// of the next folder alone while `one_by_one_until` bounds it (`my_drive_walk`).
    async fn go_on_walk(&self, start: String, after: Option<String>, page: u32, one_by_one_until: Option<String>) -> Result<ChangePage, CloudError> {
        let root = self.root().await?;
        if crate::lock(&self.walk).start != start {
            // A walk this drive did not begin, or one before a restart: its folders afresh.
            let folders = self.list_folders().await?;
            let mine = my_drive_folders(root.as_str(), &folders.into_iter().map(|folder| (folder.id, folder.parents.into_iter().next())).collect::<Vec<_>>());
            *crate::lock(&self.walk) = WalkMemory { start: start.clone(), folders: mine, next_page: None };
        }
        let (batch, token, has_more) = {
            let walk = crate::lock(&self.walk);
            let batch = walk.batch_after(after.as_deref(), one_by_one_until.as_deref()).to_vec();
            let token = walk.next_page.as_ref().filter(|(at, at_page, _)| *at == after && *at_page == page).map(|(_, _, token)| token.clone());
            let has_more = batch.last().is_some_and(|last| !walk.batch_after(Some(last), None).is_empty());
            (batch, token, has_more)
        };
        let changes_from_start = || ChangePage { changes: Vec::new(), end: ChangePageEnd::NextPage(ChangeCursor::new(FeedCursor::Changes { token: start.clone() }.write())) };
        if batch.is_empty() {
            return Ok(changes_from_start());
        }
        // A page past the first with no token kept: the batch again, from its first page.
        let page = if token.is_none() { 0 } else { page };
        let listed = self.client.list_files(&files_of_query(&batch), None, PAGE_SIZE, token.as_deref()).await.map_err(to_cloud_error)?;
        if token.is_none() && batch.len() > 1 && listed.files.is_empty() && listed.next_page_token.is_none() {
            // Google's answer of nothing to a query of several parents, not believed
            // (https://issuetracker.google.com/issues/149522397): the batch, folder by folder.
            let next = FeedCursor::Walk { start, after, page: 0, one_by_one_until: batch.last().cloned() };
            return Ok(ChangePage { changes: Vec::new(), end: ChangePageEnd::NextPage(ChangeCursor::new(next.write())) });
        }
        let changes = listed.files.iter().map(|file| CloudChange::Present(to_item_state(file, &root, root.as_str()))).collect();
        let next = match listed.next_page_token {
            Some(token) => {
                crate::lock(&self.walk).next_page = Some((after.clone(), page + 1, token));
                FeedCursor::Walk { start, after, page: page + 1, one_by_one_until }
            }
            None if has_more => {
                let last = batch.last().cloned();
                let one_by_one_until = one_by_one_until.filter(|until| last.as_ref().is_some_and(|last| last < until));
                FeedCursor::Walk { start, after: last, page: 0, one_by_one_until }
            }
            None => return Ok(ChangePage { changes, ..changes_from_start() }),
        };
        Ok(ChangePage { changes, end: ChangePageEnd::NextPage(ChangeCursor::new(next.write())) })
    }

    /// A page of the change feed from `token`.
    async fn read_feed(&self, token: &str) -> Result<ChangePage, CloudError> {
        let page = match self.client.list_changes(token).await {
            Ok(page) => page,
            // A token Google no longer takes: the drive is listed again.
            Err(error) if error.status() == Some(400) => return Err(CloudError::ChangeFeedExpired),
            Err(error) => return Err(to_cloud_error(error)),
        };
        let root = self.root().await?;
        let changes = page.changes.iter().filter_map(|change| to_change(change, &root, root.as_str())).collect();
        let end = match (page.next_page_token, page.new_start_page_token) {
            (Some(next), _) => ChangePageEnd::NextPage(ChangeCursor::new(FeedCursor::Changes { token: next }.write())),
            (None, Some(new)) => ChangePageEnd::UpToDate(ChangeCursor::new(FeedCursor::Changes { token: new }.write())),
            (None, None) => return Err(CloudError::Transient("Google Drive gave a page of changes with no token after it".into())),
        };
        Ok(ChangePage { changes, end })
    }

    /// The bytes of `file`'s web link in `range`, as a content read.
    fn web_link_read(file: &FileResource, state: &CloudItemState, range: ByteRange) -> ContentRead {
        let bytes = web_link::bytes_of(file.web_view_link.as_deref().unwrap_or_default());
        let size = bytes.len() as u64;
        let from = range.from.min(size);
        let end = range.end.unwrap_or(size).clamp(from, size);
        let hash = Some(Md5Hasher::of(&bytes));
        let part = bytes[from as usize..end as usize].to_vec();
        ContentRead { served_from: from, size: Some(size), mtime: state.content.as_ref().map_or(0, |content| content.mtime), content_tag: None, hash, stream: Box::new(std::io::Cursor::new(part)) }
    }

    /// The metadata of a content sent at `mtime`.
    fn timed(mtime: i64) -> Map<String, Value> {
        let mut metadata = Map::new();
        metadata.insert("modifiedTime".into(), json!(format_rfc3339(mtime)));
        metadata
    }

    /// The metadata of a new file `name` in `parent`, at `mtime`, with `requested_id`.
    fn new_file(parent: &CloudItemId, name: &str, requested_id: Option<&CloudItemId>, mtime: i64) -> Value {
        let mut metadata = Self::timed(mtime);
        metadata.insert("name".into(), json!(name));
        metadata.insert("parents".into(), json!([parent.as_str()]));
        if let Some(id) = requested_id {
            metadata.insert("id".into(), json!(id.as_str()));
        }
        Value::Object(metadata)
    }
}

#[async_trait]
impl CloudDrive for GoogleDrive {
    fn capabilities(&self) -> &CloudCapabilities {
        &CAPABILITIES
    }

    /// Google documents no name it refuses: only one its requests cannot carry.
    fn refuse_name(&self, name: &OsStr) -> Option<NameRefusal> {
        name.to_str().is_none().then_some(NameRefusal::NotUtf8)
    }

    fn content_hasher(&self) -> Box<dyn ContentHasher> {
        Box::new(Md5Hasher::new())
    }

    /// MD5 has no part that begins at an offset.
    fn content_hasher_at(&self, _offset: u64) -> Option<Box<dyn ContentHasher>> {
        None
    }

    fn meets_precondition(&self, found: &CloudItemState, precondition: &WritePrecondition, kind: WriteKind) -> bool {
        precondition.is_met_by(found, kind)
    }

    async fn read_identity(&self) -> Result<CloudIdentity, CloudError> {
        let about = self.client.about().await.map_err(to_cloud_error)?;
        // Google says no kind of account: no scope of it needs a consent of its own.
        Ok(CloudIdentity { display_name: about.user.display_name, address: about.user.email_address, kind: None })
    }

    async fn read_drive_id(&self) -> Result<DriveId, CloudError> {
        let root = self.client.get_file_fields("root", "id").await.map_err(to_cloud_error)?;
        let id = DriveId::new(root.id).ok_or_else(|| CloudError::Failed("Google Drive did not say which folder is My Drive's root".into()))?;
        // The first one read is the drive's: a token that reaches another drive later is another
        // account's, which the listing finds by this very read.
        let _ = self.root.set(id.clone());
        Ok(id)
    }

    /// Google gives the limit and the usage: what is left is the one less the other; with no
    /// limit, the drive has none (`docs/design/google-drive.md` §3.5).
    async fn read_quota(&self) -> Result<Quota, CloudError> {
        let quota = self.client.about().await.map_err(to_cloud_error)?.storage_quota;
        let used = quota.usage.unwrap_or(0);
        let in_recycle_bin = quota.usage_in_drive_trash;
        // Gmail and Google Photos: what the account uses beyond Drive.
        let in_other_services = quota.usage_in_drive.map(|in_drive| used.saturating_sub(in_drive));
        Ok(match quota.limit {
            Some(limit) => Quota { total: limit, used, remaining: Some(limit.saturating_sub(used)), state: QuotaState::NotSaid, in_recycle_bin, in_other_services },
            None => Quota { total: 0, used, remaining: None, state: QuotaState::Unlimited, in_recycle_bin, in_other_services },
        })
    }

    async fn read_changes(&self, from: &ChangeFeedFrom) -> Result<ChangePage, CloudError> {
        match from {
            ChangeFeedFrom::Beginning => self.begin_walk().await,
            ChangeFeedFrom::Cursor(cursor) => match FeedCursor::read(cursor.as_str()) {
                Some(FeedCursor::Walk { start, after, page, one_by_one_until }) => self.go_on_walk(start, after, page, one_by_one_until).await,
                Some(FeedCursor::Changes { token }) => self.read_feed(&token).await,
                // A cursor of no listing of this service: the drive is listed again.
                None => Err(CloudError::ChangeFeedExpired),
            },
        }
    }

    async fn read_item(&self, item: &CloudItemId) -> Result<CloudItemState, CloudError> {
        let found = self.read_live(item).await?;
        self.state_of(&found).await
    }

    /// Several of one name: the one made first.
    async fn read_child(&self, parent: &CloudItemId, name: &str) -> Result<Option<CloudItemState>, CloudError> {
        let quoted = |text: &str| text.replace('\\', "\\\\").replace('\'', "\\'");
        let query = format!("'{}' in parents and name = '{}' and trashed = false", quoted(parent.as_str()), quoted(name));
        let page = self.client.list_files(&query, Some("createdTime"), 1, None).await.map_err(to_cloud_error)?;
        match page.files.first() {
            Some(found) => self.state_of(found).await.map(Some),
            None => Ok(None),
        }
    }

    async fn read_content(&self, item: &CloudItemId, range: ByteRange) -> Result<ContentRead, CloudError> {
        let found = self.read_live(item).await?;
        let state = self.state_of(&found).await?;
        let Some(content) = state.content.as_ref().filter(|_| state.kind == CloudItemKind::File) else {
            return Err(CloudError::NotFound);
        };
        if state.web_link_extension.is_some() {
            return Ok(Self::web_link_read(&found, &state, range));
        }
        let download = self.client.download(item.as_str(), range.from, range.end).await.map_err(to_cloud_error)?;
        Ok(ContentRead {
            served_from: download.served_from,
            size: Some(content.size),
            mtime: content.mtime,
            content_tag: found.head_revision_id.clone().map(ContentTag::new),
            hash: content.hash.clone(),
            stream: download.stream,
        })
    }

    /// A web link's range comes from its bytes, made here, after Google refused its download.
    async fn read_content_range(&self, item: &CloudItemId, range: ByteRange) -> Result<ContentRead, CloudError> {
        match self.client.download(item.as_str(), range.from, range.end).await {
            Ok(download) => Ok(ContentRead { served_from: download.served_from, size: None, mtime: 0, content_tag: None, hash: None, stream: download.stream }),
            Err(error) if error.refusal().is_some_and(|refusal| refusal.status == 403 && refusal.reason == "fileNotDownloadable") => {
                let found = self.read_live(item).await?;
                let state = self.state_of(&found).await?;
                match state.web_link_extension {
                    Some(_) => Ok(Self::web_link_read(&found, &state, range)),
                    None => Err(to_cloud_error(error)),
                }
            }
            Err(error) => Err(to_cloud_error(error)),
        }
    }

    /// Nothing is kept to serve a range.
    fn forget_content_range(&self, _item: &CloudItemId) {}

    async fn request_item_id(&self) -> Result<Option<CloudItemId>, CloudError> {
        if let Some(id) = crate::lock(&self.ids).pop() {
            return Ok(Some(CloudItemId::new(id)));
        }
        let mut ids = self.client.generate_ids(IDS_PER_REQUEST).await.map_err(to_cloud_error)?;
        let Some(id) = ids.pop() else {
            return Err(CloudError::Transient("Google Drive generated no id".into()));
        };
        crate::lock(&self.ids).extend(ids);
        Ok(Some(CloudItemId::new(id)))
    }

    async fn make_directory(&self, parent: &CloudItemId, name: &str, requested_id: Option<&CloudItemId>) -> Result<CloudItemState, CloudError> {
        let mut metadata = json!({ "name": name, "mimeType": FOLDER_MIME_TYPE, "parents": [parent.as_str()] });
        if let Some(id) = requested_id {
            metadata["id"] = json!(id.as_str());
        }
        let answer = self.client.create_file(&metadata).await;
        self.created(answer, requested_id).await
    }

    /// Sent whole, with no bytes: a new file is so given an MD5 as every other.
    async fn send_empty_file(&self, target: &UploadTarget, mtime: i64) -> Result<CloudItemState, CloudError> {
        match target {
            UploadTarget::NewFile { parent, name, requested_id } => {
                let answer = self.client.send_whole(ContentTarget::New, &Self::new_file(parent, name, requested_id.as_ref(), mtime), &[]).await;
                self.created(answer, requested_id.as_ref()).await
            }
            UploadTarget::Existing { item, precondition } => {
                self.read_before_content(item, precondition).await?;
                let sent = self.client.send_whole(ContentTarget::Existing { id: item.as_str() }, &Value::Object(Self::timed(mtime)), &[]).await.map_err(to_cloud_error)?;
                self.written_state(&sent).await
            }
        }
    }

    async fn open_upload(&self, target: &UploadTarget, size: u64, mtime: i64) -> Result<UploadSession, CloudError> {
        let address = match target {
            UploadTarget::NewFile { parent, name, requested_id } => {
                self.client.open_session(ContentTarget::New, &Self::new_file(parent, name, requested_id.as_ref(), mtime), size).await.map_err(to_cloud_error)?
            }
            UploadTarget::Existing { item, precondition } => {
                self.read_before_content(item, precondition).await?;
                self.client.open_session(ContentTarget::Existing { id: item.as_str() }, &Value::Object(Self::timed(mtime)), size).await.map_err(to_cloud_error)?
            }
        };
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64);
        Ok(UploadSession { address, expires_at: Some(now + SESSION_LIFETIME_SECONDS), size })
    }

    /// The last part of an upload into an existing file goes only after the item is read again
    /// by the target's precondition: Google takes the content then.
    async fn send_upload_part(&self, target: &UploadTarget, session: &UploadSession, part: &UploadPart) -> Result<UploadPartAnswer, CloudError> {
        if let UploadTarget::Existing { item, precondition } = target {
            if part.end() >= session.size {
                self.read_before_write(item, precondition, WriteKind::Content).await?;
            }
        }
        match self.client.send_session_part(&session.address, session.size, part).await.map_err(session_error)? {
            SessionAnswer::More { next_offset } => Ok(UploadPartAnswer::More(UploadProgress { next_offset, expires_at: session.expires_at })),
            SessionAnswer::Done(file) => Ok(UploadPartAnswer::Done(Box::new(self.written_state(&file).await?))),
        }
    }

    /// A session that has the whole content answers the file it made or changed, as its last
    /// part does.
    async fn read_upload_progress(&self, session: &UploadSession) -> Result<UploadPartAnswer, CloudError> {
        match self.client.session_status(&session.address, session.size).await.map_err(session_error)? {
            SessionAnswer::More { next_offset } => Ok(UploadPartAnswer::More(UploadProgress { next_offset, expires_at: session.expires_at })),
            SessionAnswer::Done(file) => Ok(UploadPartAnswer::Done(Box::new(self.written_state(&file).await?))),
        }
    }

    /// Google documents no cancel, and a session holds nothing: it ends after a week.
    async fn cancel_upload(&self, _address: &str) -> Result<(), CloudError> {
        Ok(())
    }

    /// A web link's name is sent without the extension it is shown under.
    async fn move_item(&self, item: &CloudItemId, to: &ItemMove, precondition: &WritePrecondition) -> Result<CloudItemState, CloudError> {
        let (found, state) = self.read_before_write(item, precondition, WriteKind::Item).await?;
        let mut metadata = Map::new();
        if let Some(name) = &to.name {
            let sent = state.web_link_extension.as_deref().map_or(name.as_str(), |extension| web_link::strip_extension(name, extension));
            metadata.insert("name".into(), json!(sent));
        }
        if let Some(mtime) = to.mtime {
            metadata.insert("modifiedTime".into(), json!(format_rfc3339(mtime)));
        }
        let from = found.parents.first().map(String::as_str);
        let to_parent = to.parent.as_ref().map(CloudItemId::as_str).filter(|parent| Some(*parent) != from);
        let moved = self.client.update_file(item.as_str(), &Value::Object(metadata), to_parent, to_parent.and(from)).await.map_err(to_cloud_error)?;
        self.written_state(&moved).await
    }

    /// Into Drive's trash.
    async fn remove_item(&self, item: &CloudItemId, precondition: &WritePrecondition) -> Result<(), CloudError> {
        self.read_before_write(item, precondition, WriteKind::Item).await?;
        self.client.update_file(item.as_str(), &json!({ "trashed": true }), None, None).await.map_err(to_cloud_error)?;
        Ok(())
    }

    /// Into Drive's trash, with all below it.
    async fn remove_directory(&self, item: &CloudItemId) -> Result<(), CloudError> {
        self.client.update_file(item.as_str(), &json!({ "trashed": true }), None, None).await.map_err(to_cloud_error)?;
        Ok(())
    }

    async fn read_thumbnail(&self, item: &CloudItemId, size: ThumbnailSize) -> Result<Thumbnail, CloudError> {
        let found = self.client.get_file_fields(item.as_str(), "id,thumbnailLink").await.map_err(to_cloud_error)?;
        let Some(link) = found.thumbnail_link.as_deref().and_then(|link| Url::parse(&sized(link, size.pixels)).ok()) else {
            return Ok(Thumbnail::None);
        };
        match self.client.thumbnail(&link).await.map_err(to_cloud_error)? {
            Some(bytes) => Ok(Thumbnail::Image(bytes)),
            None => Ok(Thumbnail::None),
        }
    }

    /// Drive v3 has no restore of a revision (`docs/design/google-drive.md` §3).
    async fn list_revisions(&self, _item: &CloudItemId) -> Result<Vec<FileRevision>, CloudError> {
        Err(CloudError::Unsupported)
    }

    async fn restore_revision(&self, _item: &CloudItemId, _revision: &RevisionId, _precondition: &WritePrecondition) -> Result<(), CloudError> {
        Err(CloudError::Unsupported)
    }

    async fn read_web_page(&self, item: &CloudItemId) -> Result<Option<Url>, CloudError> {
        let found = self.client.get_file_fields(item.as_str(), "id,webViewLink").await.map_err(to_cloud_error)?;
        Ok(found.web_view_link.and_then(|page| Url::parse(&page).ok()))
    }

    async fn read_root_web_page(&self) -> Result<Option<Url>, CloudError> {
        self.read_web_page(&CloudItemId::new("root")).await
    }

    /// Google's `changes.watch` calls a public HTTPS address, which a desktop has not, and the
    /// Workspace Events API needs a Cloud project with billing and cannot take My Drive whole
    /// (`docs/design/google-drive.md` §3).
    async fn open_push_channel(&self) -> Result<Box<dyn PushChannel>, CloudError> {
        Err(CloudError::Unsupported)
    }
}

/// A session's failure: an address Google no longer knows is the session's end.
fn session_error(error: ApiError) -> CloudError {
    match error.status() {
        Some(404 | 410) => CloudError::UploadSessionEnded,
        _ => to_cloud_error(error),
    }
}

/// `link`, a `thumbnailLink`, asking for a thumbnail whose longer side is `pixels`: its size
/// parameter (`=s220`) replaced, or added where it has none.
fn sized(link: &str, pixels: u32) -> String {
    let stem = match link.rsplit_once("=s") {
        Some((stem, size)) if !size.is_empty() && size.bytes().all(|b| b.is_ascii_digit()) => stem,
        _ => link,
    };
    format!("{stem}=s{pixels}")
}

#[cfg(test)]
mod tests;
