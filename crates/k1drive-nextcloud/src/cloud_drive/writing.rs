//! What changes the drive: contents sent, folders made, items moved and removed.
//!
//! **Answers for:** nothing is overwritten or removed that the folder did not know of. Every
//! write of an existing item first finds it by its id and holds it to the step's precondition;
//! the server then holds the request to the tag just read, so a change in between refuses it.
//! Two items can have one tag (a server may make it of the content alone), so the tag is never
//! asked without the id.
//!
//! **A folder's removal** takes all that is in it, and the server checks no tag of a folder. So it
//! is sent only while the folder's tag, which moves with everything below it, is the one it was
//! listed with: what came into it since is listed first. A listing may have lacked something, which
//! the tag does not tell: the folder is looked through once more, and goes only when the rows know
//! all that is in it. A folder never listed is removed only when it is empty.
//!
//! **What a write made** is the item the server names in its answer (`OC-FileId`), wherever it is
//! by the time it is read: another item that took its place at the path, as another client may
//! put there, is never taken for it, even with the same tag. A server that names none is taken at
//! its word that the item at the path is the one written.
//!
//! **A removal answered with nothing at the item's path** is done only where the server has nothing
//! of its id either: the item may have moved away just then.
//!
//! **A server that was put back from a backup** is written nothing, and what it lacks is not gone:
//! every write first holds the item it found, or its folder, to the state the rows are of.
//!
//! **An upload** of one part is one request, and its session is nothing at the server: asked where
//! it stands, it has ended, and the step looks for its content. A larger one goes in chunks to a
//! folder of its own, and takes its place in one step. With each content goes its SHA-1,
//! which the server keeps, and does not check: where an answer was lost, it is asked to take the
//! hash of what it has.
//!
//! **Not covered:** what another client puts into a folder between that check and the removal goes with
//! it: the server has no condition for a folder. It goes to the server's trash, where that is on.
//! Nor a file put in the place of the one checked, with the same tag, in the instant before a write:
//! the server holds a request to the tag at the path, not to the item, so the write goes to that
//! file. Its answer names that item, and the step does not take it for the one it meant; but the
//! write is done. A folder replaced in that instant, by one of the same name, can so take a new
//! item or one moved into it. And where what was made is gone before it is read, the step's fate
//! is read from the place, where an empty folder of another client could be taken for its own.
//!
//! Listing hashes are never used as evidence of content equality. Recovery checks the
//! server's bytes independently, including when a listing reached the store first.
//!
//! **State owned:** none.
//!
//! **Tested without the rest**, against the fake server:
// test: a_new_file_is_sent_with_its_time_and_hash
// test: a_content_never_replaces_one_the_folder_did_not_know
// test: a_large_file_goes_in_chunks_and_takes_its_place_at_once
// test: a_large_file_never_replaces_one_the_folder_did_not_know
// test: an_upload_goes_on_after_the_chunks_the_server_has
// test: an_upload_whose_place_moved_or_that_is_gone_has_ended
// test: an_upload_given_up_leaves_nothing
// test: a_content_damaged_on_its_way_is_told_by_its_hash
// test: a_content_changed_right_after_it_was_sent_is_read_again
// test: a_folder_is_made_once
// test: an_item_moves_only_while_it_is_what_was_known_and_to_a_free_name
// test: a_new_time_keeps_the_hash
// test: a_file_is_removed_only_while_it_is_what_was_known
// test: a_folder_is_removed_only_with_what_was_listed_in_it
// test: the_root_is_never_removed_or_moved
// test: an_item_written_here_is_told_by_the_next_listing
// test: a_hash_is_not_kept_for_a_content_that_came_as_the_item_moved
// test: a_write_done_in_part_is_not_done
// test: a_hash_the_server_was_told_is_taken_of_its_bytes_where_that_counts
// test: a_missing_upload_hash_requires_proof_of_the_bytes
// test: the_stored_digest_checks_downloads_without_proving_uploads
// test: a_lost_assembly_answer_is_checked_against_the_stored_bytes
// test: a_folder_with_something_no_listing_told_of_is_not_removed
// test: a_folder_that_changes_while_it_is_looked_through_is_not_removed
// test: nothing_is_written_to_a_server_put_back_from_a_backup
// test: a_second_write_is_not_sent_to_a_server_put_back_after_the_first
// test: a_file_that_took_the_place_of_a_made_folder_is_not_taken_for_it
// test: a_removal_the_server_refuses_is_not_one_that_is_done
// test: an_item_moved_away_as_it_is_removed_is_not_taken_for_removed
// test: an_item_that_took_the_place_of_one_just_made_is_not_taken_for_it

