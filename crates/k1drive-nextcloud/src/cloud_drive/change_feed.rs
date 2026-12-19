//! What changed on the drive, found by comparing: Nextcloud has no feed of changes
//! ([`ChangeFeed`]).
//!
//! A folder's tag moves with everything below it. So a pass begins at the root and lists only
//! the folders whose tag is not the one they were last listed at; a drive where nothing changed
//! costs one request. A full listing is the same pass with nothing known before it.
//!
//! The drive changes while it is read. After a pass the root's tag is read again: one that moved
//! begins another pass, and only a pass after which it did not ends the reading. Until then
//! nothing is said to be gone: an item that is missing from its folder may have moved to one that
//! was read before (`folder_tree`). A drive that does not come to rest ends a read of changes all
//! the same, with what is there and nothing gone; a full listing it fails.
//!
//! A folder the server refuses to list (403) is left as it was last known and asked for again at
//! every read; the rest goes on. After a restart what was in it is not known here: the full
//! listing says it is unread, and once the folder can be listed the feed expires, so that a new
//! full listing finds what is gone from it.
//!
//! **State owned:** the tree last read, the folders the pass has still to list, and what was read
//! since the place the store last asked from. All in memory: after a restart the cursor is
//! unknown and the drive is listed whole.
//!
//! **Answers for:** a page the store may not have written is never lost. A read of changes that
//! was cut short is asked again from where it began, and the folders it read are read again and
//! told whole: never an old answer, which the store would take for a new one. Any other
//! cursor but the awaited one is expired.
//!
//! **Tested without the rest**, against the fake server:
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
// test: a_cursor_of_another_listing_is_expired

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::sync::Mutex;

use futures_util::{StreamExt, TryStreamExt};
use k1drive_cloud::{ChangeCursor, ChangeFeedFrom, ChangePage, ChangePageEnd, CloudChange, CloudError, CloudItemId, CloudItemState, DriveId};

use super::folder_tree::{FolderTree, ListedItem};
use super::item_state::to_item_state;
use crate::webdav::multistatus::DavEntry;
use crate::webdav::{FolderListing, WebDavClient};

/// How many folders a page lists, and how many of them at once.
const FOLDERS_PER_PAGE: usize = 32;
const FOLDERS_AT_ONCE: usize = 4;

/// How many passes a full listing makes over a drive that keeps changing, before it is left for
/// the next cycle; and how many a read of changes makes, before it ends with what it found.
const MAX_PASSES: u32 = 20;
const MAX_PASSES_OF_CHANGES: u32 = 3;

/// What became of the listing of one folder.
enum FolderAnswer {
    Listed(FolderListing),
    /// It was not at its path.
    NotThere,
    Refused,
}

/// The reading of one drive's changes.
#[derive(Default)]
pub(crate) struct ChangeFeed {
    reading: Mutex<Option<Reading>>,
}

struct Reading {
    /// Names this listing: a cursor of another one, or of an earlier start, is not its.
    listing: String,
    /// The number of the awaited cursor.
    at: u64,
    /// The cursor the store reads changes from; `None` until the full listing ended.
    changes_from: Option<u64>,
    /// Whether the last page said to be up to date, so that the awaited cursor begins a read.
    is_up_to_date: bool,
    tree: FolderTree,
    to_list: VecDeque<String>,
    /// The ids in `to_list`.
    waiting: HashSet<String>,
    passes: u32,
    /// What was told since `changes_from`: the folders listed and the items gone.
    told_folders: BTreeSet<String>,
    told_gone: Vec<String>,
    /// The folders whose every item is told, changed or not: a read cut short had told them.
    tell_whole: HashSet<String>,
    /// The folders the server refuses to list.
    refused: BTreeSet<String>,
    /// Those of them the full listing said to be unread.
    told_unread: HashSet<String>,
}

impl Reading {
    /// Whether the tree is `drive`'s.
    fn is_of(&self, drive: &DriveId) -> bool {
        self.tree.state(self.tree.root()).is_some_and(|root| root.item.drive_id == *drive)
    }

    fn cursor(&self) -> ChangeCursor {
        ChangeCursor::new(format!("{}:{}", self.listing, self.at))
    }

    /// Takes the store's place in the feed; whether it is one this reading can go on from.
    fn go_on_from(&mut self, cursor: &str) -> bool {
        let Some(asked) = cursor.strip_prefix(&self.listing).and_then(|rest| rest.strip_prefix(':')).and_then(|at| at.parse::<u64>().ok()) else { return false };
        if asked == self.at {
            if self.is_up_to_date {
                // The store has all that was told.
                self.is_up_to_date = false;
                self.changes_from = Some(asked);
                self.told_folders.clear();
                self.told_gone.clear();
                self.tell_whole.clear();
                self.ask_refused_again();
            }
            return true;
        }
        if self.changes_from != Some(asked) {
            return false;
        }
        for folder in &self.told_folders {
            self.tree.list_again(folder);
        }
        self.tell_whole.extend(self.told_folders.iter().cloned());
        self.is_up_to_date = false;
        self.begin_pass();
        self.ask_refused_again();
        self.passes = 0;
        true
    }

