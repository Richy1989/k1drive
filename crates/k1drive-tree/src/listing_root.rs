//! Where one listing of the cloud reads from ([`ListingRoot`]): the account's drive from its
//! root, or a shortcut's target, the folder of another drive a shortcut points to
//! (`docs/design/shared-folders.md` §3.3, §3.4); and which of them an item is listed by
//! ([`find_listing_root`]).
//!
//! **State owned:** none: values, and a decision of the rows given.
//!
//! **The rule.** An item is in the root of its directory: the one the cloud has it in when
//! the cloud has it, else the one the folder shows it in, else the one both sides last agreed
//! on. The row of a shortcut is the root of
//! what is in it; the shortcut's own row is in the root of its own directory, as its place
//! and name are of the account's drive. A walk that meets a row with no directory on either
//! side, a directory a listing named before its own entry came, ends in the drive's root: no
//! shortcut's listing lists what it cannot reach from its target, and the drive's full
//! listing takes what it did not see.
//!
//! **Tested without the rest:**
// test: an_item_is_in_the_root_of_its_directory_and_a_shortcut_is_the_root_of_what_is_in_it
// test: the_cloud_says_the_root_of_an_item_it_has_and_the_folder_of_one_it_does_not
// test: a_walk_that_meets_no_directory_ends_in_the_drives_root

use crate::model::{CloudItemReference, Item, LocalItemId};

/// Where one listing reads from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ListingRoot {
    /// The account's drive, from its root: `CloudDrive::read_changes`.
    Drive,
    /// The target of the shortcut whose row this is: `CloudDrive::read_folder_changes` of it.
    Shortcut(LocalItemId),
}

/// A shortcut's row and the folder it points to, as the store has them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcut {
    pub shortcut: LocalItemId,
    pub target: CloudItemReference,
}

/// The root `item` is listed by, by the rule of the module, `find` giving the row of an id
/// (`None` for one with no row). A chain longer than any drive's ends in the drive's root.
pub fn find_listing_root<'a>(item: &Item, find: impl Fn(LocalItemId) -> Option<&'a Item>) -> ListingRoot {
    let step = |id: LocalItemId| Ok::<_, std::convert::Infallible>(find(id).map(|row| RootStep { is_shortcut: row.shortcut_target.is_some(), directory: directory_of(row) }));
    match walk_to_listing_root(directory_of(item), step) {
        Ok(root) => root,
        Err(never) => match never {},
    }
}

/// What the walk of [`find_listing_root`] asks of a row: whether it is a shortcut's, and the
/// directory it is in by the rule of the module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RootStep {
    pub(crate) is_shortcut: bool,
    pub(crate) directory: Option<LocalItemId>,
}

/// The walk of [`find_listing_root`] from an item's directory, `step` telling of each row up
/// (`None` for an id with no row); for a caller that reads the rows one by one, as the store
/// does.
pub(crate) fn walk_to_listing_root<E>(directory: Option<LocalItemId>, mut step: impl FnMut(LocalItemId) -> Result<Option<RootStep>, E>) -> Result<ListingRoot, E> {
    let mut at = directory;
    for _ in 0..crate::MAX_CHAIN {
        let Some(directory) = at else { return Ok(ListingRoot::Drive) };
        let Some(row) = step(directory)? else { return Ok(ListingRoot::Drive) };
        if row.is_shortcut {
            return Ok(ListingRoot::Shortcut(directory));
        }
        at = row.directory;
    }
    Ok(ListingRoot::Drive)
}

/// The directory an item is in, for its root: the cloud's when the cloud has it, else the
/// one the folder shows it in, else the one both sides last agreed on. `None` for the root
/// and for a row with none of them.
pub(crate) fn directory_of(item: &Item) -> Option<LocalItemId> {
    let cloud = item.cloud.as_ref().and_then(|cloud| cloud.place.as_ref());
    let local = item.local.as_ref().and_then(|local| local.place.as_ref());
    cloud.or(local).or(item.synced_place.as_ref()).map(|place| place.parent_local_item_id)
}

#[cfg(test)]
mod tests;