use k1drive_cloud::{CloudError, CloudItemId, CloudItemKind, CloudItemState, ContentHash, ItemMove, UploadPart, UploadPartAnswer, UploadProgress, UploadSession, UploadTarget, WriteKind, WritePrecondition};

use super::{HashBy, Located, NextcloudDrive};
use crate::sha1_hasher::Sha1Hasher;
use crate::webdav::writes::{sha1_up_to_end, ContentFacts, Place, TakenContent};
use k1drive_cloud::ContentHasher;

/// The size of each part of an upload but the last. The server takes chunks of 5 MB to 5 GB.
pub(super) const PART_SIZE: u64 = 10 * 1024 * 1024;

/// How many chunks the server takes of one upload.
const MAX_PARTS: u64 = 10_000;

/// How long an upload is gone on with: the server drops one after a day.
const SESSION_SECONDS: i64 = 20 * 60 * 60;

/// Where an upload's parts go: the text the step keeps as the session's address.
#[derive(Debug, PartialEq, Eq)]
enum Session {
    /// One request, which names no session at the server.
    Whole { name: String, mtime: i64 },
    /// Chunks in the folder `name`, opened for the file at `path`.
    Chunks { name: String, mtime: i64, path: String },
}

impl Session {
    fn write(&self) -> String {
        match self {
            Session::Whole { name, mtime } => format!("whole:{name}:{mtime}"),
            Session::Chunks { name, mtime, path } => format!("chunks:{name}:{mtime}:{path}"),
        }
    }

    fn read(address: &str) -> Option<Self> {
        let mut parts = address.splitn(4, ':');
        let (kind, name, mtime) = (parts.next()?, parts.next()?.to_owned(), parts.next()?.parse().ok()?);
        // The name becomes a part of an address: only one made here is taken.
        let is_ours = name.strip_prefix("k1drive-").is_some_and(|random| !random.is_empty() && random.bytes().all(|b| b.is_ascii_hexdigit()));
        match (kind, parts.next()) {
            ("whole", None) if is_ours => Some(Session::Whole { name, mtime }),
            ("chunks", Some(path)) if is_ours => Some(Session::Chunks { name, mtime, path: path.to_owned() }),
            _ => None,
        }
    }
}

/// Where a content goes, and the tag of the content there now; none for a new file.
struct Destination {
    path: String,
    etag: Option<String>,
}

impl Destination {
    fn place(&self) -> Place<'_> {
        match &self.etag {
            Some(etag) => Place::Holds(etag),
            None => Place::Free,
        }
    }
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") }
}

impl NextcloudDrive {
    /// The item `id` where it is now, at a server in the state the rows are of.
    async fn locate_for_write(&self, id: &CloudItemId) -> Result<Located, CloudError> {
        let found = self.locate(id).await;
        match &found {
            Ok(found) => self.feed.check_server_state_to_write(&self.client, Some(&found.entry)).await?,
            Err(CloudError::NotFound) => self.feed.check_server_state_to_write(&self.client, None).await?,
            Err(_) => {}
        }
        found
    }

