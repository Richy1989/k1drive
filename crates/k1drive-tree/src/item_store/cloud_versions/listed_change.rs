//! What a listing says of one item, and what becomes of it: written into the item's row,
//! left because it may be older than what the cloud confirmed, or refused because no row can
//! say it. The decision is made here from what the listing says and from the rows it is
//! about, which the entry finds first; nothing here reads or writes the store.
//!
//! **Tested without the rest:**
// test: a_listed_version_is_outdated_for_a_row_stamped_later_unless_it_is_what_was_confirmed
// test: a_listed_removal_is_outdated_for_a_row_stamped_later_that_cloud_has
// test: a_listed_item_is_written_outdated_or_refused_by_what_it_says_and_the_rows_it_is_about
// test: a_web_link_listed_of_a_directory_the_folder_has_is_a_directory_it_cannot_show
// test: a_file_listed_with_no_valid_size_has_the_one_its_row_knows_of_the_same_content
// test: a_listed_removal_is_written_outdated_or_refused_by_the_row_it_is_about
// test: a_listed_root_is_written_or_refused_by_the_row_that_has_its_id
// test: a_listed_item_is_of_the_file_system_inside_its_directory_and_the_inner_folders_is_left_to_it

use std::ffi::OsString;

use k1drive_cloud::web_link::strip_extension;

use super::listing_under_way::LeftToReadAgain;
use crate::cloud_file_system::{CloudFileSystemId, CloudFileSystems};
use crate::model::{CloudItemReference, ContentVersion, Item, ItemKind, ItemTag, LocalItemId, Placement, SkipReason};

/// What became of one change of a listing given to the store
/// ([`ItemStore::write_listed_changes`](crate::ItemStore::write_listed_changes)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListedChangeOutcome {
    /// The row says what the listing said: a version written, or taken away. Also for an
    /// item listed gone that the store never knew.
    Written,
    /// Something was confirmed of the item after the fetch that brought the change began,
    /// and the change does not say what was confirmed: the row is left, and the item is to
    /// be read again from the cloud. Also when the removal of the directory the change says
    /// the item is in was confirmed after that fetch began: nothing is written of the item,
    /// and it is read again with the directory.
    Outdated,
    /// The item is in a shared folder inside the listed one, whose own listing writes its row:
    /// nothing was written of it ([`decide_file_system`]).
    LeftToInnerListing,
    /// No row can say what the listing said of the item: nothing was written of it, and
    /// nothing is to be read again.
    Refused(ListedChangeRefusal),
}

/// Why a change of a listing was refused: what the listing said that no row can say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListedChangeRefusal {
    /// The item has no id, or the empty text for one.
    NoItemId,
    /// An item that is not the root is given no parent, or the empty text for one.
    NoParent,
    /// The item is placed in itself.
    PlacedInItself,
    /// The item is of another kind than its row, which the folder shows or something was
    /// agreed on of: the kind of such an item never changes.
    KindChanged,
    /// The root of the drive is listed as an item with a place.
    RootGivenPlace,
    /// The root of the drive is listed gone.
    RootListedGone,
    /// The id the listing gives as the root's is that of a file, or of an item the folder
    /// shows: such a row is not the root.
    RootIdOfAnotherItem,
    /// A shared folder's listing names a drive's root: what it lists is in the folder.
    RootOutsideFolder,
    /// A shared folder's listing names an item of another drive than the folder's.
    OtherDrive,
}

/// What a listing says the cloud has of one item that is not the root, in the store's own
/// types: made at the entry's door from what the listing hands over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ListedItem {
    pub(super) item_id: String,
    /// The item id of the directory it is in; the empty text when the listing gives none.
    pub(super) parent_id: String,
    pub(super) kind: ItemKind,
    pub(super) name: OsString,
    /// Of a file, and of nothing else.
    pub(super) content: Option<ContentVersion>,
    pub(super) item_tag: Option<ItemTag>,
    /// The MIME type of a file's content, when the listing gives one.
    pub(super) mime: Option<String>,
    pub(super) placement: Placement,
    /// The web link extension `name` ends with, of a web link (`CloudItemState::web_link_extension`).
    pub(super) web_link_extension: Option<String>,
    /// The folder a shortcut of the account's points to, of a directory
    /// (`CloudItemState::shortcut_target`).
    pub(super) shortcut_target: Option<CloudItemReference>,
}

