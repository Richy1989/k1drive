//! What changed on the drive, found by comparing: Nextcloud has no feed of changes
//! ([`ChangeFeed`]).
//!
//! A folder's tag moves with everything below it. What the folder's store holds was listed at the
//! tags it keeps ([`KnownFolders`]), so a read begins at the root's tag and lists only the folders
//! whose tag is another, and those with none. A drive where nothing changed costs one request. A
//! full listing is the same read with no tag kept.
//!
//! **What is to be listed is the store's to say.** A page tells the tag of each folder it listed,
//! and takes away the tag of each folder found in it that has another one now: in one transaction
//! with the items. So at any moment the store knows which folders are still to be listed, and a read
//! that was cut short, by a failure or a restart, goes on with those.
//!
//! **What is missing is not gone.** An item that is missing from its folder may have moved to one
//! that was read before. The folder then keeps no tag, so that it is listed again whatever happens.
//! Only when all was listed, and the root's tag, read again, did not move since the last pass began,
//! is what was found nowhere looked for by its id; and only what the server does not have under its
//! id either is said to be gone. One it has is told where it is: a file can be in two places at
//! once, when it is shared with the person twice.
//!
//! **The drive changes while it is read.** A root's tag that moved begins another pass. A drive that
//! does not come to rest ends a read of changes all the same, with what is there and nothing gone;
//! a full listing it fails.
//!
//! A folder the server does not list is left as it was last known, with all below it, and asked for
//! again at every read; the rest goes on. It refuses to (403), or fails at it and answers for the
//! rest. A full listing says it is unread.
//!
//! **A busy server.** What was answered beside a request that failed is kept, so every page goes on
//! by something or the read fails. A server that asks to wait (429) is asked nothing until then, and
//! the read goes on from the rows.
//!
//! **A server put back from a backup** lacks files nobody deleted. It says another data fingerprint
//! then, which is read with the root: at the beginning of every read, a full listing too, and before
//! anything is said to be gone. Every folder's listing says it too, and is told only if it is the
//! same: what is older there would replace what is newer here. The read fails, and no row is written.
//!
//! **State owned:** where the read under way stands: what it listed in this pass, what it missed,
//! what is not listed. All of it can be lost: without it the read begins again from what the store
//! keeps. A read that fails loses it.
//!
//! **Answers for:** a cursor says only whether a full listing is under way. What a page is compared
//! with is read from the store before the page is asked of the server, so that an item a step made
//! meanwhile is not missed in it. A cursor this build did not write is expired.
//!
//! **Tested without the rest**, against the fake server and a store in memory:
// test: a_full_listing_tells_every_item_after_its_folder
// test: a_drive_where_nothing_changed_costs_one_request
// test: only_the_folders_that_changed_are_listed_again
// test: an_item_moved_is_told_at_its_new_place_and_is_not_gone
// test: an_item_moved_while_the_drive_is_listed_is_not_missed
// test: a_drive_that_never_rests_tells_what_is_new_and_nothing_gone
// test: a_folder_not_found_once_is_looked_for_again
// test: an_item_deleted_is_gone_with_all_that_was_in_it
// test: a_server_that_fails_makes_nothing_gone
// test: a_folder_the_server_refuses_to_list_stops_nothing_else
// test: a_refused_root_fails_the_read
// test: a_folder_refused_in_a_full_listing_is_unread_until_it_can_be_listed
// test: a_folder_is_not_known_whole_while_one_below_it_is_refused
// test: a_read_of_changes_cut_short_is_told_again_from_where_it_began
// test: a_cursor_of_another_build_is_expired
// test: a_read_after_a_restart_lists_only_what_changed
// test: an_item_missing_from_a_folder_is_missed_again_after_a_restart
// test: an_item_the_server_still_has_is_not_gone_because_its_folder_lacks_it
// test: an_item_shared_twice_stays_while_one_place_has_it
// test: a_folder_moved_with_its_old_tag_is_listed_where_it_is
// test: a_folder_moved_before_it_was_listed_is_listed_where_it_is_found_later
// test: many_items_gone_at_once_are_each_looked_for
// test: a_root_of_another_id_fails_the_read
// test: a_request_that_fails_loses_no_answer_beside_it
// test: a_folder_that_cannot_be_read_stops_nothing_else
// test: a_server_that_asks_to_wait_is_asked_nothing_until_then
// test: a_server_put_back_from_a_backup_fails_every_read
// test: a_server_put_back_while_it_is_read_makes_nothing_gone
// test: nothing_older_is_told_of_a_server_put_back_while_it_is_read
// test: an_answer_that_does_not_say_where_an_item_is_makes_nothing_gone
// test: an_item_found_by_its_id_and_not_read_stays_in_a_full_listing
// test: finding_a_folder_by_id_preserves_its_unlisted_children
// test: an_old_folder_answer_cannot_lift_the_restore_hold
// test: a_root_that_changed_during_search_requires_another_pass_before_removal
// test: an_item_moved_out_of_a_folder_that_is_gone_into_one_not_read_stays

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use futures_util::{StreamExt, TryStreamExt};
use k1drive_cloud::{
    ChangeCursor, ChangeFeedFrom, ChangePage, ChangePageEnd, CloudChange, CloudError, CloudItemId, CloudItemKind, CloudItemState, DriveId, ItemTag, KnownChild, KnownFolder, KnownFolders, LeftOut, Placement, ServerState,
};
use tokio::sync::Mutex;