    /// The item `id` where it is now, if it still is what `precondition` says for a write of
    /// `kind`. A precondition that says nothing lets nothing through.
    async fn find_for_write(&self, id: &CloudItemId, precondition: &WritePrecondition, kind: WriteKind) -> Result<(Located, CloudItemState), CloudError> {
        let found = self.locate_for_write(id).await?;
        let state = self.state_of(&found).await?;
        if found.path.is_empty() {
            return Err(CloudError::Failed("the root of the drive is never changed".into()));
        }
        match precondition.is_met_by(&state, kind) {
            true => Ok((found, state)),
            false => Err(CloudError::ItemChanged),
        }
    }

    /// The path a new item `name` of the folder `parent` gets.
    async fn new_path(&self, parent: &CloudItemId, name: &str) -> Result<String, CloudError> {
        if matches!(name, "" | "." | "..") || name.contains('/') {
            return Err(CloudError::Refused(format!("{name:?} is no name of a file")));
        }
        let folder = self.locate_for_write(parent).await?;
        match self.state_of(&folder).await?.kind {
            CloudItemKind::Directory => Ok(join(&folder.path, name)),
            CloudItemKind::File => Err(CloudError::NotFound),
        }
    }

    async fn destination(&self, target: &UploadTarget) -> Result<Destination, CloudError> {
        match target {
            UploadTarget::NewFile { parent, name, .. } => Ok(Destination { path: self.new_path(parent, name).await?, etag: None }),
            UploadTarget::Existing { item, precondition } => {
                let (found, state) = self.find_for_write(item, precondition, WriteKind::Content).await?;
                match state.kind {
                    CloudItemKind::File => Ok(Destination { path: found.path, etag: Some(found.entry.etag) }),
                    CloudItemKind::Directory => Err(CloudError::ItemChanged),
                }
            }
        }
    }

    /// The item a write left at `path`. What cannot be read leaves the write's fate to be read,
    /// for the write is done.
    async fn written_state(&self, path: String) -> Result<CloudItemState, CloudError> {
        let read = async {
            let entry = self.client.read_entry(&path).await?;
            self.state_of(&Located { path, entry }).await
        };
        read.await.map_err(|error| CloudError::Transient(format!("what was written could not be read: {error}")))
    }

    /// The item `id` the server said a write made or wrote, wherever it went since. Where it is not
    /// found, the write's fate is left to be read.
    async fn made_item(&self, id: &str) -> Result<CloudItemState, CloudError> {
        let read = async { self.state_of(&self.locate(&CloudItemId::new(id)).await?).await };
        read.await.map_err(|error| CloudError::Transient(format!("what was written is not where it was written: {error}")))
    }

    /// The item a content sent to `path` is in, with the hash the server took of it. Another
    /// content there by now is not the one sent: the step reads what became of it.
    async fn sent_state(&self, path: String, taken: TakenContent) -> Result<CloudItemState, CloudError> {
        let mut state = self.written_state(path).await?;
        if let Some(made) = taken.item.as_deref().filter(|made| *made != state.item.item_id.as_str()) {
            // Another item took the place of the one the content went into, whatever its tag.
            state = self.made_item(made).await?;
        }
        let Some(content) = &mut state.content else {
            return Err(CloudError::Transient("a folder took the place of the file that was sent".into()));
        };
        if taken.etag.is_none() || content.content_tag.as_ref().map(|tag| tag.as_str()) != taken.etag.as_deref() {
            return Err(CloudError::Transient("the file changed right after it was sent".into()));
        }
        match taken.sha1 {
            Some(sha1) => content.hash = Some(ContentHash::new(sha1)),
            // The hash kept is the one sent along: it says nothing of what arrived.
            None => return self.with_own_hash(state, HashBy::Server).await,
        }
        Ok(state)
    }

    /// Verify the version just observed. Empty content has a known hash.
    pub(super) async fn with_own_hash(&self, found: CloudItemState, by: HashBy) -> Result<CloudItemState, CloudError> {
        self.with_own_hash_while(found, by, &|| true).await
    }