    /// The folders the server refused are listed by this read: a folder's tag does not say that
    /// it can be listed now.
    fn ask_refused_again(&mut self) {
        for folder in &self.refused {
            if self.waiting.insert(folder.clone()) {
                self.to_list.push_back(folder.clone());
            }
        }
    }

    fn begin_pass(&mut self) {
        let root = self.tree.root().to_owned();
        self.waiting = HashSet::from([root.clone()]);
        self.to_list = VecDeque::from([root]);
        self.passes += 1;
    }

    /// The page that ends here, its end made from the next cursor.
    fn page(&mut self, changes: Vec<CloudChange>, end: fn(ChangeCursor) -> ChangePageEnd) -> ChangePage {
        self.at += 1;
        ChangePage { changes, end: end(self.cursor()) }
    }

    /// The next folders to list, with their paths.
    fn next_folders(&self) -> Vec<(String, Option<String>)> {
        self.to_list.iter().take(FOLDERS_PER_PAGE).map(|id| (id.clone(), self.tree.path_of(id))).collect()
    }

    /// Takes the listings of the next folders, in their order. What there is to tell
    /// of them.
    fn take_listings(&mut self, listings: Vec<(String, FolderAnswer)>, drive: &DriveId) -> Vec<CloudChange> {
        let mut changes = Vec::new();
        for (folder, listing) in listings {
            // The folders asked for are the first that wait.
            self.to_list.pop_front();
            self.waiting.remove(&folder);
            let listing = match listing {
                FolderAnswer::Listed(listing) => listing,
                FolderAnswer::NotThere => {
                    // With the folders above it, the root too: the pass will not be the last. One
                    // set aside has none above it, and is listed where it is found.
                    self.tree.list_again(&folder);
                    continue;
                }
                FolderAnswer::Refused => {
                    if self.refused.insert(folder.clone()) {
                        tracing::warn!("Nextcloud refuses to list the folder {folder}: what is in it is left as it was");
                    }
                    if self.changes_from.is_none() && self.told_unread.insert(folder.clone()) {
                        changes.push(CloudChange::Unread(CloudItemId::new(folder)));
                    }
                    continue;
                }
            };
            self.refused.remove(&folder);
            let items: Vec<ListedItem> =
                listing.children.iter().map(|(name, entry)| ListedItem { state: to_item_state(entry, drive, Some(&folder), name), etag: entry.etag.clone() }).collect();
            let changed: HashSet<String> = self.tree.take_listing(&folder, &listing.folder.etag, &items).into_iter().collect();
            let tells_whole = self.tell_whole.remove(&folder);
            for item in &items {
                if tells_whole || changed.contains(item.id()) {
                    changes.push(CloudChange::Present(item.state.clone()));
                }
                let id = item.id();
                if item.is_open_folder() && self.tree.listed_at(id) != Some(item.etag.as_str()) && !self.told_unread.contains(id) && self.waiting.insert(id.to_owned()) {
                    self.to_list.push_back(id.to_owned());
                }
            }
            self.told_folders.insert(folder);
        }
        changes
    }

    /// After a pass, `root` read again: the reading's end, or another pass.
    fn end_pass(&mut self, root: &DavEntry) -> Result<ChangePage, CloudError> {
        if self.tree.listed_at(self.tree.root()) != Some(root.etag.as_str()) {
            // What is set aside stays so, and is told to be gone by a read after which the root's tag
            // did not move. An upload of many files moves it for as long as it goes on. The end of a
            // full listing would take what it missed for gone: it has no such end.
            if self.changes_from.is_some() && self.passes >= MAX_PASSES_OF_CHANGES {
                self.passes = 0;
                self.is_up_to_date = true;
                return Ok(self.page(Vec::new(), ChangePageEnd::UpToDate));
            }
            if self.passes >= MAX_PASSES {
                self.passes = 0;
                return Err(CloudError::Transient("the drive changes faster than it can be listed".into()));
            }
            self.begin_pass();
            return Ok(self.page(Vec::new(), ChangePageEnd::NextPage));
        }
        self.told_gone.extend(self.tree.drop_detached());
        self.refused.retain(|id| self.tree.state(id).is_some());
        self.told_unread.retain(|id| self.tree.state(id).is_some());
        // One restored from the trash since has its id again.
        self.told_gone.retain(|id| self.tree.state(id).is_none());
        let gone = self.told_gone.iter().map(|id| CloudChange::Removed(CloudItemId::new(id.as_str()))).collect();
        self.passes = 0;
        self.is_up_to_date = true;
        Ok(self.page(gone, ChangePageEnd::UpToDate))
    }
}