use super::item_state::to_item_state;
use crate::webdav::multistatus::DavEntry;
use crate::webdav::{FolderListing, WebDavClient};

/// How many folders a page lists, and how many of them at once.
const FOLDERS_PER_PAGE: usize = 32;
const FOLDERS_AT_ONCE: usize = 4;

/// How many items are looked for by their ids in one request.
const IDS_PER_SEARCH: usize = 50;

/// How many passes a full listing makes over a drive that keeps changing, before it is left for
/// the next cycle; and how many a read of changes makes, before it ends with what it found.
const MAX_PASSES: u32 = 20;
const MAX_PASSES_OF_CHANGES: u32 = 3;

/// How often a folder that fails is asked for in a pass, while others beside it are answered.
const TRIES: u32 = 2;

/// What became of the listing of one folder.
enum FolderAnswer {
    Listed(FolderListing),
    /// It was not at its path.
    NotThere,
    /// The server does not list it: it refuses to, or fails at it and not at the rest.
    Unlisted,
}

/// What became of asking for a folder.
enum Answer {
    Given(Asked),
    /// The request failed, for a reason that may pass.
    Failed(KnownFolder, CloudError),
    /// Not asked for: a request before it failed.
    NotAsked,
}

/// A folder asked for, with what was known to be in it before.
struct Asked {
    folder: KnownFolder,
    known: HashMap<CloudItemId, KnownChild>,
    answer: FolderAnswer,
}

/// The reading of one drive's changes.
pub(crate) struct ChangeFeed {
    known: std::sync::Mutex<Option<Weak<dyn KnownFolders>>>,
    reading: Mutex<Option<Reading>>,
    /// Folders whose listing lacked something, though their tags did not move: told to be listed
    /// again by the next page.
    doubted: std::sync::Mutex<BTreeSet<CloudItemId>>,
}

impl Default for ChangeFeed {
    fn default() -> Self {
        Self { known: std::sync::Mutex::new(None), reading: Mutex::new(None), doubted: std::sync::Mutex::default() }
    }
}

/// Where a read stands.
struct Reading {
    /// The cursor it is asked to go on from.
    awaited: ChangeCursor,
    is_full: bool,
    /// Counted from 1.
    pass: u32,
    /// The root's tag as this pass began; `None` until it is read.
    root_tag: Option<String>,
    /// Whether nothing was asked for since `root_tag` was read.
    is_root_fresh: bool,
    /// The folders this pass asked for.
    asked: Arc<HashSet<CloudItemId>>,
    /// The folders that were not at their path, with those above them.
    not_there: BTreeMap<CloudItemId, Vec<CloudItemId>>,
    /// The folders the server does not list.
    unlisted: BTreeSet<CloudItemId>,
    /// How often this pass asked in vain for a folder that may be answered yet.
    failures: BTreeMap<CloudItemId, u32>,
    /// What was in a folder, is not in its listing and was found nowhere else, by the folder.
    missing: BTreeMap<CloudItemId, BTreeSet<CloudItemId>>,
}

/// What a page tells, and whether the read ends with it.
struct Found {
    changes: Vec<CloudChange>,
    is_end: bool,
}

const FULL: &str = "folders:full:";
const CHANGES: &str = "folders:changes:";

