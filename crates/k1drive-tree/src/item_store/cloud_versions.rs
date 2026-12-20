//! What a listing of the cloud says of an item, written into its row: its cloud version
//! (place, and for a file content), the item tag and the placement. Nothing else of a row is
//! written here: not the local version, not what the two sides agreed on, not whether the
//! content is on disk. What then differs between the sides is the plan's to act on.
//!
//! This module answers for the writing of one page. Beside it, each with its own state:
//! what a listing says of one item and what becomes of it (`listed_change`); the listing
//! under way, from its beginning to its end (`listing_under_way`); and what the cloud
//! confirmed to a step, with the count of confirmations (`confirmed_cloud_version`).
//!
//! **One entry**, [`ItemStore::write_listed_changes`]: the changes of one page of a
//! listing, with the link that follows the page, in one transaction. The changes come in
//! any order, and are written in an order of the entry's own, in which no statement is
//! refused by the schema whatever the page holds:
//!
//! 1. Of several changes of one item, the last counts.
//! 2. The root. Row 1 is bound to it; a row that had its reference first, as a parent named
//!    before the root came, goes, and what is in it is in row 1. A root no row can be is
//!    refused like any other item: one with no id, or with the id of a file or of an item
//!    the folder shows.
//! 3. Every item the page says the cloud has, each by itself: the row that has its item id
//!    and the row that has its parent's are found; what becomes of the change is decided
//!    from them (`listed_change`); and only for a change that is written a row is made
//!    for the parent when it has none (its first mention, with the binding alone) and for
//!    the item when it has none, and one statement writes the cloud columns of the
//!    item's row. The parent has a row when that statement runs, which is all the schema
//!    asks of it; a file's is the parent of the file's inside, and a row nothing here knows
//!    of takes the kind the page says (`listed_change`). No index asks for one item per
//!    name in the cloud, so two rows may say one place between two statements and between
//!    two pages, and a directory may be below what is below it. The statement writes too which
//!    cloud file system the item is of, that inside its parent (`listed_change`), and one that
//!    comes into another takes what is below it along. With a shortcut's row, the folder it
//!    points to is shown there (`cloud_file_systems::show_shortcut`).
//! 4. Every item the page says is gone, after all of the above, where its row is of the listed
//!    file system: an item that left a shared folder for another is the other's by then. Its
//!    row has no cloud version from then on, and neither has what the rows say the cloud has
//!    below it in that file system, which a listing does not always name. What the same page moved out of a directory is not
//!    below it any more when this runs, and what it moved into it is; a change that was
//!    left ([`ListedChangeOutcome::Outdated`]) moved nothing, so its item is below still,
//!    and the removal is then not written (below).
//! 5. A row left with its binding and nothing else, that no row names as its parent, goes.
//!    Such a row names no parent itself, so no row that goes holds another.
//!
//! **What this relies on.** A page that names an item as there, in a directory the same
//! listing says is gone, and never names that item gone, is not written rightly when it
//! is given a second time: the removed directory's row went at the first writing, so the
//! second finds the item a new parent and keeps its version. A delta of a personal
//! account was seen to name every item below a removed directory as gone, one moved into
//! it within the same delta too, so no such page was seen; a large directory and
//! OneDrive for Business were not measured. Should one come, nothing of the user's is
//! lost: the rows say the cloud has an item below a directory that has no version, while
//! no listing is under way, which the sync plan answers with a full listing.
//!
//! **What becomes of each change is answered** ([`ListedChangeOutcome`]): written; left,
//! because it may be older than what the cloud confirmed; left to the listing of a shared folder
//! inside the listed one; or refused, for the one item and with its reason
//! ([`ListedChangeRefusal`]), the rest of the page being written.
//!
//! **The guard against an outdated listing.** The store counts confirmations
//! ([`ItemStore::confirmation_count`]); a step that the cloud confirmed something to writes
//! what was confirmed, with its item tag, and the row is stamped with the next count, in one
//! statement (`confirmed_cloud_version`). A cycle reads the count when a fetch begins
//! and gives it with every page of that fetch. What a page says of a row stamped later may
//! be older than what was confirmed: it is taken only when it is what was confirmed, and
//! otherwise the row is left and the item is answered, to be read again from the cloud. A
//! row whose removal was confirmed has no version on either side; it stays until a listing
//! ends that began at its stamp or after, so that no page fetched before the removal finds
//! the binding free and makes the item again. Nor does such a page put an item into a
//! directory whose removal was confirmed since its fetch began: what it says of an item in
//! that directory is left too, no row is made for it, and the item and the directory are
//! both answered.
//!
//! **A call takes nothing through a row it leaves to be read again.** What a page says of
//! the items below a directory stops at a row stamped later, at any depth.
//!
//! - *A removal is written whole or not at all.* When the walk down from an item listed
//!   gone meets such a row, nothing of the removal is written — not the item's own
//!   version, nothing below it — the change is [`ListedChangeOutcome::Outdated`], and the
//!   item and the rows that were met are answered. So every row is as it was, and the
//!   listing asked again after a stop names the removal again and writes it. Read again,
//!   the removed item is given back as gone, with what was read of the rows met.
//! - *A full listing's end* leaves an unseen row stamped after the listing began, answers
//!   it, and leaves what the rows say is below it with its cloud version until that row
//!   was read: gone, and its removal takes what is below; or somewhere, and the listing's
//!   end then takes what it did not see below it.
//!
//! **The end of the account's listing** takes the shared folders whose shortcut it left without a
//! cloud version (`cloud_file_systems::remove_without_shortcut`).
//!
//! **A listing, from its beginning to its end** is the store's to keep
//! (`listing_under_way`): a full listing (the first one, and after the cloud asks to start
//! over) and a listing of changes are each begun by a call, which gives the listing's id;
//! every page is given with that id, and a page of another listing than the one under way
//! is refused whole. The store keeps, of the listing under way: its id; the count it began
//! at; the cursor of its next page, from which a stopped listing goes on; and that it is a
//! full one, each row whose version a page writes being marked as seen by it.
//!
//! **The cursor is written last.** A call that leaves something to read again writes no cursor and
//! ends no listing: the caller reads those items again and gives what it read with the same cursor,
//! and only a call that leaves nothing writes the cursor. A stop in between loses nothing: the
//! store has the cursor it had, and what is asked from it again names the items again. With an
//! [`UpToDate`](crate::model::ChangePageEnd::UpToDate) the listing then ends: a full listing takes
//! what it did not see, as if listed gone, and the rows of removals confirmed before the listing
//! began go. Both are bounded by the count the listing began at, not by the count of the call that
//! ends it: a listing that was resumed, or whose last call brings what was read again, has pages
//! older than that call.