/// The cloud file system the item of `row` is of from a page on that says it is in the directory of
/// `parent_row`, the page being of the listing of `listed`; `None` where the page leaves the item
/// to the listing of the file system it is in (`docs/design/shared-folders.md` §3.3). The first that
/// holds:
///
/// - *no row has the directory yet*: the listed one, whose directory it is made as;
/// - *the file system inside the directory is the listed one*: that one;
/// - *it is that of a folder inside the listed one, and the item is of it already*: left. The inner
///   folder's own listing says everything of it, and the outer one may be behind it, after a stop
///   between two pages;
/// - *otherwise* the one inside the directory: the item is new, or came there from another; or the
///   directory is one the owner moved here from a shared folder beside this one, which no page has
///   named yet.
pub(super) fn decide_file_system(file_systems: &CloudFileSystems, listed: CloudFileSystemId, row: Option<&Item>, parent_row: Option<&Item>) -> Option<CloudFileSystemId> {
    let Some(parent_row) = parent_row else { return Some(listed) };
    let inside = file_systems.find_inside(parent_row);
    let is_left = inside != listed && row.is_some_and(|row| row.cloud_file_system == inside) && file_systems.is_inside(inside, listed);
    (!is_left).then_some(inside)
}

/// Whether what a page says `item` is — a version with the item tag `listed_item_tag` — may be
/// older than what the cloud confirmed of it: the row was stamped after the page's fetch
/// began, and the page does not say what was confirmed. It says that when the cloud was
/// confirmed to have the item and the page's item tag is the confirmed one.
pub(super) fn is_listed_version_outdated(item: &Item, fetch_began_at_count: u64, listed_item_tag: Option<&ItemTag>) -> bool {
    let is_what_was_confirmed = item.cloud.is_some() && listed_item_tag.is_some() && item.cloud_item_tag.as_ref() == listed_item_tag;
    item.confirmed_at_count > fetch_began_at_count && !is_what_was_confirmed
}

/// Whether the removal a page says of `item` may be older than what the cloud confirmed of
/// it: the row was stamped after the page's fetch began, and the cloud was confirmed to
/// have the item. What a removal means beyond the item it names — what is below a
/// directory — is asked of the rows below by the entry, and decided in
/// [`decide_listed_removal`].
pub(super) fn is_listed_removal_outdated(item: &Item, fetch_began_at_count: u64) -> bool {
    item.confirmed_at_count > fetch_began_at_count && item.cloud.is_some()
}

/// Whether a page that says an item is in the directory of `parent` may be older than what
/// the cloud confirmed of that directory: its row was stamped after the page's fetch began,
/// and the cloud was confirmed not to have it — its removal was confirmed to a step, by
/// itself or with a directory above it, which stamps every row it takes the cloud
/// version from. A page fetched before that names what the removal took.
pub(super) fn is_listed_parent_outdated(parent: &Item, fetch_began_at_count: u64) -> bool {
    parent.confirmed_at_count > fetch_began_at_count && parent.cloud.is_none()
}

/// Whether the kind a listing says is the kind of `row` from then on: while the folder does not
/// show the item and nothing was agreed on of it or in it (`is_parent_here_or_agreed`: a row
/// has it as its local or its synced parent). A row made at the first mention of a parent is a
/// directory by a guess, and a OneNote notebook may be listed after a section in it.
fn takes_listed_kind(row: &Item, is_parent_here_or_agreed: bool) -> bool {
    row.local.is_none() && row.synced_place.is_none() && row.synced_content.is_none() && !is_parent_here_or_agreed
}

/// `listed` as it can be written into `row`, the row that has its item id when there is one. A
/// web link listed of a directory that keeps its kind ([`takes_listed_kind`]) — the cloud made
/// a OneNote notebook of a directory the folder shows — is a directory the folder cannot show:
/// the plan takes it off the folder, and a listing that names it after that makes it the file.
/// Refused, it would be what a full listing did not see, with what is in it seen, and the plan
/// would ask for the next full listing without end. Any other is as it was listed. Pure.
pub(super) fn fit_to_kind_of_row(listed: ListedItem, row: Option<&Item>, is_parent_here_or_agreed: bool) -> ListedItem {
    let Some(extension) = listed.web_link_extension.as_deref() else { return listed };
    if !row.is_some_and(|row| row.kind == ItemKind::Directory && row.local_item_id != LocalItemId::ROOT && !takes_listed_kind(row, is_parent_here_or_agreed)) {
        return listed;
    }
    let name = listed.name.to_str().map_or_else(|| listed.name.clone(), |name| strip_extension(name, extension).into());
    ListedItem { kind: ItemKind::Directory, name, content: None, mime: None, web_link_extension: None, placement: Placement::Skipped(SkipReason::Unsupported), ..listed }
}