impl Reading {
    fn begin(is_full: bool) -> Self {
        Self {
            awaited: ChangeCursor::new(""),
            is_full,
            pass: 1,
            root_tag: None,
            is_root_fresh: false,
            asked: Arc::default(),
            not_there: BTreeMap::new(),
            unlisted: BTreeSet::new(),
            failures: BTreeMap::new(),
            missing: BTreeMap::new(),
        }
    }

    fn begin_next_pass(&mut self) {
        self.pass += 1;
        self.root_tag = None;
        self.asked = Arc::default();
        self.not_there.clear();
        self.failures.clear();
        // A folder that missed something has no tag: it is listed again, and misses it again.
        self.missing.clear();
    }

    fn missing_items(&self) -> impl Iterator<Item = &CloudItemId> {
        self.missing.values().flatten()
    }

    /// The folders this pass does not ask for: each is asked for once; and what is below one that
    /// is not listed, not there or missing has no path to ask at.
    fn left_out(&self) -> LeftOut {
        let with_all_below = self.unlisted.iter().chain(self.not_there.keys()).chain(self.missing_items()).cloned().collect();
        LeftOut { folders: Arc::clone(&self.asked), with_all_below: Arc::new(with_all_below) }
    }

    /// Takes the answers for the folders asked for. What there is to tell of them.
    fn take_answers(&mut self, answers: Vec<Asked>, drive: &DriveId) -> Vec<CloudChange> {
        let mut changes = Vec::new();
        let mut unread = Vec::new();
        // The tag each folder is kept with from now on; with none, it is to be listed.
        let mut tags: BTreeMap<CloudItemId, Option<String>> = BTreeMap::new();
        // Where this page has each item: where two folders have it, the one told last.
        let mut places: HashMap<CloudItemId, CloudItemId> = HashMap::new();
        let mut listed = Vec::new();
        for Asked { folder, known, answer } in answers {
            let id = folder.item_id;
            Arc::make_mut(&mut self.asked).insert(id.clone());
            match answer {
                FolderAnswer::Listed(listing) => {
                    self.unlisted.remove(&id);
                    self.missing.remove(&id);
                    tags.insert(id.clone(), Some(listing.folder.etag.clone()));
                    for (_, entry) in &listing.children {
                        if let Some(earlier) = places.insert(CloudItemId::new(entry.id.as_str()), id.clone()).filter(|earlier| *earlier != id) {
                            tags.insert(earlier, None);
                        }
                    }
                    listed.push((id, known, listing));
                }
                FolderAnswer::NotThere => {
                    self.not_there.insert(id, folder.above);
                }
                FolderAnswer::Unlisted => {
                    if self.unlisted.insert(id.clone()) {
                        tracing::warn!("Nextcloud does not list the folder {}: what is in it is left as it was", id.as_str());
                        if self.is_full {
                            unread.push(CloudChange::Unread(id));
                        }
                    }
                }
            }
        }
        for (folder, known, listing) in &listed {
            for (name, entry) in &listing.children {
                let state = to_item_state(entry, drive, Some(folder.as_str()), name);
                let id = state.item.item_id.clone();
                let before = known.get(&id);
                if state.kind == CloudItemKind::Directory {
                    self.take_folder_seen(&state, &entry.etag, before, &mut tags);
                }
                let is_as_known = before.is_some_and(|before| before.item_tag == state.item_tag && before.placement == state.placement);
                if self.is_full || !is_as_known {
                    changes.push(CloudChange::Present(state));
                }
            }
        }
        for missing in self.missing.values_mut() {
            missing.retain(|id| !places.contains_key(id));
        }
        for (folder, known, _) in listed {
            let missing: BTreeSet<CloudItemId> = known.into_keys().filter(|id| !places.contains_key(id)).collect();
            if !missing.is_empty() {
                // The folder above says that they are not there: nothing is left to look for. One
                // that was asked for there is asked for once more where a later page finds it.
                for id in &missing {
                    if self.not_there.remove(id).is_some() {
                        Arc::make_mut(&mut self.asked).remove(id);
                    }
                }
                tags.insert(folder.clone(), None);
                self.missing.insert(folder, missing);
            }
        }
        changes.append(&mut unread);
        changes.extend(tags.into_iter().map(|(folder, tag)| CloudChange::Listed { folder, tag: tag.map(ItemTag::new) }));
        changes
    }

