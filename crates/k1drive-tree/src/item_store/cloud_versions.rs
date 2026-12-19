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
//!    item's row. The parent has a row and is a directory when that statement runs, which
//!    is all the schema asks of it. No index asks for one item per name in the cloud, so
//!    two rows may say one place between two statements and between two pages, and a
//!    directory may be below what is below it. With a shortcut's row, the folder it points to
//!    is the shortcut's: a row another shortcut's listing made of that folder says from then on
//!    that it is shown at the shortcut, and what is in it is in the shortcut
//!    (`give_target_to_shortcut`).
//! 4. Every item the page says is gone, after all of the above: its row has no cloud
//!    version from then on, and neither has what the rows say the cloud has below it, which
//!    a listing does not always name. What the same page moved out of a directory is not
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
//! because it may be older than what the cloud confirmed; or refused, for the one item and
//! with its reason ([`ListedChangeRefusal`]), the rest of the page being written.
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
use super::item_pins::forget_pin_of_binding;
use super::item_row::{
    clear_cloud_version, clear_cloud_versions_below, clear_cloud_versions_unseen, delete_rows_of_binding_alone, find_bound_item, find_item, find_listing_root, find_listing_root_within, list_children_in_cloud, list_left_below_in_cloud, list_shortcuts, move_children_in_cloud, set_cloud_item_tag, set_cloud_version, set_placement,
    shown_cloud_version, CloudVersionFacts,
};
use crate::listing_root::{ListingRoot, Shortcut};
use super::{refuse, ItemStore};
use crate::model::{ChangePageEnd, CloudChange, CloudItemId, CloudItemKind, CloudItemReference, CloudItemState, ContentVersion, DriveId, Item, ItemKind, ItemPlace, ItemVersion, LocalItemId, Placement, SkipReason};
use crate::{meta, TreeError};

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
use listed_change::{decide_listed_item, decide_listed_removal, decide_listed_root, is_listed_parent_outdated, ListedItem};
pub use listing_under_way::{ListingId, ListingKind, ListingUnderWay};
pub(crate) use listing_under_way::find_change_cursor;
pub(super) use listing_under_way::list_roots_under_way;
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
/// A shortcut to a folder of `own_drive`, the account's, is one the folder does not show, whatever
/// drive it is in (`docs/design/shared-folders.md` §3.3): its target is not kept, so it has no
/// listing, and the folder it points to is where the account has it and nowhere else.
fn listed_item_of(state: &CloudItemState, own_drive: &DriveId) -> ListedItem {
    let kind = item_kind_of(state.kind);
    let file_content = state.content.as_ref().filter(|_| kind == ItemKind::File);
    let content = file_content.map(|content| ContentVersion::Hashed { size: content.size, mtime: content.mtime, mtime_nsec: 0, hash: content.hash.clone(), content_tag: content.content_tag.clone() });
    let mime = file_content.and_then(|content| content.mime.clone());
    let parent_id = state.parent.as_ref().map(|parent| parent.item_id.as_str().to_owned()).unwrap_or_default();
    let web_link_extension = state.web_link_extension.clone().filter(|_| kind == ItemKind::File);
    let target = state.shortcut_target.clone().filter(|_| kind == ItemKind::Directory);
    let (placement, shortcut_target) = match target {
        Some(target) if target.drive_id == *own_drive => (Placement::Skipped(SkipReason::Shared), None),
        target => (state.placement, target),
    };
    ListedItem { item_id: state.item.item_id.as_str().to_owned(), parent_id, kind, name: name_in_store_of(state), content, item_tag: state.item_tag.clone(), mime, placement, web_link_extension, shortcut_target }
}