use crate::step_memory::{
    forget_mismatched_item, forget_mismatched_item_listed_changed, forget_taken_names_cloud_lacks, forget_temporary_name_unless_at, forget_temporary_names_of_items_cloud_lacks,
};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;

use rusqlite::Transaction;

use super::bindings::{bind_root, make_cloud_item};
use super::cloud_file_systems::{find_own_drive, read_cloud_file_systems, remove_without_shortcut, show_shortcut, take_below, Seen};
use super::full_listing_request::{ask_full_listing, FullListingCause};
use super::item_row::{
    clear_cloud_version, clear_cloud_versions_below, clear_cloud_versions_unseen, delete_rows_of_binding_alone, find_bound_item, find_item, is_parent_here_or_agreed, list_left_below_in_cloud, mark_seen_below, set_cloud_item_tag, set_cloud_version,
    shown_cloud_version, CloudVersionFacts,
};
use super::listed_folders::set_listed_tag;
use super::{refuse, ItemStore};
use crate::cloud_file_system::CloudFileSystemId;
use crate::model::{ChangePageEnd, CloudChange, CloudItemId, CloudItemKind, CloudItemReference, CloudItemState, ContentVersion, Item, ItemKind, ItemPlace, ItemVersion, LocalItemId, Placement, SkipReason};
use crate::TreeError;

