//! How a listing cycle begins, and what a page the cloud refuses leads to: the two
//! decisions of a cycle, as functions of what the store and the cloud said.
//!
//! **State owned:** none.
//!
//! **Tested without the rest**, a test per case:
// test: no_change_cursor_and_nothing_under_way_begins_a_full_listing
// test: a_full_listing_under_way_goes_on_from_the_next_page_the_store_kept
// test: a_full_listing_under_way_with_no_next_page_is_given_up_for_a_full_listing_begun_anew
// test: a_listing_of_changes_under_way_with_no_change_cursor_begins_a_full_listing
// test: a_change_cursor_begins_a_listing_of_changes_whatever_listing_of_changes_was_under_way
// test: a_full_listing_asked_for_wins_over_a_change_cursor_and_not_over_one_under_way
// test: an_expired_feed_begins_a_full_listing
// test: a_refused_next_page_the_store_kept_begins_a_full_listing
// test: a_kept_next_page_that_is_forbidden_is_kept
// test: a_refused_change_cursor_fails_the_cycle
// test: a_refused_cursor_of_this_cycle_fails_the_cycle
// test: a_second_refusal_in_one_cycle_begins_no_second_full_listing
// test: any_other_trouble_with_the_cloud_fails_the_cycle

use k1drive_cloud::CloudError;
use k1drive_tree::{ChangeCursor, ListingKind, ListingUnderWay};

/// How a cycle begins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ListingStart {
    /// A full listing was stopped after a page of it wrote the cursor of the next one: it
    /// goes on with its id, from that cursor (`next_page`, the store's own, carried here so
    /// that no full listing goes on without one).
    GoOnWithFullListing { listing: ListingUnderWay, next_page: ChangeCursor },
    /// A full listing begins, with an id of its own: the first one, one that was asked
    /// for, and one in place of a full listing under way that kept no next page's cursor.
    BeginFullListing,
    /// The changes since the store's change cursor. A listing of changes that was stopped
    /// is given up for it: what was stopped is asked again from the change cursor.
    BeginDeltaListing { change_cursor: ChangeCursor },
}

/// How the cycle begins, from the listing under way
/// (`ItemReader::find_listing_under_way`), the change cursor and whether a full listing was
/// asked for (`ItemReader::is_full_listing_requested`). Pure.
///
/// **One listing id names one enumeration of the cloud.** A full listing marks the rows
/// its pages name with its id, and its end takes every row that does not carry it: a mark
/// must come from the enumeration whose end sweeps. So a request from the beginning
/// (`ChangeFeedFrom::Beginning`), which is a new enumeration, is always a new listing
/// ([`ListingStart::BeginFullListing`], `ItemStore::begin_full_listing`), and the id of a
/// listing under way is used again only to ask the next page's cursor the store kept of it.
///
/// A full listing under way with a next page's cursor goes on whatever else is said, the change
/// cursor the store has from before it included. One with **no** such cursor is given up for a
/// new one. "No cursor written" is not "no page written": a first page that left an item to
/// be read again wrote its other rows, marked, and no cursor; asked again from the
/// beginning under the same id, the end would spare an item that page named and the cloud
/// removed since.
///
/// **What going on from a kept cursor relies on.** The same may be so of a later page:
/// some of its rows written and marked, its cursor not, and the page asked a second time
/// from the cursor before it. The second answer is then taken as a page of the same
/// enumeration. This rests on the service alone: that a next page's cursor asked again goes
/// on with the enumeration it was given in, so that a removal of an item a page of that
/// enumeration named is said by a later page of it or by the changes since the change
/// cursor it ends with — as for an item removed while a listing that was never stopped goes
/// on. It was not measured; a cursor the cloud refuses begins a full listing anew
/// ([`decide_page_refusal`]).
pub(crate) fn decide_listing_start(under_way: Option<&ListingUnderWay>, change_cursor: Option<&ChangeCursor>, is_full_listing_requested: bool) -> ListingStart {
    match (under_way, change_cursor) {
        (Some(listing), _) if listing.kind == ListingKind::Full => match &listing.next_page {
            Some(next_page) => ListingStart::GoOnWithFullListing { listing: listing.clone(), next_page: next_page.clone() },
            None => ListingStart::BeginFullListing,
        },
        _ if is_full_listing_requested => ListingStart::BeginFullListing,
        (_, Some(change_cursor)) => ListingStart::BeginDeltaListing { change_cursor: change_cursor.clone() },
        (_, None) => ListingStart::BeginFullListing,
    }
}

/// Where the cursor of a refused request came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PageCursorOrigin {
    /// The change cursor the store kept: where a listing of changes begins.
    KeptChangeCursor,
    /// The next page's cursor the store kept of a full listing that was stopped: where it
    /// goes on.
    KeptNextPage,
    /// A page of this cycle gave it.
    GivenInThisCycle,
}

/// Whether this cycle may still begin a full listing because the cloud refused a cursor: it
/// does so once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FullListingAllowance {
    /// No refused cursor began a full listing in this cycle.
    Unused,
    /// A refused cursor began one already.
    Used,
}

/// How the cloud refused a cursor that a full listing begins for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorRefusal {
    /// The change feed has expired (`ChangeFeedExpired`, a `410`). Of a shared folder it may be that
    /// its owner moved something between it and another one
    /// (`ItemStore::begin_full_listing_after_refused_cursor`).
    FeedExpired,
    /// The next page's cursor the store kept is not taken, and no more is said: it is this listing's
    /// alone (`ItemStore::begin_full_listing`).
    KeptPageRefused,
}

/// What a refused page leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AfterPageRefusal {
    /// A full listing begins in this cycle, which gives up the listing under way: a page of it that
    /// comes later is refused.
    BeginFullListing(CursorRefusal),
    /// The cycle fails; the next one goes on from what the store kept.
    FailCycle,
}

/// What `error` leads to. Pure: an expired feed (`ChangeFeedExpired`) begins a full listing,
/// whatever cursor it answers; so does the next page's cursor the store kept of a stopped full
/// listing that the cloud refuses for certain (`NotFound`, `Failed`). `Forbidden` says nothing of
/// the cursor: the page is kept, and the walk of a whole drive goes on from it. A change cursor
/// refused otherwise fails the cycle: the cursor is kept, and a whole drive is not listed again
/// for one refused request. A cursor this cycle was given and anything else fail the cycle too.
/// And a full listing is begun for a refused cursor once in a cycle (`allowance`): a second
/// refusal fails the cycle, and the next cycle decides anew ([`decide_listing_start`]).
pub(crate) fn decide_page_refusal(error: &CloudError, origin: PageCursorOrigin, allowance: FullListingAllowance) -> AfterPageRefusal {
    match (allowance, error, origin) {
        (FullListingAllowance::Used, _, _) => AfterPageRefusal::FailCycle,
        (FullListingAllowance::Unused, CloudError::ChangeFeedExpired, _) => AfterPageRefusal::BeginFullListing(CursorRefusal::FeedExpired),
        (FullListingAllowance::Unused, CloudError::NotFound | CloudError::Failed(_), PageCursorOrigin::KeptNextPage) => AfterPageRefusal::BeginFullListing(CursorRefusal::KeptPageRefused),
        (FullListingAllowance::Unused, _, _) => AfterPageRefusal::FailCycle,
    }
}

#[cfg(test)]
mod tests;