/// The row of `item` says the cloud has what `listed` says: a change that was decided to be
/// written. `row` and `parent_row` are the rows that have the item's id and its parent's;
/// one that is not there is made here, with the binding and the kind alone, the parent's
/// first, so that a parent has its row before its child whichever the page names first.
/// `seen_in_full_listing`: the id of the full listing under way, when one is. Answers the row.
fn write_listed_item(tx: &Transaction<'_>, listed: &ListedItem, row: Option<&Item>, parent_row: Option<&Item>, drive_id: &DriveId, seen_in_full_listing: Option<u64>) -> Result<LocalItemId, TreeError> {
    let reference = |item_id: &str| CloudItemReference { drive_id: drive_id.clone(), item_id: CloudItemId::new(item_id) };
    let directory = match parent_row {
        Some(parent_row) => parent_row.local_item_id,
        None => make_cloud_item(tx, &reference(&listed.parent_id), ItemKind::Directory)?,
    };
    let item = match row {
        Some(row) => row.local_item_id,
        None => make_cloud_item(tx, &reference(&listed.item_id), listed.kind)?,
    };
    // A shortcut that points elsewhere, or nowhere any more, has none of what its rows below
    // say of the folder it pointed to; its listing goes with its target (`shortcut_listings`).
    if row.is_some_and(|row| row.shortcut_target.is_some() && row.shortcut_target != listed.shortcut_target) {
        clear_cloud_versions_below(tx, item)?;
    }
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
    let facts = CloudVersionFacts { item_tag: listed.item_tag.as_ref(), mime: listed.mime.as_deref(), duplicate_number, web_link_extension: listed.web_link_extension.as_deref(), shortcut_target: listed.shortcut_target.as_ref() };
    set_cloud_version(tx, item, &cloud, facts, listed.placement, seen_in_full_listing)?;
    Ok(item)
}

/// The folder `target` of another drive is shown at `shortcut` from now on, the row of a shortcut
/// that points to it (`docs/design/shared-folders.md` §3.3). A row it has, which the listing of a
/// shortcut to a folder above it made before this one came, says so
/// ([`Item::is_shown_at_shortcut`]) and loses its pin, and what the rows say the cloud has in it is
/// in the shortcut, where the shortcut's listing has it. The folder then moves what it shows of it
/// there, and takes the directory away.
fn give_target_to_shortcut(tx: &Transaction<'_>, shortcut: LocalItemId, target: &CloudItemReference) -> Result<(), TreeError> {
    let Some(directory) = find_bound_item(tx, target)?.filter(|row| row.cloud.is_some()).map(|row| row.local_item_id) else { return Ok(()) };
    // A temporary name a step remembered of an item is of the directory it was in.
    for child in list_children_in_cloud(tx, directory)? {
        if let Some(place) = child.cloud.and_then(|cloud| cloud.place) {
            forget_temporary_name_unless_at(tx, child.local_item_id, &ItemPlace { parent_local_item_id: shortcut, name: place.name })?;
        }
    }
    move_children_in_cloud(tx, directory, shortcut)?;
    forget_pin_of_binding(tx, target)?;
    set_placement(tx, directory, Placement::Skipped(SkipReason::ShownAtShortcut))
}

