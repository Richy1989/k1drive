use super::*;

fn item(number: i64) -> LocalItemId {
    LocalItemId::new(number)
}

#[test]
fn a_fault_is_said_once_while_the_plans_answer_it_and_again_after_it_went_away() {
    let mut faults = PlanFaults::default();
    let (against_rules, no_free_name) = (PlanFault::RowAgainstRules(item(1)), PlanFault::NoFreeName(item(2)));
    assert_eq!(faults.note_plan(std::slice::from_ref(&against_rules)), vec![against_rules.clone()]);
    assert_eq!(faults.note_plan(&[against_rules, no_free_name.clone()]), vec![no_free_name.clone()], "the one said before is not said again");
    assert_eq!(faults.note_plan(std::slice::from_ref(&no_free_name)), []);
    assert_eq!(faults.note_plan(&[]), []);
    assert_eq!(faults.note_plan(std::slice::from_ref(&no_free_name)), [no_free_name], "it went away and came back");
}

#[test]
fn a_full_listing_is_asked_once_per_item_until_a_listing_ended() {
    let mut faults = PlanFaults::default();
    let plan = [PlanFault::FullListingNeeded(item(1)), PlanFault::RowAgainstRules(item(2)), PlanFault::FullListingNeeded(item(3))];
    assert_eq!(faults.list_full_listings_to_ask(&plan), [item(1), item(3)], "only the faults that need a full listing");
    // The request of item 3 failed: it is asked again with the next plan.
    faults.note_full_listing_asked(item(1));
    assert_eq!(faults.list_full_listings_to_ask(&plan), [item(3)]);
    faults.note_full_listing_asked(item(3));
    assert_eq!(faults.list_full_listings_to_ask(&plan), []);
    faults.note_listing_ended(&[], &BTreeMap::new());
    assert_eq!(faults.list_full_listings_to_ask(&plan), [item(1), item(3)], "a listing ended: asked again while the plans answer the fault");
}

#[test]
fn a_listing_that_ended_while_a_request_stands_clears_nothing() {
    let mut faults = PlanFaults::default();
    let plan = [PlanFault::FullListingNeeded(item(1))];
    faults.note_full_listing_asked(item(1));
    let (own, shared) = (CloudFileSystemId::OWN, CloudFileSystemId::new(2));
    for (requested, holds) in [(own, BTreeMap::new()), (shared, BTreeMap::new()), (shared, BTreeMap::from([(shared, SharedFolderHold::ReadOnly)]))] {
        faults.note_listing_ended(&[requested], &holds);
        assert_eq!(faults.list_full_listings_to_ask(&plan), [], "the listing that ended is not the one asked for");
    }
}

/// A full listing of a shared folder that was given up is asked for until the folder can be read.
#[test]
fn a_request_of_a_shared_folder_that_cannot_be_read_is_not_waited_for() {
    let plan = [PlanFault::FullListingNeeded(item(1))];
    let shared = CloudFileSystemId::new(2);
    for hold in [SharedFolderHold::Unreachable, SharedFolderHold::NotGranted, SharedFolderHold::ChangesNotListed] {
        let mut faults = PlanFaults::default();
        let holds = BTreeMap::from([(shared, hold)]);
        faults.note_full_listing_asked(item(1));
        faults.note_listing_ended(&[CloudFileSystemId::OWN, shared], &holds);
        assert_eq!(faults.list_full_listings_to_ask(&plan), [], "the account's own is asked for too");
        faults.note_listing_ended(&[shared], &holds);
        assert_eq!(faults.list_full_listings_to_ask(&plan), [item(1)], "{hold:?}");
    }
}
