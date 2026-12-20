use k1drive_cloud::CloudError;
use k1drive_tree::{CloudFileSystemId, ItemStore, ListingKind, ListingUnderWay, TreeStore};

use super::*;

/// A listing of `kind` the store has under way, with `next_page` kept.
fn listing_under_way(kind: ListingKind, next_page: Option<&str>) -> ListingUnderWay {
    let mut store = TreeStore::in_memory().expect("a store");
    store.set_drive_id("d1").expect("the drive");
    let mut items: ItemStore<'_> = store.item_store();
    let mut listing = items.begin_full_listing(CloudFileSystemId::OWN).expect("a full listing");
    listing.kind = kind;
    listing.next_page = next_page.map(ChangeCursor::from);
    listing
}

fn cursor(text: &str) -> ChangeCursor {
    ChangeCursor::from(text)
}

fn failed() -> CloudError {
    CloudError::Failed("a cursor the service does not take".into())
}

fn transient() -> CloudError {
    CloudError::Transient("no connection".into())
}

const ORIGINS: [PageCursorOrigin; 3] = [PageCursorOrigin::KeptChangeCursor, PageCursorOrigin::KeptNextPage, PageCursorOrigin::GivenInThisCycle];

#[test]
fn no_change_cursor_and_nothing_under_way_begins_a_full_listing() {
    assert_eq!(decide_listing_start(None, None, false), ListingStart::BeginFullListing);
    assert_eq!(decide_listing_start(None, None, true), ListingStart::BeginFullListing);
}

#[test]
fn a_full_listing_under_way_goes_on_from_the_next_page_the_store_kept() {
    let listing = listing_under_way(ListingKind::Full, Some("next"));
    for change_cursor in [None, Some(&cursor("delta"))] {
        assert_eq!(decide_listing_start(Some(&listing), change_cursor, false), ListingStart::GoOnWithFullListing { listing: listing.clone(), next_page: cursor("next") });
    }
}

#[test]
fn a_full_listing_under_way_with_no_next_page_is_given_up_for_a_full_listing_begun_anew() {
    let listing = listing_under_way(ListingKind::Full, None);
    assert_eq!(decide_listing_start(Some(&listing), None, false), ListingStart::BeginFullListing);
    assert_eq!(decide_listing_start(Some(&listing), None, true), ListingStart::BeginFullListing);
    // Whatever change cursor is said beside it: no listing of changes takes its place.
    assert_eq!(decide_listing_start(Some(&listing), Some(&cursor("delta")), false), ListingStart::BeginFullListing);
}

/// A case the store never gives (a listing of changes is begun only from a change cursor, which
/// stays): the function answers it all the same.
#[test]
fn a_listing_of_changes_under_way_with_no_change_cursor_begins_a_full_listing() {
    let stopped = listing_under_way(ListingKind::Delta, Some("next"));
    assert_eq!(decide_listing_start(Some(&stopped), None, false), ListingStart::BeginFullListing);
    assert_eq!(decide_listing_start(Some(&stopped), None, true), ListingStart::BeginFullListing);
}

#[test]
fn a_change_cursor_begins_a_listing_of_changes_whatever_listing_of_changes_was_under_way() {
    let begun = ListingStart::BeginDeltaListing { change_cursor: cursor("delta") };
    assert_eq!(decide_listing_start(None, Some(&cursor("delta")), false), begun);
    let stopped = listing_under_way(ListingKind::Delta, Some("next"));
    assert_eq!(decide_listing_start(Some(&stopped), Some(&cursor("delta")), false), begun);
}

#[test]
fn a_full_listing_asked_for_wins_over_a_change_cursor_and_not_over_one_under_way() {
    assert_eq!(decide_listing_start(None, Some(&cursor("delta")), true), ListingStart::BeginFullListing);
    let stopped = listing_under_way(ListingKind::Delta, Some("next"));
    assert_eq!(decide_listing_start(Some(&stopped), Some(&cursor("delta")), true), ListingStart::BeginFullListing);
    let full = listing_under_way(ListingKind::Full, Some("next"));
    assert_eq!(decide_listing_start(Some(&full), None, true), ListingStart::GoOnWithFullListing { listing: full.clone(), next_page: cursor("next") });
}

#[test]
fn an_expired_feed_begins_a_full_listing() {
    for origin in ORIGINS {
        assert_eq!(decide_page_refusal(&CloudError::ChangeFeedExpired, origin, FullListingAllowance::Unused), AfterPageRefusal::BeginFullListing(CursorRefusal::FeedExpired));
    }
}

#[test]
fn a_refused_next_page_the_store_kept_begins_a_full_listing() {
    for error in [CloudError::NotFound, failed()] {
        assert_eq!(decide_page_refusal(&error, PageCursorOrigin::KeptNextPage, FullListingAllowance::Unused), AfterPageRefusal::BeginFullListing(CursorRefusal::KeptPageRefused), "{error:?}");
    }
}

/// The walk of a whole Google Drive goes on from the page it kept after a 403.
#[test]
fn a_kept_next_page_that_is_forbidden_is_kept() {
    for error in [CloudError::Forbidden, CloudError::Unsupported] {
        assert_eq!(decide_page_refusal(&error, PageCursorOrigin::KeptNextPage, FullListingAllowance::Unused), AfterPageRefusal::FailCycle, "{error:?}");
    }
}

#[test]
fn a_refused_change_cursor_fails_the_cycle() {
    assert_eq!(decide_page_refusal(&CloudError::NotFound, PageCursorOrigin::KeptChangeCursor, FullListingAllowance::Unused), AfterPageRefusal::FailCycle);
    assert_eq!(decide_page_refusal(&failed(), PageCursorOrigin::KeptChangeCursor, FullListingAllowance::Unused), AfterPageRefusal::FailCycle);
}

#[test]
fn a_refused_cursor_of_this_cycle_fails_the_cycle() {
    assert_eq!(decide_page_refusal(&CloudError::NotFound, PageCursorOrigin::GivenInThisCycle, FullListingAllowance::Unused), AfterPageRefusal::FailCycle);
    assert_eq!(decide_page_refusal(&failed(), PageCursorOrigin::GivenInThisCycle, FullListingAllowance::Unused), AfterPageRefusal::FailCycle);
}

#[test]
fn any_other_trouble_with_the_cloud_fails_the_cycle() {
    for origin in ORIGINS {
        assert_eq!(decide_page_refusal(&CloudError::SignedOut, origin, FullListingAllowance::Unused), AfterPageRefusal::FailCycle);
        assert_eq!(decide_page_refusal(&transient(), origin, FullListingAllowance::Unused), AfterPageRefusal::FailCycle);
        assert_eq!(decide_page_refusal(&CloudError::Throttled { retry_after: None }, origin, FullListingAllowance::Unused), AfterPageRefusal::FailCycle);
    }
}

#[test]
fn a_second_refusal_in_one_cycle_begins_no_second_full_listing() {
    for origin in ORIGINS {
        assert_eq!(decide_page_refusal(&CloudError::ChangeFeedExpired, origin, FullListingAllowance::Used), AfterPageRefusal::FailCycle);
    }
    assert_eq!(decide_page_refusal(&CloudError::NotFound, PageCursorOrigin::KeptNextPage, FullListingAllowance::Used), AfterPageRefusal::FailCycle);
    assert_eq!(decide_page_refusal(&failed(), PageCursorOrigin::KeptNextPage, FullListingAllowance::Used), AfterPageRefusal::FailCycle);
}