/// [`ItemStore::write_listed_changes`], inside the caller's transaction, which is dropped
/// on any error. The only place of the module that holds what a listing hands over
/// ([`CloudChange`] and its item's state): each is taken apart here into the item's id, its
/// kind, its version, item tag and placement.
pub(crate) fn write_listed_changes(tx: &Transaction<'_>, listing: ListingId, changes: &[CloudChange], fetch_began_at_count: u64, page_end: &ChangePageEnd) -> Result<ListedPageOutcome, TreeError> {
    let Some(own_drive) = meta::get(tx, meta::DRIVE_ID)?.and_then(DriveId::new) else {
        return Err(refuse("the store does not know its drive: a listing is not written".to_owned()));
    };
    let listing = ListingUnderWay::find_of_page(tx, listing, fetch_began_at_count)?;
    let page_root = PageRoot::of(tx, listing.root, own_drive.clone())?;
    let drive_id = page_root.drive_id.clone();
    let full_listing = listing.full_listing().map(ListingId::as_u64);
    // The row that has an item id of the cloud: none has the empty text for one.
    let find_row = |item_id: &str| -> Result<Option<Item>, TreeError> {
        if item_id.is_empty() {
            return Ok(None);
        }
        find_bound_item(tx, &CloudItemReference { drive_id: drive_id.clone(), item_id: CloudItemId::new(item_id) })
    };
    // The row of the directory an item is said to be in: a shortcut's own for its target.
    let find_directory_row = |item_id: &str| -> Result<Option<Item>, TreeError> {
        match page_root.shortcut_of_target(item_id) {
            Some(shortcut) => find_item(tx, shortcut),
            None => find_row(item_id),
        }
    };

    let left = |items: &[CloudItemId]| if items.is_empty() { LeftToReadAgain::Nothing } else { LeftToReadAgain::Something };

    // Of several changes of one item, the last counts.
    let mut last_change_of = HashMap::new();
    for (at, change) in changes.iter().enumerate() {
        last_change_of.insert(change.item_id().as_str(), at);
    }
    let counted = || changes.iter().enumerate().filter(|(at, change)| last_change_of.get(change.item_id().as_str()) == Some(at));
    let mut outcomes = vec![ListedChangeOutcome::Written; changes.len()];
    let mut outdated_items = Vec::new();

    for (at, change) in counted() {
        let CloudChange::Root(listed_root) = change else { continue };
        let root_id = listed_root.item.item_id.as_str();
        outcomes[at] = match page_root.shortcut {
            Some(_) => ListedChangeOutcome::Refused(ListedChangeRefusal::RootOutsideTarget),
            None => decide_listed_root(root_id, find_row(root_id)?.as_ref()),
        };
        match outcomes[at] {
            ListedChangeOutcome::Written => {
                bind_root(tx, &CloudItemReference { drive_id: drive_id.clone(), item_id: listed_root.item.item_id.clone() })?;
                set_cloud_item_tag(tx, LocalItemId::ROOT, listed_root.item_tag.as_ref())?;
            }
            outcome => tracing::warn!("what the listing says of the root of the drive, {root_id:?}, is not written: {outcome:?}"),
        }
    }

    // The targets of the other shortcuts into the drive a shortcut's page lists: what is in
    // them is theirs to list, whichever folder of the owner's holds them.
    let other_targets: Vec<CloudItemId> = match &page_root.shortcut {
        Some(own) => list_shortcuts(tx)?
            .into_iter()
            .filter(|other| other.target != own.target && other.target.drive_id == drive_id)
            .map(|other| other.target.item_id)
            .collect(),
        None => Vec::new(),
    };
    for (at, change) in counted() {
        let CloudChange::Present(listed_state) = change else { continue };
        let mut listed = listed_item_of(listed_state, &own_drive);
        // A shortcut's target is the shortcut's row, whose place is the drive's to say.
        if page_root.shortcut_of_target(&listed.item_id).is_some() {
            continue;
        }
        if page_root.shortcut.is_some() && listed_state.item.drive_id != drive_id {
            outcomes[at] = ListedChangeOutcome::Refused(ListedChangeRefusal::OtherDrive);
            tracing::warn!("what the listing of a shortcut says of the item {:?} of another drive is not written", listed.item_id);
            continue;
        }
        let (row, parent_row) = (find_row(&listed.item_id)?, find_directory_row(&listed.parent_id)?);
        if !other_targets.is_empty() && is_in_other_shortcut(tx, &listed, parent_row.as_ref(), &other_targets, listing.root)? {
            continue;
        }
        // What was shown at a shortcut that is gone stays so until a full listing of its root
        // begins, which names what is in it too (`full_listing_request`).
        if other_targets.iter().any(|target| target.as_str() == listed.item_id) || row.as_ref().is_some_and(Item::is_shown_at_shortcut) {
            listed.placement = Placement::Skipped(SkipReason::ShownAtShortcut);
        }
        outcomes[at] = decide_listed_item(&listed, row.as_ref(), parent_row.as_ref(), fetch_began_at_count);
        match outcomes[at] {
            ListedChangeOutcome::Written => {
                let item = write_listed_item(tx, &listed, row.as_ref(), parent_row.as_ref(), &drive_id, full_listing)?;
                if let Some(target) = &listed.shortcut_target {
                    give_target_to_shortcut(tx, item, target)?;
                }
            }
            ListedChangeOutcome::Outdated => {
                outdated_items.push(CloudItemId::new(&listed.item_id));
                // The directory it is said to be in, when that is what the page is older
                // than: read again, it is given back as gone, or as where the cloud has it.
                if parent_row.as_ref().is_some_and(|parent| is_listed_parent_outdated(parent, fetch_began_at_count)) {
                    outdated_items.push(CloudItemId::new(&listed.parent_id));
                }
            }
            ListedChangeOutcome::Refused(refusal) => tracing::warn!("what the listing says of the item {:?} is not written: {refusal:?}", listed.item_id),
        }
    }

    for (at, change) in counted() {
        let CloudChange::Removed(item_id) = change else { continue };
        let item_id = item_id.as_str();
        // A shortcut's target gone: what the rows say is in it goes, and the shortcut stays as
        // the drive's listing has it (`docs/design/shared-folders.md` §3.4).
        if let Some(shortcut) = page_root.shortcut_of_target(item_id) {
            let left_below = list_left_below_in_cloud(tx, shortcut, fetch_began_at_count)?;
            outcomes[at] = decide_listed_removal(item_id, None, fetch_began_at_count, left(&left_below));
            match outcomes[at] {
                ListedChangeOutcome::Written => clear_cloud_versions_below(tx, shortcut)?,
                _ => {
                    outdated_items.push(CloudItemId::new(item_id));
                    outdated_items.extend(left_below);
                }
            }
            continue;
        }
        // An item another root lists now is not this listing's to take.
        let row = match find_row(item_id)? {
            Some(row) if find_listing_root(tx, row.local_item_id)? == listing.root => Some(row),
            Some(_) | None => None,
        };
        // A removal takes what the rows say the cloud has below the item, which a listing
        // does not always name: it is written whole, or, when a row below is left to be
        // read again, not at all.
        let left_below = match &row {
            Some(row) => list_left_below_in_cloud(tx, row.local_item_id, fetch_began_at_count)?,
            None => Vec::new(),
        };
        outcomes[at] = decide_listed_removal(item_id, row.as_ref(), fetch_began_at_count, left(&left_below));
        // The cloud does not have the item: when an upload of this folder left it, nothing
        // is left to remove.
        if outcomes[at] == ListedChangeOutcome::Written && !item_id.is_empty() {
            forget_mismatched_item(tx, &CloudItemReference { drive_id: drive_id.clone(), item_id: CloudItemId::new(item_id) })?;
        }
        match (outcomes[at], row) {
            (ListedChangeOutcome::Written, Some(row)) => {
                clear_cloud_versions_below(tx, row.local_item_id)?;
                if row.cloud.is_some() {
                    clear_cloud_version(tx, row.local_item_id)?;
                }
            }
            // An item the client never knew, or forgot already, has no row to write.
            (ListedChangeOutcome::Written, None) => {}
            (ListedChangeOutcome::Outdated, _) => {
                outdated_items.push(CloudItemId::new(item_id));
                outdated_items.extend(left_below);
            }
            (ListedChangeOutcome::Refused(refusal), _) => tracing::warn!("that the listing says the item {item_id:?} is gone is not written: {refusal:?}"),
        }
    }

    // What ends the page: the link is written last, and only when nothing is left to read
    // again. A full listing that ends takes what it did not see of its root first; what was
    // confirmed of that since the listing began is to be read again too.
    let mut end = decide_page_end(listing.kind, page_end, PageProgress::Changes, left(&outdated_items));
    if let (PageEnd::FullListingSweeps, Some(full_listing)) = (end, full_listing) {
        outdated_items.extend(clear_cloud_versions_unseen(tx, listing.root, full_listing, listing.began_at_count)?);
        end = decide_page_end(listing.kind, page_end, PageProgress::ChangesAndSweep, left(&outdated_items));
    }
    // What the page and the sweep wrote that the cloud does not have is under no temporary
    // name any more.
    forget_temporary_names_of_items_cloud_lacks(tx)?;
    // A listing that ends is the cloud's whole answer: a name found taken that no row has an
    // item under is taken no more (a row that left the name or was joined at it forgot the
    // taken name as it was written: the schema's triggers), and an item the cloud has under
    // a name another has too is shown under a number (`duplicate_numbers`).
    if end == PageEnd::ListingEnds {
        forget_taken_names_cloud_lacks(tx)?;
        give_duplicate_numbers(tx)?;
    }
    delete_rows_of_binding_alone(tx, listing.binding_alone_left_after_count(tx, end)?)?;
    listing.write_page_end(tx, end, page_end)?;
    let mut answered = HashSet::new();
    outdated_items.retain(|id| answered.insert(id.clone()));

    // Each change of an item has the outcome of the last one of it.
    let changes = changes.iter().enumerate().map(|(at, change)| outcomes[last_change_of.get(change.item_id().as_str()).copied().unwrap_or(at)]).collect();
    Ok(ListedPageOutcome { changes, outdated_items })
}

