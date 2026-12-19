//! A full listing that was asked for and has not begun, kept across a stop of the daemon.
//!
//! **State owned:** one key of `meta`. Set by [`ItemStore::request_full_listing`]; taken
//! away by `begin_full_listing`, in its transaction.
//!
//! **Answers for:** the plan's `PlanFault::FullListingNeeded`, the check at start, a store
//! migrated to version 36 that holds a OneNote notebook, and a listing cycle that failed
//! part-way reaching the next cycle, also after a restart.
//!
//! **Tested without the rest:**
// test: a_full_listing_that_was_asked_for_is_still_asked_for_after_the_store_is_opened_again
// test: beginning_a_full_listing_takes_the_request_away
// test: beginning_a_listing_of_changes_leaves_the_request
use rusqlite::Connection;

use super::ItemStore;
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
    /// A store of a version before 36 holds a OneNote notebook as a directory, which a listing
    /// of changes does not say is a file while the notebook does not change
    /// (`docs/design/cloud-services.md` §6.4).
    NotebooksAsDirectories,
}

/// Whether a full listing was asked for and has not begun.
pub(super) fn is_full_listing_requested(conn: &Connection) -> Result<bool, TreeError> {
    Ok(meta::get(conn, meta::FULL_LISTING_REQUESTED)?.is_some())
}

/// Asks, in the transaction behind `conn`, that the next listing be a full one, for `cause`:
/// asking twice is asking once, and the first cause is the one kept.
pub(crate) fn ask_full_listing(conn: &Connection, cause: FullListingCause) -> Result<(), TreeError> {
    if is_full_listing_requested(conn)? {
        return Ok(());
    }
    tracing::info!("a full listing is asked for: {}", cause.describe());
    meta::set(conn, meta::FULL_LISTING_REQUESTED, Some(&cause.describe()))
}

/// A full listing begins: what was asked for is under way. Called by the beginning of a
/// full listing, in its transaction.
pub(super) fn forget_full_listing_request(conn: &Connection) -> Result<(), TreeError> {
    meta::set(conn, meta::FULL_LISTING_REQUESTED, None)
}

impl FullListingCause {
    /// The cause in words, for the journal: what the store keeps while the request stands.
    fn describe(self) -> String {
        match self {
            Self::PlanFault(item) => format!("the plan cannot judge item {item}"),
            Self::BoundByMarkAtStart => "the check at start bound an entry by its mark".to_owned(),
            Self::NotebooksAsDirectories => "the store of an older version holds OneNote notebooks as directories".to_owned(),
        }
    }
}

impl ItemStore<'_> {
    /// Asks that the next listing be a full one. Called by the plan's task for a fault of
    /// the plan, and by the start of a folder whose check bound
    /// entries by their marks. One transaction; asking twice is asking once, and the
    /// first cause is the one kept. The cause is for the journal. Asked for while a full
    /// listing is under way, it is the next one that is asked for.
    pub fn request_full_listing(&mut self, cause: FullListingCause) -> Result<(), TreeError> {
        self.write(|tx| ask_full_listing(tx, cause))
    }
}

#[cfg(test)]
mod tests;