/// `listed` with the size `row` says, where the listing gives the file no valid one
/// ([`SkipReason::NoValidSize`]) and its content tag is that of the content the row says the cloud
/// has: the content did not change, so neither did its size, and the folder keeps the file, with its
/// copy on disk and its pin. Any other is as it was listed. Pure.
///
/// Only a row that is placed says a size the cloud gave: one that is not, for whatever reason, may
/// have the 0 that stands for none, and the file would be shown as an empty one.
pub(super) fn keep_known_size(listed: ListedItem, row: Option<&Item>) -> ListedItem {
    let known = row.filter(|row| row.placement == Placement::Placed).and_then(|row| row.cloud.as_ref()).and_then(|cloud| cloud.content.as_ref());
    match (known, &listed.content, listed.placement) {
        (Some(known), Some(ContentVersion::Hashed { mtime, mtime_nsec, hash, content_tag, .. }), Placement::Skipped(SkipReason::NoValidSize)) => {
            let Some(size) = known.find_size_of(content_tag.as_ref()) else { return listed };
            let content = ContentVersion::Hashed { size, mtime: *mtime, mtime_nsec: *mtime_nsec, hash: hash.clone(), content_tag: content_tag.clone() };
            ListedItem { content: Some(content), placement: Placement::Placed, ..listed }
        }
        _ => listed,
    }
}

/// What becomes of a listing's statement that the cloud has `listed`, given the row that has
/// its item id and the row that has its parent's, each when there is one. The first that
/// holds: an item with no id, with no parent, or in itself; the root given a place; a kind
/// that is not the row's, where the row does not take it ([`takes_listed_kind`]); a statement
/// that may be older than what was confirmed, of the item or of the directory it is said to be
/// in ([`is_listed_parent_outdated`]). `Written` otherwise: the rows it needs are then made
/// and written. What a file's row is named the parent of is the file's inside.
pub(super) fn decide_listed_item(listed: &ListedItem, row: Option<&Item>, parent_row: Option<&Item>, is_parent_here_or_agreed: bool, fetch_began_at_count: u64) -> ListedChangeOutcome {
    use ListedChangeOutcome::{Outdated, Refused, Written};
    if listed.item_id.is_empty() {
        return Refused(ListedChangeRefusal::NoItemId);
    }
    if listed.parent_id.is_empty() {
        return Refused(ListedChangeRefusal::NoParent);
    }
    if listed.parent_id == listed.item_id {
        return Refused(ListedChangeRefusal::PlacedInItself);
    }
    if row.is_some_and(|row| row.local_item_id == LocalItemId::ROOT) {
        return Refused(ListedChangeRefusal::RootGivenPlace);
    }
    if row.is_some_and(|row| row.kind != listed.kind && !takes_listed_kind(row, is_parent_here_or_agreed)) {
        return Refused(ListedChangeRefusal::KindChanged);
    }
    if row.is_some_and(|row| is_listed_version_outdated(row, fetch_began_at_count, listed.item_tag.as_ref())) {
        return Outdated;
    }
    if parent_row.is_some_and(|parent| is_listed_parent_outdated(parent, fetch_began_at_count)) {
        return Outdated;
    }
    Written
}

/// What becomes of a listing's statement that `root_item_id` is the root of the drive,
/// given the row that has that id when there is one: refused for no id, and for the id of
/// a file or of an item the folder shows. `Written` otherwise: row 1 is bound to it, in
/// place of a row that had the id as a parent named before the root came.
pub(super) fn decide_listed_root(root_item_id: &str, holder: Option<&Item>) -> ListedChangeOutcome {
    if root_item_id.is_empty() {
        return ListedChangeOutcome::Refused(ListedChangeRefusal::NoItemId);
    }
    match holder {
        Some(holder) if holder.local_item_id == LocalItemId::ROOT => ListedChangeOutcome::Written,
        Some(holder) if holder.local.is_some() || holder.kind != ItemKind::Directory => ListedChangeOutcome::Refused(ListedChangeRefusal::RootIdOfAnotherItem),
        _ => ListedChangeOutcome::Written,
    }
}

/// What becomes of a listing's statement that the item `item_id` is gone, given the row
/// that has the id when there is one, and whether the walk down from that row, by what the
/// rows say the cloud has below it, met a row left to be read again (`left_below`). The
/// first that holds: refused for no id and for the root; outdated when the row may hold
/// something newer; outdated when a row below is left, as a removal is written whole or
/// not at all; `Written` otherwise, also when there is no row. Of a shared folder itself there is
/// none, and `left_below` is what is in it.
pub(super) fn decide_listed_removal(item_id: &str, row: Option<&Item>, fetch_began_at_count: u64, left_below: LeftToReadAgain) -> ListedChangeOutcome {
    if item_id.is_empty() {
        return ListedChangeOutcome::Refused(ListedChangeRefusal::NoItemId);
    }
    match (row, left_below) {
        (Some(row), _) if row.local_item_id == LocalItemId::ROOT => ListedChangeOutcome::Refused(ListedChangeRefusal::RootListedGone),
        (Some(row), _) if is_listed_removal_outdated(row, fetch_began_at_count) => ListedChangeOutcome::Outdated,
        (_, LeftToReadAgain::Something) => ListedChangeOutcome::Outdated,
        _ => ListedChangeOutcome::Written,
    }
}

#[cfg(test)]
mod tests;
