//! The faults of the plan: each said once in the journal, and the full listing a
//! `PlanFault::FullListingNeeded` asks for, asked once per item.
//!
//! **State owned:** for the task's run, the faults of the last plan, and the items a full
//! listing was asked for that no listing ended for since. Changed by the plan's loop alone:
//! with each plan made ([`PlanFaults::note_plan`]), with each request the store took
//! ([`PlanFaults::note_full_listing_asked`]), and when a listing ended
//! ([`PlanFaults::note_listing_ended`]). The request itself is the store's
//! (`ItemStore::request_full_listing`), and asking the poller for a cycle is the loop's.
//!
//! **Answers for:** a fault the plans answer round after round being one line in the
//! journal and one request, not one per plan.
//!
//! **Tested without the rest** (pure):
// test: a_fault_is_said_once_while_the_plans_answer_it_and_again_after_it_went_away
// test: a_full_listing_is_asked_once_per_item_until_a_listing_ended
// test: a_listing_that_ended_while_a_request_stands_clears_nothing
// test: a_request_of_a_shared_folder_that_cannot_be_read_is_not_waited_for

use std::collections::{BTreeMap, BTreeSet};

use k1drive_tree::{CloudFileSystemId, LocalItemId, PlanFault, SharedFolderHold};

/// The faults said, and the full listings asked.
#[derive(Debug, Default)]
pub(crate) struct PlanFaults {
    /// The faults of the last plan: what a fault is said once by.
    told: Vec<PlanFault>,
    /// The items a full listing was asked for (`PlanFault::FullListingNeeded`) that no
    /// listing ended for since: none is asked for these again.
    full_listings_asked: BTreeSet<LocalItemId>,
}

impl PlanFaults {
    /// A plan was made with `faults`: those of them the plan before did not answer, to be
    /// said; the faults kept are this plan's from now on, so that one that went away and
    /// comes back is said again.
    pub(crate) fn note_plan(&mut self, faults: &[PlanFault]) -> Vec<PlanFault> {
        let new_faults = faults.iter().filter(|fault| !self.told.contains(fault)).cloned().collect();
        faults.clone_into(&mut self.told);
        new_faults
    }

    /// The items of `faults` a full listing is to be asked for: each that a
    /// `PlanFault::FullListingNeeded` names and that was not asked for since a listing
    /// ended.
    pub(crate) fn list_full_listings_to_ask(&self, faults: &[PlanFault]) -> Vec<LocalItemId> {
        let needed = faults.iter().filter_map(|fault| if let PlanFault::FullListingNeeded(item) = fault { Some(*item) } else { None });
        needed.filter(|item| !self.full_listings_asked.contains(item)).collect()
    }

    /// The store took the request of a full listing for `item`: it is not asked again until
    /// a listing ended. A request that failed is not noted: the next plan that answers the
    /// fault asks again.
    pub(crate) fn note_full_listing_asked(&mut self, item: LocalItemId) {
        self.full_listings_asked.insert(item);
    }

    /// A listing ended, and the store still keeps the request of a full listing of each of
    /// `requested` (`ItemReader::list_full_listings_requested`). One it keeps has not begun: the
    /// listing that ended is not the one asked for, and nothing is forgotten. Else the items asked
    /// for are: a plan that still answers their fault asks again. The request of a shared folder that
    /// cannot be read, as its hold of `holds` says, is not waited for: it may stand for good.
    pub(crate) fn note_listing_ended(&mut self, requested: &[CloudFileSystemId], holds: &BTreeMap<CloudFileSystemId, SharedFolderHold>) {
        if !requested.iter().any(|file_system| holds.get(file_system).is_none_or(|hold| hold.lets_it_be_listed())) {
            self.full_listings_asked.clear();
        }
    }
}

#[cfg(test)]
mod tests;