    /// The folder `state` is in a listing, with the tag `etag`: it is to be listed, unless it was at
    /// this very tag.
    fn take_folder_seen(&mut self, state: &CloudItemState, etag: &str, before: Option<&KnownChild>, tags: &mut BTreeMap<CloudItemId, Option<String>>) {
        let id = &state.item.item_id;
        if state.placement != Placement::Placed {
            // What is in it is not shown and not read: it is done with, until it is one that is.
            tags.insert(id.clone(), Some(format!("closed:{etag}")));
            return;
        }
        if self.not_there.remove(id).is_some() {
            // It is somewhere: there it is asked for once more.
            Arc::make_mut(&mut self.asked).remove(id);
        }
        match tags.get(id) {
            // Listed by this page too, before this listing or after it.
            Some(Some(listed)) if listed == etag => {}
            Some(None) => {}
            Some(Some(_)) => {
                tags.insert(id.clone(), None);
            }
            // One that was in another folder may be kept with a tag that is not known here.
            None if before.and_then(|before| before.listed_tag.as_ref()).is_none_or(|listed| listed.as_str() != etag) => {
                tags.insert(id.clone(), None);
            }
            None => {}
        }
    }
}

/// `error` of a request for the root: the drive is there, whatever this answer says.
fn root_not_read(error: CloudError) -> CloudError {
    match error {
        CloudError::NotFound => CloudError::Transient("Nextcloud did not find the root of the drive".into()),
        error => error,
    }
}

fn no_folder() -> CloudError {
    CloudError::Failed("there is no folder to compare the drive with".into())
}

/// The root as it is now, of a server in the state the rows are of: one that was put back from a
/// backup fails the read.
async fn read_root(client: &WebDavClient, known: &dyn KnownFolders, starts_listing: bool) -> Result<DavEntry, CloudError> {
    client.check_wait()?;
    let root = client.read_entry("").await.map_err(root_not_read)?;
    // Check the identity before allowing a matching mark to clear a restore hold.
    if !matches!(root.kind, crate::webdav::multistatus::DavKind::Folder { .. }) || known.find_root().await?.is_some_and(|known| known.item_id.as_str() != root.id) {
        return Err(CloudError::Failed("the root of the Nextcloud drive is another folder than it was: nothing is compared with it".into()));
    }
    compare_state(known, root.data_fingerprint.as_deref(), starts_listing).await?;
    Ok(root)
}

async fn compare_state(known: &dyn KnownFolders, fingerprint: Option<&str>, starts_listing: bool) -> Result<(), CloudError> {
    match known.compare_server_state(fingerprint, starts_listing).await? {
        ServerState::Same => Ok(()),
        ServerState::Another => Err(CloudError::ServerRestored),
        ServerState::NotSaid => Err(CloudError::Transient("Nextcloud does not say any more whether it was restored from a backup".into())),
    }
}

/// Refuses `entry` where the server it is of is not in the state the rows are of. One that does not
/// say it is held to the root.
async fn check_state_of(client: &WebDavClient, known: &dyn KnownFolders, entry: &DavEntry) -> Result<(), CloudError> {
    match &entry.data_fingerprint {
        Some(fingerprint) => compare_state(known, Some(fingerprint), false).await,
        None => read_root(client, known, false).await.map(drop),
    }
}

/// What a read needs: the server, the rows and the drive.
struct Reader<'a> {
    client: &'a WebDavClient,
    known: Arc<dyn KnownFolders>,
    drive: &'a DriveId,
}