/// What the cloud confirmed of an item to a step, written into its row; the count of
/// confirmations.
mod confirmed_cloud_version;
/// The duplicate numbers a listing that ends gives.
mod duplicate_numbers;
/// What a listing says of one item, and what becomes of it.
mod listed_change;
/// The listing under way, from its beginning to its end; what ends a page.
mod listing_under_way;

pub use confirmed_cloud_version::ConfirmedCloudVersion;
use duplicate_numbers::give_duplicate_numbers;
pub(crate) use confirmed_cloud_version::confirm_cloud_version as confirm_cloud_version_of_item;
pub(super) use confirmed_cloud_version::{confirm_cloud_version, read_confirmation_count};
pub use listed_change::{ListedChangeOutcome, ListedChangeRefusal};
use listed_change::{decide_file_system, decide_listed_item, decide_listed_removal, decide_listed_root, fit_to_kind_of_row, is_listed_parent_outdated, keep_known_size, ListedItem};
pub use listing_under_way::{ListingId, ListingKind, ListingUnderWay};
pub(crate) use listing_under_way::find_change_cursor;
use listing_under_way::{decide_page_end, LeftToReadAgain, PageEnd, PageProgress};

impl ItemStore<'_> {
    /// Writes what one page of the listing `listing` says into the rows, in one
    /// transaction: all of it or nothing. See the module for the order it writes in.
    ///
    /// `listing` is the id the store gave when the listing began
    /// ([`begin_full_listing`](Self::begin_full_listing),
    /// [`begin_delta_listing`](Self::begin_delta_listing)), or that of the listing found
    /// under way after a stop ([`find_listing_under_way`](Self::find_listing_under_way))
    /// when the page was asked by the next page's cursor kept of it.
    /// `fetch_began_at_count` is the count of confirmations
    /// ([`confirmation_count`](Self::confirmation_count)) the caller read when the fetch
    /// that brought the page began. `page_end` is what followed the page.
    ///
    /// The answer says what became of each change, and which items are to be read again
    /// from the cloud because something was confirmed of them since the fetch began
    /// ([`ListedPageOutcome`]).
    ///
    /// **The order the caller keeps.** When the answer names no item to read again, the
    /// cursor is written with the page: a [`NextPage`](ChangePageEnd::NextPage) as where the
    /// listing goes on, an [`UpToDate`](ChangePageEnd::UpToDate) as the change cursor, and
    /// with it the listing ends. When it names some, **the cursor is not written and the
    /// listing has not ended**: the caller reads each of those items again from the cloud
    /// and calls again, with what it read as the changes (an item the cloud has, or one
    /// that is gone), the count that reading began at, and the same link. An item answered
    /// may be a directory the page said is gone, whose removal was not written because a
    /// row below it is among those answered: it is read like any other, and given back as
    /// gone. Every item
    /// answered is given back so, as there or as gone: one that is not is answered again
    /// by the next call that reaches it, and a full listing does not end while it did not
    /// see such an item. The caller asks nothing from the link before a call has written
    /// it. If the reading fails or the daemon stops in between, nothing is lost: the store
    /// has the link it had before, the listing is asked from it again, and it names those
    /// items again.
    ///
    /// Refused, with nothing written: in a store that does not know its drive; when
    /// `listing` is not the listing under way — none is, or the store gave that one up for
    /// a later one; when `fetch_began_at_count` is a count the store has not reached; and
    /// when it is before the count the listing began at.
    pub fn write_listed_changes(&mut self, listing: ListingId, changes: &[CloudChange], fetch_began_at_count: u64, page_end: &ChangePageEnd) -> Result<ListedPageOutcome, TreeError> {
        self.write(|tx| write_listed_changes(tx, listing, changes, fetch_began_at_count, page_end))
    }
}