/// Whether `listed`, said by the listing of `root`, a shortcut's, in the directory whose row is
/// `parent_row`, is in another shortcut, whose listing has it, `other_targets` being the targets
/// of the shortcuts into the same drive (`docs/design/shared-folders.md` §3.3): an item in such a
/// target, or in a directory another root lists. No two listings then move the items of a folder
/// between them. The target itself is in no shortcut: it is written where the owner has it, as a
/// folder that is shown at its shortcut.
fn is_in_other_shortcut(tx: &Transaction<'_>, listed: &ListedItem, parent_row: Option<&Item>, other_targets: &[CloudItemId], root: ListingRoot) -> Result<bool, TreeError> {
    if other_targets.iter().any(|target| target.as_str() == listed.parent_id) {
        return Ok(true);
    }
    match parent_row {
        Some(parent) => Ok(find_listing_root_within(tx, parent.local_item_id)? != root),
        None => Ok(false),
    }
}

/// Where a page of a listing is written: the drive it lists, and for a shortcut's listing,
/// the shortcut's row and its target.
struct PageRoot {
    drive_id: DriveId,
    shortcut: Option<Shortcut>,
}

impl PageRoot {
    /// The page root of a listing of `root`, in a store whose own drive is `own_drive`.
    /// Refused for a shortcut's root whose row has no target: its listing went with it.
    fn of(conn: &rusqlite::Connection, root: ListingRoot, own_drive: DriveId) -> Result<Self, TreeError> {
        match root {
            ListingRoot::Drive => Ok(Self { drive_id: own_drive, shortcut: None }),
            ListingRoot::Shortcut(shortcut) => match find_item(conn, shortcut)?.and_then(|row| row.shortcut_target) {
                Some(target) => Ok(Self { drive_id: target.drive_id.clone(), shortcut: Some(Shortcut { shortcut, target }) }),
                None => Err(refuse(format!("item {shortcut} is no shortcut: its listing is not written"))),
            },
        }
    }

    /// The shortcut's row, when `item_id` is the target of the shortcut whose listing this is.
    fn shortcut_of_target(&self, item_id: &str) -> Option<LocalItemId> {
        self.shortcut.as_ref().filter(|shortcut| shortcut.target.item_id.as_str() == item_id).map(|shortcut| shortcut.shortcut)
    }
}

#[cfg(test)]
mod tests;