impl Reader<'_> {
    /// The next page of `reading`.
    async fn read_page(&self, reading: &mut Reading) -> Result<Found, CloudError> {
        if reading.root_tag.is_none() {
            let root = self.known.find_root().await?.ok_or(CloudError::ChangeFeedExpired)?;
            let entry = read_root(self.client, &*self.known, reading.pass == 1).await?;
            reading.is_root_fresh = true;
            if root.listed_tag.as_ref().map(ItemTag::as_str) != Some(entry.etag.as_str()) {
                let folder = KnownFolder { item_id: root.item_id, above: Vec::new(), path: Vec::new() };
                return self.list(reading, vec![folder]).await;
            }
            reading.root_tag = Some(entry.etag);
        }
        let folders = self.known.list_unlisted(reading.left_out(), FOLDERS_PER_PAGE).await?;
        match folders.is_empty() {
            false => self.list(reading, folders).await,
            true => self.end_pass(reading).await,
        }
    }

    /// Lists `folders`.
    async fn list(&self, reading: &mut Reading, folders: Vec<KnownFolder>) -> Result<Found, CloudError> {
        reading.is_root_fresh = false;
        let has_failed = AtomicBool::new(false);
        let answers: Vec<Answer> = futures_util::stream::iter(folders).map(|folder| self.ask(folder, &has_failed)).buffered(FOLDERS_AT_ONCE).try_collect().await?;
        let mut answers = self.take_failures(reading, answers).await?;
        if let Some(Asked { folder, answer: FolderAnswer::Listed(listing), .. }) = answers.first_mut() {
            if folder.path.is_empty() {
                // It may have moved since it was read alone: what was listed is what counts.
                reading.root_tag = Some(listing.folder.etag.clone());
            }
        }
        Ok(Found { changes: reading.take_answers(answers, self.drive), is_end: false })
    }

    /// The answers of a page, without those that failed: what was answered beside them is kept, and
    /// they are asked for again by the next page. One that fails again, or with nothing answered
    /// beside it while the server answers for the root, is a folder the server does not list, as one
    /// on another storage that is down. Where the server does not answer at all, or asks to wait and
    /// answered nothing, the read fails.
    async fn take_failures(&self, reading: &mut Reading, answers: Vec<Answer>) -> Result<Vec<Asked>, CloudError> {
        let (mut given, mut failed) = (Vec::new(), Vec::new());
        for answer in answers {
            match answer {
                Answer::Given(asked) => given.push(asked),
                Answer::Failed(folder, error) => failed.push((folder, error)),
                Answer::NotAsked => {}
            }
        }
        let is_any_given = !given.is_empty();
        if !is_any_given {
            if let Some((_, wait)) = failed.iter().find(|(_, error)| matches!(error, CloudError::Throttled { .. })) {
                return Err(wait.clone());
            }
            read_root(self.client, &*self.known, false).await?;
        }
        for (folder, error) in failed {
            if matches!(error, CloudError::Throttled { .. }) {
                continue;
            }
            let failures = reading.failures.entry(folder.item_id.clone()).or_default();
            *failures += 1;
            if !is_any_given || *failures >= TRIES {
                tracing::info!("the folder {} cannot be listed: {error}", folder.item_id.as_str());
                given.push(Asked { folder, known: HashMap::new(), answer: FolderAnswer::Unlisted });
            }
        }
        Ok(given)
    }

    /// Asks for `folder`, unless a request of its page failed before (`has_failed`): a server that is
    /// down or busy is not asked for the rest.
    async fn ask(&self, folder: KnownFolder, has_failed: &AtomicBool) -> Result<Answer, CloudError> {
        if has_failed.load(Ordering::Relaxed) {
            return Ok(Answer::NotAsked);
        }
        let answer = self.ask_for(folder).await;
        if !matches!(answer, Ok(Answer::Given(_))) {
            has_failed.store(true, Ordering::Relaxed);
        }
        answer
    }

    async fn ask_for(&self, folder: KnownFolder) -> Result<Answer, CloudError> {
        // Before the request: what a step makes while it is under way is not missed in its answer.
        let known = self.known.list_children(&folder.item_id).await?.into_iter().map(|child| (child.item_id.clone(), child)).collect();
        let is_root = folder.path.is_empty();
        let listing = match self.client.check_wait() {
            Ok(()) => self.client.list_folder(&folder.path.join("/")).await,
            Err(wait) => Err(wait),
        };
        let answer = match listing {
            // Another folder may have come to that path.
            Ok(listing) if listing.folder.id == folder.item_id.as_str() => {
                check_state_of(self.client, &*self.known, &listing.folder).await?;
                FolderAnswer::Listed(listing)
            }
            // The root is the whole drive: it is no folder to go on without.
            Ok(_) | Err(CloudError::NotFound) if is_root => return Err(root_not_read(CloudError::NotFound)),
            Ok(_) | Err(CloudError::NotFound) => FolderAnswer::NotThere,
            Err(CloudError::Forbidden) if !is_root => FolderAnswer::Unlisted,
            Err(error @ (CloudError::Transient(_) | CloudError::Throttled { .. })) if !is_root => return Ok(Answer::Failed(folder, error)),
            Err(error) => return Err(error),
        };
        Ok(Answer::Given(Asked { folder, known, answer }))
    }

    /// After a pass, the root read again: the read's end, or another pass.
    async fn end_pass(&self, reading: &mut Reading) -> Result<Found, CloudError> {
        let is_at_rest = reading.is_root_fresh || {
            let root = read_root(self.client, &*self.known, false).await?;
            reading.root_tag.as_ref() == Some(&root.etag)
        };
        // One below a folder that is not listed or is missing is not looked for.
        let hidden: BTreeSet<&CloudItemId> = reading.unlisted.iter().chain(reading.missing_items()).collect();
        let not_found: Vec<&Vec<CloudItemId>> = reading.not_there.values().filter(|above| !above.iter().any(|above| hidden.contains(above))).collect();
        if is_at_rest && not_found.is_empty() {
            return Ok(Found { changes: self.tell_missing(reading).await?, is_end: true });
        }
        if !reading.is_full && reading.pass >= MAX_PASSES_OF_CHANGES {
            // An upload of many files moves the root's tag for as long as it goes on. What is missing
            // stays so, for its folder is to be listed again.
            return Ok(Found { changes: Vec::new(), is_end: true });
        }
        if reading.pass >= MAX_PASSES {
            // The end of a full listing would take what it missed for gone: it has no such end.
            return Err(CloudError::Transient("the drive changes faster than it can be listed".into()));
        }
        // Where no tag moved, only the folders above say where one is that was not found.
        let above: BTreeSet<CloudItemId> = not_found.into_iter().flatten().cloned().collect();
        let changes = above.into_iter().map(|folder| CloudChange::Listed { folder, tag: None }).collect();
        reading.begin_next_pass();
        Ok(Found { changes, is_end: false })
    }

    /// What became of the items found in no folder, the drive being at rest: gone, or where the
    /// server has them under their ids.
    async fn tell_missing(&self, reading: &Reading) -> Result<Vec<CloudChange>, CloudError> {
        let mut missing = Vec::new();
        for (folder, items) in &reading.missing {
            if items.is_empty() {
                continue;
            }
            // A step may have written since where one is.
            let still: HashSet<CloudItemId> = self.known.list_children(folder).await?.into_iter().map(|child| child.item_id).collect();
            missing.extend(items.iter().filter(|id| still.contains(id)).map(|id| (folder, id)));
        }
        let mut changes = Vec::new();
        let mut unread = BTreeSet::new();
        let mut gone = Vec::new();
        for missing in missing.chunks(IDS_PER_SEARCH) {
            let ids: Vec<&str> = missing.iter().map(|(_, id)| id.as_str()).collect();
            let found = self.client.find_paths(&ids).await?;
            for (folder, id) in missing {
                let id = id.as_str();
                match found.get(id) {
                    None => gone.push(CloudItemId::new(id)),
                    Some(path) => {
                        tracing::info!("the item {id} is in no folder that was listed, and Nextcloud has it: it is not gone");
                        match self.read_at(path, id).await? {
                            Some(state) => {
                                // A depth-zero lookup found the directory, but left_out
                                // excluded its whole subtree from this pass.
                                if reading.is_full && state.kind == CloudItemKind::Directory {
                                    unread.insert(state.item.item_id.clone());
                                }
                                changes.push(CloudChange::Present(state));
                            }
                            // It stays where it was known to be, for the next read to say.
                            None if reading.is_full => {
                                unread.insert((*folder).clone());
                            }
                            None => {}
                        }
                    }
                }
            }
        }
        if !reading.unlisted.is_empty() {
            // What was below a folder that is gone may have moved into one this pass did not
            // read: told where it is before the folder goes, it does not go with it.
            changes.extend(self.found_below(&gone).await?);
        }
        changes.extend(gone.into_iter().map(CloudChange::Removed));
        if !missing.is_empty() {
            let root = read_root(self.client, &*self.known, false).await?;
            if reading.root_tag.as_deref() != Some(root.etag.as_str()) {
                return Err(CloudError::Transient("the drive changed while missing items were being checked".into()));
            }
        }
        // The end of a full listing takes what it did not see for gone.
        changes.extend(unread.into_iter().map(CloudChange::Unread));
        Ok(changes)
    }

    /// What the rows know below the folders `gone` that the server has elsewhere, where it is.
    async fn found_below(&self, gone: &[CloudItemId]) -> Result<Vec<CloudChange>, CloudError> {
        let mut below = Vec::new();
        let mut folders: Vec<CloudItemId> = gone.to_vec();
        while let Some(folder) = folders.pop() {
            for child in self.known.list_children(&folder).await? {
                folders.push(child.item_id.clone());
                below.push(child.item_id);
            }
        }
        let mut changes = Vec::new();
        for ids in below.chunks(IDS_PER_SEARCH) {
            let ids: Vec<&str> = ids.iter().map(CloudItemId::as_str).collect();
            for (id, path) in self.client.find_paths(&ids).await? {
                if let Some(state) = self.read_at(&path, &id).await? {
                    tracing::info!("the item {id} was in a folder that is gone, and Nextcloud has it elsewhere: it is not gone");
                    changes.push(CloudChange::Present(state));
                }
            }
        }
        Ok(changes)
    }

    /// The item `id` at `path`; `None` where it is not there any more, for the next read to say.
    async fn read_at(&self, path: &str, id: &str) -> Result<Option<CloudItemState>, CloudError> {
        let Some((folder, name)) = path.rsplit_once('/').or((!path.is_empty()).then_some(("", path))) else { return Ok(None) };
        let read = async { Ok((self.client.read_entry(path).await?, self.client.read_entry(folder).await?)) };
        match read.await {
            Ok((entry, folder)) if entry.id == id => {
                check_state_of(self.client, &*self.known, &entry).await?;
                check_state_of(self.client, &*self.known, &folder).await?;
                Ok(Some(to_item_state(&entry, self.drive, Some(&folder.id), name)))
            }
            Ok(_) | Err(CloudError::NotFound) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

impl ChangeFeed {
    /// What the drive is compared with from now on.
    pub(crate) fn compare_with(&self, known: Weak<dyn KnownFolders>) {
        *crate::lock(&self.known) = Some(known);
    }

    fn known(&self) -> Option<Arc<dyn KnownFolders>> {
        crate::lock(&self.known).as_ref()?.upgrade()
    }

    /// The page of `drive`'s changes from `from`.
    pub(crate) async fn read(&self, client: &WebDavClient, drive: &DriveId, from: &ChangeFeedFrom) -> Result<ChangePage, CloudError> {
        let mut kept = self.reading.lock().await;
        // Taken: a request that fails, or is given up, leaves none.
        let reading = kept.take();
        let (mut reading, found) = match from {
            ChangeFeedFrom::Beginning => {
                let known = self.known().ok_or_else(no_folder)?;
                let root = to_item_state(&read_root(client, &*known, true).await?, drive, None, "");
                (Reading::begin(true), Found { changes: vec![CloudChange::Root(root)], is_end: false })
            }
            ChangeFeedFrom::Cursor(cursor) => {
                let is_full = cursor.as_str().starts_with(FULL);
                if !is_full && !cursor.as_str().starts_with(CHANGES) {
                    return Err(CloudError::ChangeFeedExpired);
                }
                let known = self.known().ok_or_else(no_folder)?;
                let mut reading = reading.filter(|reading| reading.awaited == *cursor).unwrap_or_else(|| Reading::begin(is_full));
                let mut found = Reader { client, known, drive }.read_page(&mut reading).await?;
                found.changes.extend(std::mem::take(&mut *crate::lock(&self.doubted)).into_iter().map(|folder| CloudChange::Listed { folder, tag: None }));
                (reading, found)
            }
        };
        let is_full = reading.is_full && !found.is_end;
        reading.awaited = ChangeCursor::new(format!("{}{}", if is_full { FULL } else { CHANGES }, super::random_name()?));
        let next = reading.awaited.clone();
        if found.is_end {
            return Ok(ChangePage { changes: found.changes, end: ChangePageEnd::UpToDate(next) });
        }
        *kept = Some(reading);
        Ok(ChangePage { changes: found.changes, end: ChangePageEnd::NextPage(next) })
    }

    /// Refuses `entry`, or the root where there is none, of a server that is not in the state the
    /// rows are of. With no rows, nothing is checked: a read only.
    pub(crate) async fn check_server_state(&self, client: &WebDavClient, entry: Option<&DavEntry>) -> Result<(), CloudError> {
        self.hold_to_state(client, entry, false).await
    }

    /// [`check_server_state`](Self::check_server_state) before a write: with no rows to hold the
    /// server to, as when the folder stops, nothing is written.
    pub(crate) async fn check_server_state_to_write(&self, client: &WebDavClient, entry: Option<&DavEntry>) -> Result<(), CloudError> {
        self.hold_to_state(client, entry, true).await
    }

    async fn hold_to_state(&self, client: &WebDavClient, entry: Option<&DavEntry>, is_write: bool) -> Result<(), CloudError> {
        // Serialize comparisons with the fresh root request that can lift a restore hold.
        let _reading = self.reading.lock().await;
        match (self.known(), entry) {
            (Some(known), Some(entry)) => check_state_of(client, &*known, entry).await,
            (Some(known), None) => read_root(client, &*known, false).await.map(drop),
            (None, _) if is_write => Err(CloudError::Failed("there are no rows to hold the Nextcloud server's state to: nothing is written".into())),
            (None, _) => Ok(()),
        }
    }

    /// The tag the folder `id` had when it was listed with everything below it; `None` while a
    /// reading is under way, or where the folder or one below it was not listed.
    pub(crate) async fn listed_tag_of(&self, id: &CloudItemId) -> Result<Option<ItemTag>, CloudError> {
        match self.known() {
            Some(known) => known.find_tag_known_whole(id).await,
            None => Ok(None),
        }
    }

    /// Refuses the folder `id`, at `path` with the tag `etag`, where the server has something in it
    /// that the rows do not know as it is: each folder in it is listed, and its tag read once more at
    /// the end. One that is refused so is to be listed again. Each answer is asked whether the
    /// server was put back from a backup since the rows were listed.
    pub(crate) async fn check_known_whole(&self, client: &WebDavClient, drive: &DriveId, id: &CloudItemId, path: &str, etag: &str) -> Result<(), CloudError> {
        let known = self.known().ok_or_else(no_folder)?;
        let mut level = vec![(id.clone(), path.to_owned())];
        while !level.is_empty() {
            let known = &known;
            let looked_through: Vec<Vec<(CloudItemId, String)>> = futures_util::stream::iter(level)
                .map(|(folder, path)| async move { self.look_through(client, drive, &**known, folder, path).await })
                .buffered(FOLDERS_AT_ONCE)
                .try_collect()
                .await?;
            level = looked_through.into_iter().flatten().collect();
        }
        let now = client.read_entry(path).await?;
        self.check_server_state_to_write(client, Some(&now)).await?;
        match now.id == id.as_str() && now.etag == etag {
            true => Ok(()),
            false => Err(CloudError::ItemChanged),
        }
    }

    /// The folder `folder` is listed again by the next listing, whatever tag it was listed at.
    pub(crate) fn doubt(&self, folder: CloudItemId) {
        crate::lock(&self.doubted).insert(folder);
    }

    /// The folders in `folder`, at `path`, where the rows know all that is in it.
    async fn look_through(&self, client: &WebDavClient, drive: &DriveId, known: &dyn KnownFolders, folder: CloudItemId, path: String) -> Result<Vec<(CloudItemId, String)>, CloudError> {
        let listing = client.list_folder(&path).await.map_err(|error| if matches!(error, CloudError::NotFound) { CloudError::ItemChanged } else { error })?;
        // A server put back since says nothing of what was listed.
        self.check_server_state_to_write(client, Some(&listing.folder)).await?;
        let children: HashMap<CloudItemId, KnownChild> = known.list_children(&folder).await?.into_iter().map(|child| (child.item_id.clone(), child)).collect();
        let mut folders = Vec::new();
        for (name, entry) in &listing.children {
            let state = to_item_state(entry, drive, Some(folder.as_str()), name);
            let is_known = children.get(&state.item.item_id).is_some_and(|child| child.item_tag == state.item_tag && child.placement == state.placement);
            if !is_known {
                tracing::warn!("the folder {} has an item that no listing told of: it is not removed, and is listed again", folder.as_str());
                self.doubt(folder);
                return Err(CloudError::ItemChanged);
            }
            // What is in one that is not shown was never known.
            if state.kind == CloudItemKind::Directory && state.placement == Placement::Placed {
                folders.push((state.item.item_id, format!("{path}/{name}")));
            }
        }
        match listing.folder.id == folder.as_str() {
            true => Ok(folders),
            false => Err(CloudError::ItemChanged),
        }
    }

    /// The path of the item `id` where it was last known.
    pub(crate) async fn last_path_of(&self, id: &CloudItemId) -> Result<Option<String>, CloudError> {
        match self.known() {
            Some(known) => Ok(known.find_path(id).await?.map(|names| names.join("/"))),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests;