/// What became of one page of a listing given to the store
/// ([`ItemStore::write_listed_changes`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedPageOutcome {
    /// What became of each change, in the order they were given. Of several changes of one
    /// item the last counts, and each of them has its outcome.
    pub changes: Vec<ListedChangeOutcome>,
    /// The items to read again from the cloud: those of the changes that are
    /// [`Outdated`](ListedChangeOutcome::Outdated) — among them a removal that was not
    /// written because its walk met a row stamped later — and the items no change names:
    /// the rows such a walk met, the directory a change names its item into when that
    /// directory's removal was confirmed after the fetch began, and those a full listing
    /// that ends did not see though something was confirmed of them since it began.
    pub outdated_items: Vec<CloudItemId>,
}

impl ListedPageOutcome {
    /// Whether the page's cursor was written, and with an
    /// [`UpToDate`](ChangePageEnd::UpToDate) the listing ended: only when nothing is left to
    /// read again.
    pub fn is_cursor_written(&self) -> bool {
        self.outdated_items.is_empty()
    }
}

/// A file of the cloud is a file here, and its directory a directory.
fn item_kind_of(kind: CloudItemKind) -> ItemKind {
    match kind {
        CloudItemKind::File => ItemKind::File,
        CloudItemKind::Directory => ItemKind::Directory,
    }
}

/// The name the store keeps of an item the cloud has, before a duplicate number: the
/// cloud's name, and the web link extension the folder shows a web link with
/// (`docs/design/google-drive.md` §5.2). What a listing and a step's confirmation write.
pub fn name_in_store_of(state: &CloudItemState) -> OsString {
    let mut name = OsString::from(&state.name);
    name.push(state.web_link_extension.as_deref().unwrap_or_default());
    name
}

/// What a listing says the cloud has of an item, in the store's own types. A time the cloud
/// gave is whole seconds; a file it gives no hash for is told by its content tag alone.
///
/// A file it gives no valid size of is not shown ([`SkipReason::NoValidSize`]), whoever gave the
/// page: its row, which has a size as every file's, says 0, and shown it would be an empty file. The
/// one whose size the row knows is shown ([`keep_known_size`]).
///
/// A shortcut in a shared folder is its owner's and not the account's
/// (`docs/design/shared-folders.md` §3.3): the folder does not show it, wherever it points to, and
/// what it points to is not listed. `listed_file_system` is the one whose listing says it.
fn listed_item_of(state: &CloudItemState, listed_file_system: CloudFileSystemId) -> ListedItem {
    let kind = item_kind_of(state.kind);
    let file_content = state.content.as_ref().filter(|_| kind == ItemKind::File);
    let content = file_content.map(|content| ContentVersion::Hashed { size: content.size.unwrap_or(0), mtime: content.mtime, mtime_nsec: 0, hash: content.hash.clone(), content_tag: content.content_tag.clone() });
    let has_no_valid_size = file_content.is_some_and(|content| content.size.is_none());
    let mime = file_content.and_then(|content| content.mime.clone());
    let parent_id = state.parent.as_ref().map(|parent| parent.item_id.as_str().to_owned()).unwrap_or_default();
    let web_link_extension = state.web_link_extension.clone().filter(|_| kind == ItemKind::File);
    let target = state.shortcut_target.clone().filter(|_| kind == ItemKind::Directory);
    let (placement, shortcut_target) = match target {
        Some(_) if listed_file_system != CloudFileSystemId::OWN => (Placement::Skipped(SkipReason::Shared), None),
        target if has_no_valid_size && state.placement == Placement::Placed => (Placement::Skipped(SkipReason::NoValidSize), target),
        target => (state.placement, target),
    };
    ListedItem { item_id: state.item.item_id.as_str().to_owned(), parent_id, kind, name: name_in_store_of(state), content, item_tag: state.item_tag.clone(), mime, placement, web_link_extension, shortcut_target }
}