    /// [`with_own_hash`](Self::with_own_hash), the server asked only while `may_change` answers
    /// yes: when it starts, and again right before the request, since the item may take a while
    /// to find. Where it answers no, the hash is taken of a download.
    pub(super) async fn with_own_hash_while(&self, mut found: CloudItemState, by: HashBy, may_change: &(dyn Fn() -> bool + Send + Sync)) -> Result<CloudItemState, CloudError> {
        let by = if by == HashBy::Server && !may_change() { HashBy::Download } else { by };
        let Some(content) = &mut found.content else { return Ok(found) };
        let size = content.size;
        let is_empty = size == Some(0);
        content.hash = is_empty.then(|| Sha1Hasher::new().finish());
        // With no size there is nothing to hold a download to: no hash, and nothing is proven.
        let Some(size) = size.filter(|_| !is_empty) else { return Ok(found) };
        let changed = || CloudError::Transient("the file changed at the server while its hash was asked for".into());
        // The server is asked to change the hash it keeps: a write.
        let at = match by {
            HashBy::Server => self.locate_for_write(&found.item.item_id).await?,
            HashBy::Download => self.locate(&found.item.item_id).await?,
        };
        let tag = found.content.as_ref().and_then(|content| content.content_tag.as_ref()).map(|tag| tag.as_str());
        if tag != Some(at.entry.etag.as_str()) {
            return Err(changed());
        }
        let verify = async {
            let taken = match by {
                HashBy::Server if may_change() => self.client.take_sha1(&at.path, &at.entry.etag).await?,
                HashBy::Server | HashBy::Download => None,
            };
            match taken {
                Some(hash) => Ok(hash),
                None => self.client.hash_download(&at.path, &at.entry.etag, size).await,
            }
        };
        let sha1 = verify.await.map_err(|error| match error {
            CloudError::ItemChanged | CloudError::NotFound => changed(),
            error => error,
        })?;
        if let Some(content) = &mut found.content {
            content.hash = Some(ContentHash::new(sha1));
        }
        Ok(found)
    }

    pub(super) async fn send_empty(&self, target: &UploadTarget, mtime: i64) -> Result<CloudItemState, CloudError> {
        let to = self.destination(target).await?;
        let sha1 = Sha1Hasher::new().finish();
        let taken = self.client.put_file(&to.path, to.place(), None, ContentFacts { mtime, sha1: sha1.as_str() }).await?;
        self.sent_state(to.path, taken).await
    }