impl ChangeFeed {
    /// The page of `drive`'s changes from `from`. A request that fails leaves the reading where
    /// it was.
    pub(crate) async fn read(&self, client: &WebDavClient, drive: &DriveId, from: &ChangeFeedFrom) -> Result<ChangePage, CloudError> {
        let cursor = match from {
            ChangeFeedFrom::Beginning => return self.begin(client, drive).await,
            ChangeFeedFrom::Cursor(cursor) => cursor,
        };
        let folders = {
            let mut reading = crate::lock(&self.reading);
            let reading = reading.as_mut().filter(|reading| reading.is_of(drive)).ok_or(CloudError::ChangeFeedExpired)?;
            if !reading.go_on_from(cursor.as_str()) {
                return Err(CloudError::ChangeFeedExpired);
            }
            reading.next_folders()
        };
        // What the requests below are asked for is still awaited when they are answered: else
        // another call went on meanwhile.
        let awaited = |reading: &mut Option<Reading>| -> Result<(), CloudError> {
            match reading {
                Some(reading) if folders == reading.next_folders() => Ok(()),
                _ => Err(CloudError::ChangeFeedExpired),
            }
        };
        if folders.is_empty() {
            let root = client.read_entry("").await?;
            let mut reading = crate::lock(&self.reading);
            awaited(&mut reading)?;
            return reading.as_mut().ok_or(CloudError::ChangeFeedExpired)?.end_pass(&root);
        }
        let listings: Vec<_> = futures_util::stream::iter(folders.iter().cloned())
            .map(|(id, path)| async move {
                let listing = match &path {
                    Some(path) => client.list_folder(path).await,
                    None => Err(CloudError::NotFound),
                };
                match listing {
                    // Another folder may have come to that path.
                    Ok(listing) if listing.folder.id == id => Ok(FolderAnswer::Listed(listing)),
                    Ok(_) | Err(CloudError::NotFound) => Ok(FolderAnswer::NotThere),
                    // The root is the whole drive: it is no folder to go on without.
                    Err(CloudError::Forbidden) if path.as_deref() != Some("") => Ok(FolderAnswer::Refused),
                    Err(error) => Err(error),
                }
                .map(|listing| (id, listing))
            })
            .buffered(FOLDERS_AT_ONCE)
            .try_collect()
            .await?;
        let mut reading = crate::lock(&self.reading);
        awaited(&mut reading)?;
        let reading = reading.as_mut().ok_or(CloudError::ChangeFeedExpired)?;
        // The store may hold items of such a folder that are not known here.
        if listings.iter().any(|(id, answer)| matches!(answer, FolderAnswer::Listed(_)) && reading.told_unread.contains(id)) {
            return Err(CloudError::ChangeFeedExpired);
        }
        let changes = reading.take_listings(listings, drive);
        Ok(reading.page(changes, ChangePageEnd::NextPage))
    }

    /// The first page of a full listing: the root.
    async fn begin(&self, client: &WebDavClient, drive: &DriveId) -> Result<ChangePage, CloudError> {
        let root = to_item_state(&client.read_entry("").await?, drive, None, "");
        let mut reading = Reading {
            listing: super::random_name()?,
            at: 0,
            changes_from: None,
            is_up_to_date: false,
            tree: FolderTree::new(root.clone()),
            to_list: VecDeque::new(),
            waiting: HashSet::new(),
            passes: 0,
            told_folders: BTreeSet::new(),
            told_gone: Vec::new(),
            tell_whole: HashSet::new(),
            refused: BTreeSet::new(),
            told_unread: HashSet::new(),
        };
        reading.begin_pass();
        let page = reading.page(vec![CloudChange::Root(root)], ChangePageEnd::NextPage);
        *crate::lock(&self.reading) = Some(reading);
        Ok(page)
    }

    /// The tag the folder `id` had when it was listed with everything below it; `None` while a
    /// reading is under way, or where the folder or one below it was not listed.
    pub(crate) fn listed_tag_of(&self, id: &str) -> Option<String> {
        let reading = crate::lock(&self.reading);
        let reading = reading.as_ref().filter(|reading| reading.is_up_to_date)?;
        if reading.refused.iter().any(|refused| reading.tree.is_at_or_below(refused, id)) {
            return None;
        }
        reading.tree.listed_at(id).map(str::to_owned)
    }

    /// Takes an item of `state`'s drive that the folder is told of by a write or a read of it
    /// alone, so that it is missed if it goes before its folder is listed.
    pub(crate) fn note(&self, state: &CloudItemState) {
        let mut reading = crate::lock(&self.reading);
        if let Some(reading) = reading.as_mut().filter(|reading| reading.is_of(&state.item.drive_id)) {
            reading.tree.note(state);
        }
    }

    /// The path of the item `id` where it was last read.
    pub(crate) fn last_path_of(&self, id: &str) -> Option<String> {
        crate::lock(&self.reading).as_ref()?.tree.path_of(id)
    }
}

#[cfg(test)]
mod tests;