/// The row of `item` says the cloud has what `listed` says, and that it is of `file_system`: a
/// change that was decided to be written. `row` and `parent_row` are the rows that have the item's id and its parent's;
/// one that is not there is made here, with the binding and the kind alone, the parent's
/// first, so that a parent has its row before its child whichever the page names first. The
/// kind of a parent no page named yet is a directory's by a guess.
/// `seen_in_full_listing`: the id of the full listing under way, when one is. Answers the row.
fn write_listed_item(tx: &Transaction<'_>, listed: &ListedItem, row: Option<&Item>, parent_row: Option<&Item>, file_system: CloudFileSystemId, reference: &dyn Fn(&str) -> CloudItemReference, seen_in_full_listing: Option<u64>) -> Result<LocalItemId, TreeError> {
    let directory = match parent_row {
        Some(parent_row) => parent_row.local_item_id,
        None => make_cloud_item(tx, &reference(&listed.parent_id), ItemKind::Directory, file_system)?,
    };
    let item = match row {
        Some(row) => row.local_item_id,
        None => make_cloud_item(tx, &reference(&listed.item_id), listed.kind, file_system)?,
    };
    let listed_version = ItemVersion { place: Some(ItemPlace { parent_local_item_id: directory, name: listed.name.clone() }), content: listed.content.clone() };
    let (cloud, duplicate_number) = shown_cloud_version(row, &listed_version, listed.web_link_extension.as_deref());
    let Some(place) = cloud.place.clone() else { return Err(refuse(format!("the item {:?} is listed with no place", listed.item_id))) };
    let place_before = row.and_then(|row| row.cloud.as_ref()).and_then(|cloud| cloud.place.as_ref());
    // What the steps remember of what the cloud has is void where this answer of the cloud
    // says otherwise, in the page's transaction. (A name found taken: the schema's
    // triggers, as the place is written.)
    // the cloud has the item at another place than the row said: a temporary name a step
    // remembered of it is not the name it is under, unless it is that very place.
    if row.is_some() && place_before != Some(&place) {
        forget_temporary_name_unless_at(tx, item, &place)?;
    }
    // An item an upload of this folder left that has another content now is another
    // client's.
    let content_tag = match &listed.content {
        Some(ContentVersion::Hashed { content_tag, .. }) => content_tag.as_ref(),
        Some(ContentVersion::ChangedHere { .. }) | None => None,
    };
    forget_mismatched_item_listed_changed(tx, &reference(&listed.item_id), content_tag, listed.item_tag.as_ref())?;
    let facts = CloudVersionFacts { item_tag: listed.item_tag.as_ref(), mime: listed.mime.as_deref(), duplicate_number, web_link_extension: listed.web_link_extension.as_deref() };
    set_cloud_version(tx, item, listed.kind, &cloud, facts, listed.placement, file_system, seen_in_full_listing)?;
    Ok(item)
}

