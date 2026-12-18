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

use std::collections::BTreeSet;

use k1drive_tree::{LocalItemId, PlanFault};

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

    /// A listing ended; `is_full_listing_requested` is whether the store still keeps a
    /// request of a full listing (`ItemReader::is_full_listing_requested`). One it keeps has
    /// not begun: the listing that ended is not the one asked for, and nothing is forgotten.
    /// Else the items asked for are: a plan that still answers their fault asks again.
    pub(crate) fn note_listing_ended(&mut self, is_full_listing_requested: bool) {
        if !is_full_listing_requested {
            self.full_listings_asked.clear();
        }
    }
}

#[cfg(test)]
mod tests;