    pub(super) async fn open_session(&self, target: &UploadTarget, size: u64, mtime: i64) -> Result<UploadSession, CloudError> {
        let name = format!("k1drive-{}", super::random_name()?);
        if size <= PART_SIZE {
            // Where it goes is asked when it is sent, in one request.
            return Ok(UploadSession { address: Session::Whole { name, mtime }.write(), expires_at: None, size });
        }
        if size.div_ceil(PART_SIZE) > MAX_PARTS {
            return Err(CloudError::TooLarge);
        }
        let to = self.destination(target).await?;
        if to.etag.is_none() {
            // Found out now, not after the whole content went up.
            match self.client.read_entry(&to.path).await {
                Ok(_) => return Err(CloudError::NameTaken),
                Err(CloudError::NotFound) => {}
                Err(error) => return Err(error),
            }
        }
        self.client.open_chunks(&name, &to.path).await?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64);
        Ok(UploadSession { address: Session::Chunks { name, mtime, path: to.path }.write(), expires_at: Some(now + SESSION_SECONDS), size })
    }

    pub(super) async fn send_part(&self, target: &UploadTarget, session: &UploadSession, part: &UploadPart) -> Result<UploadPartAnswer, CloudError> {
        let is_last = part.end() >= session.size;
        match Session::read(&session.address).ok_or(CloudError::UploadSessionEnded)? {
            Session::Whole { mtime, .. } => {
                if part.offset() != 0 || part.end() != session.size {
                    return Err(CloudError::UploadSessionEnded);
                }
                let sha1 = sha1_up_to_end(part).await?;
                let to = self.destination(target).await?;
                let taken = self.client.put_file(&to.path, to.place(), Some(part), ContentFacts { mtime, sha1: &sha1 }).await?;
                Ok(UploadPartAnswer::Done(Box::new(self.sent_state(to.path, taken).await?)))
            }
            Session::Chunks { name, mtime, path } => {
                if part.offset() % PART_SIZE != 0 || (!is_last && part.length() != PART_SIZE) || part.end() > session.size {
                    return Err(CloudError::UploadSessionEnded);
                }
                // The upload is gone: dropped by the server, or put together already.
                let ended = |error| if matches!(error, CloudError::NotFound) { CloudError::UploadSessionEnded } else { error };
                // Every part is a write, which a server put back from a backup is not sent.
                self.feed.check_server_state_to_write(&self.client, None).await?;
                self.client.put_chunk(&name, part.offset() / PART_SIZE + 1, &path, session.size, part).await.map_err(ended)?;
                if !is_last {
                    return Ok(UploadPartAnswer::More(UploadProgress { next_offset: part.end(), expires_at: session.expires_at }));
                }
                let sha1 = sha1_up_to_end(part).await?;
                let to = self.destination(target).await?;
                // The server was told where the content goes when the upload was opened.
                if to.path != path {
                    return Err(CloudError::UploadSessionEnded);
                }
                let taken = self.client.put_chunks_together(&name, &path, to.place(), session.size, ContentFacts { mtime, sha1: &sha1 }).await.map_err(ended)?;
                Ok(UploadPartAnswer::Done(Box::new(self.sent_state(path, taken).await?)))
            }
        }
    }

    /// The chunks the server has whole, from the first on. The last part is never counted: it is
    /// sent again, and puts them together.
    pub(super) async fn read_progress(&self, session: &UploadSession) -> Result<UploadPartAnswer, CloudError> {
        let Some(Session::Chunks { name, .. }) = Session::read(&session.address) else { return Err(CloudError::UploadSessionEnded) };
        let chunks = self.client.list_chunks(&name).await.map_err(|error| if matches!(error, CloudError::NotFound) { CloudError::UploadSessionEnded } else { error })?;
        let last = session.size.div_ceil(PART_SIZE);
        let whole = (1..last).take_while(|number| chunks.contains(&(*number, PART_SIZE))).count() as u64;
        Ok(UploadPartAnswer::More(UploadProgress { next_offset: whole * PART_SIZE, expires_at: session.expires_at }))
    }

    pub(super) async fn drop_session(&self, address: &str) -> Result<(), CloudError> {
        match Session::read(address) {
            Some(Session::Chunks { name, .. }) => {
                self.feed.check_server_state_to_write(&self.client, None).await?;
                self.client.drop_chunks(&name).await
            }
            Some(Session::Whole { .. }) | None => Ok(()),
        }
    }

    pub(super) async fn make_folder(&self, parent: &CloudItemId, name: &str) -> Result<CloudItemState, CloudError> {
        let path = self.new_path(parent, name).await?;
        let made = self.client.make_folder(&path).await?;
        let mut state = self.written_state(path).await?;
        if let Some(made) = made.as_deref().filter(|made| *made != state.item.item_id.as_str()) {
            // Another folder took the place of the one made: it is never taken for it.
            state = self.made_item(made).await?;
        }
        match state.kind {
            CloudItemKind::Directory => Ok(state),
            CloudItemKind::File => Err(CloudError::Transient("a file took the place of the folder that was made".into())),
        }
    }

    pub(super) async fn move_to(&self, item: &CloudItemId, to: &ItemMove, precondition: &WritePrecondition) -> Result<CloudItemState, CloudError> {
        let (found, before) = self.find_for_write(item, precondition, WriteKind::Item).await?;
        let (folder, name) = found.path.rsplit_once('/').unwrap_or(("", &found.path));
        let name = to.name.as_deref().unwrap_or(name);
        let path = match &to.parent {
            Some(parent) => self.new_path(parent, name).await?,
            None => join(folder, name),
        };
        let etag = (before.kind == CloudItemKind::File).then_some(found.entry.etag.as_str());
        if path != found.path {
            self.client.move_entry(&found.path, &path, etag).await?;
        }
        let mut new_mtime = None;
        if let (Some(mtime), Some(etag)) = (to.mtime, etag) {
            if before.content.as_ref().is_some_and(|content| content.mtime != mtime) {
                // After a move its fate is read whatever came of this. The second write is held
                // to the server's state again: the first took a while.
                let set = async {
                    self.feed.check_server_state_to_write(&self.client, None).await?;
                    self.client.set_mtime(&path, etag, mtime).await
                };
                set.await.map_err(|error| match path == found.path {
                    true => error,
                    false => CloudError::Transient(format!("the item moved, and its time was not set: {error}")),
                })?;
                new_mtime = Some(mtime);
            }
        }
        let state = self.written_state(path).await?;
        if state.item != before.item {
            return Err(CloudError::Transient("another item took the place of the one that was moved".into()));
        }
        // A second writer can choose the same size and timestamp after PROPPATCH.
        if new_mtime.is_some() && state.content.as_ref().is_some_and(|content| Some(content.mtime) == new_mtime) {
            return self.with_own_hash(state, HashBy::Server).await;
        }
        Ok(state)
    }

    pub(super) async fn remove(&self, item: &CloudItemId, precondition: &WritePrecondition) -> Result<(), CloudError> {
        let (found, state) = self.find_for_write(item, precondition, WriteKind::Item).await?;
        let removed = match state.kind {
            CloudItemKind::File => self.client.delete(&found.path, Some(&found.entry.etag)).await,
            CloudItemKind::Directory => self.remove_folder_found(item).await,
        };
        self.gone_by_id(item, removed).await
    }

    pub(super) async fn remove_folder(&self, item: &CloudItemId) -> Result<(), CloudError> {
        let removed = self.remove_folder_found(item).await;
        self.gone_by_id(item, removed).await
    }

    async fn remove_folder_found(&self, item: &CloudItemId) -> Result<(), CloudError> {
        let found = self.locate_for_write(item).await?;
        let listed = self.feed.listed_tag_of(item).await?;
        if listed.as_ref().map(|tag| tag.as_str()) == Some(found.entry.etag.as_str()) {
            self.feed.check_known_whole(&self.client, &self.drive_id().await?, item, &found.path, &found.entry.etag).await?;
        } else if listed.is_some() {
            // Changed since it was listed: one answer that it is empty may lack what came.
            self.feed.doubt(item.clone());
            return Err(CloudError::ItemChanged);
        } else {
            // Never listed whole, as one made here just now: empty on one answer.
            let listing = self.client.list_folder(&found.path).await?;
            self.feed.check_server_state_to_write(&self.client, Some(&listing.folder)).await?;
            if listing.folder.id != found.entry.id || !listing.children.is_empty() {
                return Err(CloudError::ItemChanged);
            }
        }
        self.client.delete(&found.path, None).await
    }

    /// `removed`, the answer of a removal of `item`. Nothing at its path tells nothing of the item,
    /// which may have moved away just then: it is gone only where the server has nothing of its id,
    /// and changed where it has.
    async fn gone_by_id(&self, item: &CloudItemId, removed: Result<(), CloudError>) -> Result<(), CloudError> {
        let Err(CloudError::NotFound) = removed else { return removed };
        match self.client.find_path(item.as_str()).await? {
            Some(_) => Err(CloudError::ItemChanged),
            None => {
                self.feed.check_server_state_to_write(&self.client, None).await?;
                Err(CloudError::NotFound)
            }
        }
    }
}

#[cfg(test)]
mod tests;