/// [`ItemStore::write_listed_changes`], inside the caller's transaction, which is dropped
/// on any error. The only place of the module that holds what a listing hands over
/// ([`CloudChange`] and its item's state): each is taken apart here into the item's id, its
/// kind, its version, item tag and placement.
pub(crate) fn write_listed_changes(tx: &Transaction<'_>, listing: ListingId, changes: &[CloudChange], fetch_began_at_count: u64, page_end: &ChangePageEnd) -> Result<ListedPageOutcome, TreeError> {
    let Some(own_drive) = find_own_drive(tx)? else {
        return Err(refuse("the store does not know its drive: a listing is not written".to_owned()));
    };
    let listing = ListingUnderWay::find_of_page(tx, listing, fetch_began_at_count)?;
    let mut file_systems = read_cloud_file_systems(tx)?;
    // The folder of the shared folder listed; `None` for the account's own drive, whose root a
    // page names as such.
    let shared_folder = file_systems.list_shared_folders().find(|shared| shared.id == listing.file_system).cloned();
    let drive_id = shared_folder.as_ref().map_or(own_drive, |shared| shared.folder.drive_id.clone());
    let is_shared_folder = |item_id: &str| shared_folder.as_ref().is_some_and(|shared| shared.folder.item_id.as_str() == item_id);
    let full_listing = listing.full_listing().map(ListingId::as_u64);
    let reference = |item_id: &str| CloudItemReference { drive_id: drive_id.clone(), item_id: CloudItemId::new(item_id) };
    // The row that has an item id of the cloud: none has the empty text for one.
    let find_row = |item_id: &str| -> Result<Option<Item>, TreeError> {
        if item_id.is_empty() {
            return Ok(None);
        }
        find_bound_item(tx, &reference(item_id))
    };

    let left = |items: &[CloudItemId]| if items.is_empty() { LeftToReadAgain::Nothing } else { LeftToReadAgain::Something };

    // Of several changes of one item, the last counts.
    let mut last_change_of = HashMap::new();
    for (at, change) in changes.iter().enumerate() {
        // What is said of a directory's inside is no change of the directory.
        if !matches!(change, CloudChange::Unread(_) | CloudChange::Listed { .. }) {
            last_change_of.insert(change.item_id().as_str(), at);
        }
    }
    let counted = || changes.iter().enumerate().filter(|(at, change)| last_change_of.get(change.item_id().as_str()) == Some(at));
    let mut outcomes = vec![ListedChangeOutcome::Written; changes.len()];
    let mut outdated_items = Vec::new();

    for (at, change) in counted() {
        let CloudChange::Root(listed_root) = change else { continue };
        let root_id = listed_root.item.item_id.as_str();
        outcomes[at] = match &shared_folder {
            Some(_) => ListedChangeOutcome::Refused(ListedChangeRefusal::RootOutsideFolder),
            None => decide_listed_root(root_id, find_row(root_id)?.as_ref()),
        };
        match outcomes[at] {
            ListedChangeOutcome::Written => {
                bind_root(tx, &reference(root_id))?;
                set_cloud_item_tag(tx, LocalItemId::ROOT, listed_root.item_tag.as_ref())?;
                file_systems = read_cloud_file_systems(tx)?;
            }
            outcome => tracing::warn!("what the listing says of the root of the drive, {root_id:?}, is not written: {outcome:?}"),
        }
    }

    for (at, change) in counted() {
        let CloudChange::Present(listed_state) = change else { continue };
        let listed = listed_item_of(listed_state, listing.file_system);
        // The folder itself is the shortcut's directory, whose place is the account's to say.
        if is_shared_folder(&listed.item_id) {
            continue;
        }
        if shared_folder.is_some() && listed_state.item.drive_id != drive_id {
            outcomes[at] = ListedChangeOutcome::Refused(ListedChangeRefusal::OtherDrive);
            tracing::warn!("what the listing of a shared folder says of the item {:?} of another drive is not written", listed.item_id);
            continue;
        }
        // The directory of an item that is in a shared folder itself is the one the folder is shown at.
        let parent_row = match file_systems.find_of_folder(&reference(&listed.parent_id)) {
            Some(parent) => find_item(tx, parent.shown_at)?,
            None => find_row(&listed.parent_id)?,
        };
        let row = find_row(&listed.item_id)?;
        let Some(file_system) = decide_file_system(&file_systems, listing.file_system, row.as_ref(), parent_row.as_ref()) else {
            outcomes[at] = ListedChangeOutcome::LeftToInnerListing;
            continue;
        };
        // Asked only of an item listed as another kind than its row.
        let is_parent_here_or_agreed = match &row {
            Some(row) if row.kind != listed.kind => is_parent_here_or_agreed(tx, row.local_item_id)?,
            _ => false,
        };
        let mut listed = keep_known_size(fit_to_kind_of_row(listed, row.as_ref(), is_parent_here_or_agreed), row.as_ref());
        let is_shown_at_shortcut = file_systems.find_of_folder(&reference(&listed.item_id)).is_some();
        if is_shown_at_shortcut {
            listed.placement = Placement::Skipped(SkipReason::ShownAtShortcut);
        }
        outcomes[at] = decide_listed_item(&listed, row.as_ref(), parent_row.as_ref(), is_parent_here_or_agreed, fetch_began_at_count);
        match outcomes[at] {
            ListedChangeOutcome::Written => {
                let item = write_listed_item(tx, &listed, row.as_ref(), parent_row.as_ref(), file_system, &reference, full_listing)?;
                let file_system_before = row.as_ref().map_or(file_system, |row| row.cloud_file_system);
                if file_system_before != file_system {
                    // What this listing said of it while it was in a folder inside the listed one
                    // was left to that folder's.
                    let comes_from_inner = file_systems.is_inside(file_system_before, file_system);
                    let taken = take_below(tx, item, file_system, if comes_from_inner { Seen::ByListingUnderWay } else { Seen::AsItWas })?;
                    if comes_from_inner && taken > 0 {
                        ask_full_listing(tx, FullListingCause::RowsOfInnerFolder(file_system))?;
                    }
                }
                if let Some(target) = &listed.shortcut_target {
                    show_shortcut(tx, item, target)?;
                }
                if is_shown_at_shortcut || file_system_before != file_system || listed.shortcut_target.is_some() {
                    file_systems = read_cloud_file_systems(tx)?;
                }
            }
            ListedChangeOutcome::LeftToInnerListing => {}
            ListedChangeOutcome::Outdated => {
                outdated_items.push(CloudItemId::new(&listed.item_id));
                // The directory it is said to be in, when that is what the page is older
                // than: read again, it is given back as gone, or as where the cloud has it.
                if parent_row.as_ref().is_some_and(|parent| is_listed_parent_outdated(parent, fetch_began_at_count)) {
                    outdated_items.push(CloudItemId::new(&listed.parent_id));
                }
            }
            ListedChangeOutcome::Refused(refusal) => {
                tracing::warn!("what the listing says of the item {:?} is not written: {refusal:?}", listed.item_id);
                // Seen, even though its new version cannot be saved. A later page may
                // finish the sweep after a restart, so preserve the subtree here.
                if let (Some(full), Some(row)) = (full_listing, row.as_ref().filter(|row| row.cloud_file_system == listing.file_system)) {
                    super::item_row::set_seen_in_full_listing(tx, row.local_item_id, full)?;
                    mark_seen_below(tx, row.local_item_id, listing.file_system, full)?;
                }
            }
        }
    }

    for (at, change) in counted() {
        let CloudChange::Removed(item_id) = change else { continue };
        let item_id = item_id.as_str();
        // An item that is of another file system now is not this listing's to take.
        let row = find_row(item_id)?.filter(|row| row.cloud_file_system == listing.file_system);
        // A removal takes what the rows say the cloud has below the item, which a listing
        // does not always name: it is written whole, or, when a row below is left to be
        // read again, not at all. Of the shared folder itself, what is in it goes, and the
        // shortcut stays as the account's listing has it (`docs/design/shared-folders.md` §3.4).
        let directory = match &shared_folder {
            Some(shared) if is_shared_folder(item_id) => Some(shared.shown_at),
            _ => row.as_ref().map(|row| row.local_item_id),
        };
        let left_below = match directory {
            Some(directory) => list_left_below_in_cloud(tx, directory, listing.file_system, fetch_began_at_count)?,
            None => Vec::new(),
        };
        outcomes[at] = decide_listed_removal(item_id, row.as_ref(), fetch_began_at_count, left(&left_below));
        // The cloud does not have the item: when an upload of this folder left it, nothing
        // is left to remove.
        if outcomes[at] == ListedChangeOutcome::Written && !item_id.is_empty() {
            forget_mismatched_item(tx, &reference(item_id))?;
        }
        match outcomes[at] {
            // An item the client never knew, or forgot already, has no row to write.
            ListedChangeOutcome::Written => {
                if let Some(directory) = directory {
                    clear_cloud_versions_below(tx, directory, listing.file_system)?;
                }
                if let Some(row) = row.filter(|row| row.cloud.is_some()) {
                    clear_cloud_version(tx, row.local_item_id)?;
                }
            }
            ListedChangeOutcome::Outdated => {
                outdated_items.push(CloudItemId::new(item_id));
                outdated_items.extend(left_below);
            }
            ListedChangeOutcome::Refused(refusal) => tracing::warn!("that the listing says the item {item_id:?} is gone is not written: {refusal:?}"),
            ListedChangeOutcome::LeftToInnerListing => {}
        }
    }

    // Before the sweep of this page or a later one, which takes what was not seen.
    if let Some(full_listing) = full_listing {
        for change in changes {
            let CloudChange::Unread(item_id) = change else { continue };
            if let Some(row) = find_row(item_id.as_str())? {
                mark_seen_below(tx, row.local_item_id, listing.file_system, full_listing)?;
            }
        }
    }

    // Which directories the rows hold as they were listed. An item left to be read again is not as
    // its directory was listed, and which directory's it is the page does not say: if the daemon
    // stops before it is read, a tag kept here would hide it, so none of the page's is kept.
    // Nor is the tag of a directory kept that an item was listed in and not written: the rows lack it.
    let refused_in: HashSet<&str> = counted()
        .filter(|(at, _)| matches!(outcomes[*at], ListedChangeOutcome::Refused(_)))
        .filter_map(|(_, change)| if let CloudChange::Present(state) = change { state.parent.as_ref() } else { None })
        .map(|parent| parent.item_id.as_str())
        .collect();
    for change in changes {
        let (folder, tag) = match change {
            CloudChange::Listed { folder, tag } => (folder, tag.as_ref().filter(|_| outdated_items.is_empty() && !refused_in.contains(folder.as_str()))),
            CloudChange::Unread(folder) => (folder, None),
            CloudChange::Root(_) | CloudChange::Present(_) | CloudChange::Removed(_) => continue,
        };
        if let Some(row) = find_row(folder.as_str())? {
            set_listed_tag(tx, &row, tag, fetch_began_at_count)?;
        }
    }

    // What ends the page: the link is written last, and only when nothing is left to read
    // again. A full listing that ends takes what it did not see of its file system first; what was
    // confirmed of that since the listing began is to be read again too.
    let mut end = decide_page_end(listing.kind, page_end, PageProgress::Changes, left(&outdated_items));
    if let (PageEnd::FullListingSweeps, Some(full_listing)) = (end, full_listing) {
        outdated_items.extend(clear_cloud_versions_unseen(tx, listing.file_system, full_listing, listing.began_at_count)?);
        end = decide_page_end(listing.kind, page_end, PageProgress::ChangesAndSweep, left(&outdated_items));
    }
    if end == PageEnd::ListingEnds && listing.file_system == CloudFileSystemId::OWN {
        remove_without_shortcut(tx)?;
    }
    // What the page and the sweep wrote that the cloud does not have is under no temporary
    // name any more.
    forget_temporary_names_of_items_cloud_lacks(tx, listing.file_system)?;
    // A listing that ends is the cloud's whole answer about its file system, and about no other,
    // whose own listing may be stopped between two pages: a name found taken that no row has an
    // item under is taken no more (a row that left the name or was joined at it forgot the
    // taken name as it was written: the schema's triggers), and an item the cloud has under
    // a name another has too is shown under a number (`duplicate_numbers`).
    if end == PageEnd::ListingEnds {
        forget_taken_names_cloud_lacks(tx, listing.file_system)?;
        give_duplicate_numbers(tx, listing.file_system)?;
    }
    delete_rows_of_binding_alone(tx, listing.binding_alone_left_after_count(tx, end)?)?;
    listing.write_page_end(tx, end, page_end)?;
    let mut answered = HashSet::new();
    outdated_items.retain(|id| answered.insert(id.clone()));

    // Each change of an item has the outcome of the last one of it.
    let changes = changes.iter().enumerate().map(|(at, change)| outcomes[last_change_of.get(change.item_id().as_str()).copied().unwrap_or(at)]).collect();
    Ok(ListedPageOutcome { changes, outdated_items })
}

#[cfg(test)]
mod tests;
