//! A full listing that was asked for and has not begun, of each listing root, kept across a
//! stop of the daemon.
//!
//! **State owned:** one key of each root's: of `meta` for the drive's listing, of
//! `shortcut_listings` for a shortcut's. Set by [`ItemStore::request_full_listing`], for the
//! root its cause names; taken away by `begin_full_listing` of that root, in its transaction.
//!
//! **Answers for:** the plan's `PlanFault::FullListingNeeded` and a listing cycle that
//! failed part-way reaching the next cycle, also after a restart.
//!
//! **Tested without the rest:**
// test: a_full_listing_that_was_asked_for_is_still_asked_for_after_the_store_is_opened_again
// test: beginning_a_full_listing_takes_the_request_away
// test: beginning_a_listing_of_changes_leaves_the_request
use rusqlite::Connection;

use super::item_row::{find_listing_root, list_shortcuts};
use super::{shortcut_listings, ItemStore};
use crate::listing_root::ListingRoot;
use crate::model::LocalItemId;
use crate::{meta, TreeError};

/// Why a full listing is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FullListingCause {
    /// The plan found a row whose cloud side cannot be judged, with no listing under
    /// way that would say it (`PlanFault::FullListingNeeded`): which item.
    PlanFault(LocalItemId),
    /// The check at start bound an entry by a mark no row had: the cloud's version of it
    /// is not known (`docs/design/mount.md` §7.4).
    BoundByMarkAtStart,
}

/// Whether a full listing of `root` was asked for and has not begun.
pub(super) fn is_full_listing_requested(conn: &Connection, root: ListingRoot) -> Result<bool, TreeError> {
    Ok(shortcut_listings::get(conn, root, meta::FULL_LISTING_REQUESTED)?.is_some())
}

/// A full listing of `root` begins: what was asked for is under way. Called by the beginning
/// of a full listing, in its transaction.
pub(super) fn forget_full_listing_request(conn: &Connection, root: ListingRoot) -> Result<(), TreeError> {
    shortcut_listings::set(conn, root, meta::FULL_LISTING_REQUESTED, None)
}

impl FullListingCause {
    /// The cause in words, for the journal: what the store keeps while the request stands.
    fn describe(self) -> String {
        match self {
            Self::PlanFault(item) => format!("the plan cannot judge item {item}"),
            Self::BoundByMarkAtStart => "the check at start bound an entry by its mark".to_owned(),
        }
    }
}

impl ItemStore<'_> {
    /// Asks that the next listing of each root `cause` names be a full one: for a fault of
    /// the plan, the root of its item (`crate::listing_root`); for entries bound by their
    /// marks, every root, as an entry's root is not known before its rows are listed. Called by
    /// the plan's task for a fault of the plan, and by the start of a folder whose check bound
    /// entries by their marks. One transaction; asking twice is asking once, and the first
    /// cause is the one kept. The cause is for the journal. Asked for while a full listing of
    /// the root is under way, it is the next one that is asked for.
    pub fn request_full_listing(&mut self, cause: FullListingCause) -> Result<(), TreeError> {
        self.write(|tx| {
            let roots = match cause {
                FullListingCause::PlanFault(item) => vec![find_listing_root(tx, item)?],
                FullListingCause::BoundByMarkAtStart => std::iter::once(ListingRoot::Drive).chain(list_shortcuts(tx)?.into_iter().map(|shortcut| ListingRoot::Shortcut(shortcut.shortcut))).collect(),
            };
            for root in roots {
                if is_full_listing_requested(tx, root)? {
                    continue;
                }
                tracing::info!("a full listing of {root:?} is asked for: {}", cause.describe());
                shortcut_listings::set(tx, root, meta::FULL_LISTING_REQUESTED, Some(&cause.describe()))?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
