//! The listing under way: what the store keeps of a listing from its beginning to its end,
//! of each listing root (`docs/design/shared-folders.md` §3.4) — in `meta` for the drive's
//! listing, in `shortcut_listings` for a shortcut's —, and the one place those keys are read
//! and written. A listing is begun here, goes on here from page to page, and ends here; what
//! ends a page is decided here ([`decide_page_end`]), from typed cases and with nothing read.
//!
//! **A page says which listing it is a page of.** A listing gets an id when it begins
//! ([`ListingId`]): a full one and a listing of changes alike, each begun by its own call.
//! The caller gives the id back with every page, and a page with another id than that of
//! the listing under way is refused whole: a page of a listing the store gave up for a
//! later one, or of one that ended. No page begins a listing by itself, so the pages of a
//! full listing that was not begun cannot be taken as a listing of changes.
//!
//! One listing of a root is under way at a time: one that begins gives up the one before of
//! that root, and the listings of other roots go on. While a full listing is under way its
//! root has no change cursor, so no listing of changes can be begun beside it. Listing ids
//! come from one count of the store, so a page's id names its root too, and a row's mark of
//! the full listing that saw it is one column.

use k1drive_cloud::{ChangeCursor, ChangePageEnd};
use rusqlite::{Connection, Transaction};

use super::confirmed_cloud_version::read_confirmation_count;
use crate::item_store::full_listing_request::forget_full_listing_request;
use crate::item_store::item_row::find_item;
use crate::item_store::shortcut_listings::{self, find_with, list_of_key};
use crate::item_store::{refuse, ItemStore};
use crate::listing_root::ListingRoot;
use crate::{meta, TreeError};

impl ItemStore<'_> {
    /// A full listing begins: from now until a page that is
    /// [`UpToDate`](ChangePageEnd::UpToDate) ends it, what the pages say is all the cloud
    /// has. The listing, with the id its pages are given with and the count of
    /// confirmations it begins at, which the caller gives with its first pages. A listing
    /// that was under way is given up for this one, with the cursor of its next page: a page
    /// of it that comes later is refused. The change cursor is forgotten in the same
    /// transaction: while a full listing is under way the store has none.
    pub fn begin_full_listing(&mut self, root: ListingRoot) -> Result<ListingUnderWay, TreeError> {
        self.write(|tx| ListingUnderWay::begin(tx, root, ListingKind::Full))
    }

    /// A listing of changes begins: what is asked from the change cursor the store has. The
    /// listing, with the id its pages are given with and the count of confirmations it
    /// begins at. A listing of changes that was under way is given up for this one, with
    /// the cursor of its next page: what was stopped is asked again from the change cursor.
    /// Refused when the store has no change cursor, as it has none before the first full
    /// listing ended and while one is under way: a full listing is begun then.
    pub fn begin_delta_listing(&mut self, root: ListingRoot) -> Result<ListingUnderWay, TreeError> {
        self.write(|tx| ListingUnderWay::begin(tx, root, ListingKind::Delta))
    }

    /// The listing the store was given the beginning of and not the end, each until a page
    /// that is [`UpToDate`](ChangePageEnd::UpToDate) leaves nothing to read again. `None`
    /// when none is under way. While one is, the rows may say the cloud does not have an
    /// item, or has it where the folder cannot show it, that a page still to come says
    /// otherwise of. A listing that was stopped goes on with the id found here only from
    /// the next page's cursor the store kept of it: an id names one enumeration of the cloud, so a
    /// full listing asked from the start is begun anew, with a new id.
    pub fn find_listing_under_way(&self, root: ListingRoot) -> Result<Option<ListingUnderWay>, TreeError> {
        ListingUnderWay::find(&self.store.conn, root)
    }
}

/// The roots whose listing is under way: the drive's and the shortcuts'.
pub(in crate::item_store) fn list_roots_under_way(conn: &Connection) -> Result<Vec<ListingRoot>, TreeError> {
    let mut roots: Vec<ListingRoot> = list_of_key(conn, meta::LISTING_UNDER_WAY)?.into_iter().map(|(shortcut, _)| ListingRoot::Shortcut(shortcut)).collect();
    if meta::get(conn, meta::LISTING_UNDER_WAY)?.is_some() {
        roots.insert(0, ListingRoot::Drive);
    }
    Ok(roots)
}

/// The change cursor of `root`'s listing, where its next listing of changes is asked from.
pub(crate) fn find_change_cursor(conn: &Connection, root: ListingRoot) -> Result<Option<ChangeCursor>, TreeError> {
    Ok(shortcut_listings::get(conn, root, meta::CHANGE_CURSOR)?.map(ChangeCursor::new))
}

/// What tells one listing from another: the number the store gave it when it began, which
/// no other listing of the store has. Given back with every page of the listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ListingId(u64);

impl ListingId {
    /// The number, as a full listing marks the rows it sees with.
    pub(crate) fn as_u64(self) -> u64 {
        self.0
    }
}

impl std::fmt::Display for ListingId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Whether a listing says all the cloud has, or what changed since a change cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListingKind {
    /// All the cloud has: begun with [`ItemStore::begin_full_listing`]. What it does not see
    /// is gone.
    Full,
    /// What changed since the change cursor the store had: begun with
    /// [`ItemStore::begin_delta_listing`].
    Delta,
}

/// A listing the store was given the beginning of and not the end
/// ([`ItemStore::find_listing_under_way`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingUnderWay {
    /// Where it reads from.
    pub root: ListingRoot,
    /// What its pages are given with.
    pub id: ListingId,
    pub kind: ListingKind,
    /// The count of confirmations the listing began at.
    pub began_at_count: u64,
    /// The cursor its next page is asked from, as the last page that left nothing to read
    /// again gave it; `None` before the first such page.
    pub next_page: Option<ChangeCursor>,
}

/// What becomes of the cursor that followed a page, and of the listing, once the page's
/// changes are written ([`decide_page_end`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum PageEnd {
    /// Something is left to be read again: no cursor is written and the listing has not
    /// ended. It goes on from the cursor the store had.
    CursorNotWritten,
    /// The listing goes on: the cursor of its next page is written.
    NextPageWritten,
    /// The last page of a full listing left nothing to read again: the listing takes what
    /// it did not see, and what ends the page is decided again from what that left.
    FullListingSweeps,
    /// The listing ends: its change cursor is written, and nothing is under way.
    ListingEnds,
}

/// How far the writing of a page got when its end is decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum PageProgress {
    /// The page's changes are written.
    Changes,
    /// And a full listing took what it did not see.
    ChangesAndSweep,
}

/// Whether a call leaves an item to be read again from the cloud.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum LeftToReadAgain {
    Nothing,
    Something,
}

/// What ends a page of a listing of `kind` that was followed by `page_end`. The first that
/// holds: while something is left to be read again no cursor is written, whatever the
/// cursor; the cursor of a next page is written; a full listing's last page sweeps before
/// it ends; a listing ends.
pub(super) fn decide_page_end(kind: ListingKind, page_end: &ChangePageEnd, written: PageProgress, left: LeftToReadAgain) -> PageEnd {
    match (left, page_end, kind, written) {
        (LeftToReadAgain::Something, _, _, _) => PageEnd::CursorNotWritten,
        (LeftToReadAgain::Nothing, ChangePageEnd::NextPage(_), _, _) => PageEnd::NextPageWritten,
        (LeftToReadAgain::Nothing, ChangePageEnd::UpToDate(_), ListingKind::Full, PageProgress::Changes) => PageEnd::FullListingSweeps,
        (LeftToReadAgain::Nothing, ChangePageEnd::UpToDate(_), ListingKind::Full, PageProgress::ChangesAndSweep) => PageEnd::ListingEnds,
        (LeftToReadAgain::Nothing, ChangePageEnd::UpToDate(_), ListingKind::Delta, _) => PageEnd::ListingEnds,
    }
}

/// A count the store keeps one of; 0 before it was first raised.
fn read_count(conn: &Connection, root: ListingRoot, key: &str) -> Result<u64, TreeError> {
    Ok(shortcut_listings::get(conn, root, key)?.and_then(|count| count.parse().ok()).unwrap_or(0))
}

impl ListingUnderWay {
    /// [`ItemStore::find_listing_under_way`]: a listing of `root` is under way while the store
    /// keeps its id.
    pub(in crate::item_store) fn find(conn: &Connection, root: ListingRoot) -> Result<Option<Self>, TreeError> {
        let get = |key: &str| shortcut_listings::get(conn, root, key);
        let Some(id) = get(meta::LISTING_UNDER_WAY)?.and_then(|id| id.parse().ok()) else { return Ok(None) };
        let kind = if get(meta::FULL_LISTING_UNDER_WAY)?.is_some() { ListingKind::Full } else { ListingKind::Delta };
        Ok(Some(Self { root, id: ListingId(id), kind, began_at_count: read_count(conn, root, meta::LISTING_BEGAN_AT_COUNT)?, next_page: get(meta::LISTING_NEXT_PAGE)?.map(ChangeCursor::new) }))
    }

    /// A listing of `root` and of `kind` begins, at the count of confirmations the store has
    /// reached, with the next id; the one of that root that was under way is given up. A full
    /// listing forgets the root's change cursor, and takes away the request for one
    /// (`full_listing_request`). Refused, with nothing written, for a listing of changes of a
    /// root that has no change cursor, and for a shortcut's root that is no shortcut's row.
    pub(super) fn begin(tx: &Transaction<'_>, root: ListingRoot, kind: ListingKind) -> Result<Self, TreeError> {
        if let ListingRoot::Shortcut(shortcut) = root {
            if find_item(tx, shortcut)?.and_then(|row| row.shortcut_target).is_none() {
                return Err(refuse(format!("item {shortcut} is no shortcut: no listing of its target begins")));
            }
        }
        match kind {
            ListingKind::Full => {
                shortcut_listings::set(tx, root, meta::CHANGE_CURSOR, None)?;
                // What was asked for begins.
                forget_full_listing_request(tx, root)?;
            }
            ListingKind::Delta if find_change_cursor(tx, root)?.is_none() => {
                return Err(refuse("the store has no change cursor to ask a listing of changes from: a full listing is begun".to_owned()));
            }
            ListingKind::Delta => {}
        }
        let listing = Self { root, id: ListingId(read_count(tx, ListingRoot::Drive, meta::LISTING_COUNT)? + 1), kind, began_at_count: read_confirmation_count(tx)?, next_page: None };
        let set = |key: &str, value: Option<&str>| shortcut_listings::set(tx, root, key, value);
        meta::set(tx, meta::LISTING_COUNT, Some(&listing.id.to_string()))?;
        set(meta::LISTING_UNDER_WAY, Some(&listing.id.to_string()))?;
        set(meta::FULL_LISTING_UNDER_WAY, (kind == ListingKind::Full).then_some("1"))?;
        set(meta::LISTING_BEGAN_AT_COUNT, Some(&listing.began_at_count.to_string()))?;
        set(meta::LISTING_NEXT_PAGE, None)?;
        Ok(listing)
    }

    /// The listing under way, for a page that says it is a page of `listing` and that its
    /// fetch began at the count `fetch_began_at_count`: of the drive's root or of the shortcut
    /// that keeps the id. Refused when the page is not that listing's: no root has it under
    /// way — it ended, or its root gave it up for another; the fetch is said to have begun
    /// at a count the store has not reached, or before the listing began.
    pub(super) fn find_of_page(conn: &Connection, listing: ListingId, fetch_began_at_count: u64) -> Result<Self, TreeError> {
        let id = listing.to_string();
        let root = match meta::get(conn, meta::LISTING_UNDER_WAY)? {
            Some(under_way) if under_way == id => Some(ListingRoot::Drive),
            _ => find_with(conn, meta::LISTING_UNDER_WAY, &id)?.map(ListingRoot::Shortcut),
        };
        let Some(under_way) = root.map(|root| Self::find(conn, root)).transpose()?.flatten() else {
            return Err(refuse(format!("the page is of the listing {listing}, which no root has under way: it ended, or the store gave it up for another")));
        };
        if fetch_began_at_count > read_confirmation_count(conn)? {
            return Err(refuse(format!("a fetch cannot have begun at the count {fetch_began_at_count}: the store has not counted so many confirmations")));
        }
        if fetch_began_at_count < under_way.began_at_count {
            return Err(refuse(format!("the page was fetched at the count {fetch_began_at_count}, before its listing began ({})", under_way.began_at_count)));
        }
        Ok(under_way)
    }

    /// The id a full listing marks the rows it sees with; `None` for a listing of changes,
    /// which marks none.
    pub(super) fn full_listing(&self) -> Option<ListingId> {
        (self.kind == ListingKind::Full).then_some(self.id)
    }

    /// The count after which a row that is a binding and nothing else was stamped to be
    /// left at this end of a page: at a listing's end the count it began at, as every page
    /// of it passed the rows of the removals confirmed before — and no later than the count
    /// any other root's listing under way began at, whose pages may be older than such a
    /// removal; while it goes on 0, so that only a row that was never stamped goes.
    pub(super) fn binding_alone_left_after_count(&self, conn: &Connection, end: PageEnd) -> Result<u64, TreeError> {
        if end != PageEnd::ListingEnds {
            return Ok(0);
        }
        let mut count = self.began_at_count;
        for root in list_roots_under_way(conn)? {
            if root != self.root {
                count = count.min(read_count(conn, root, meta::LISTING_BEGAN_AT_COUNT)?);
            }
        }
        Ok(count)
    }

    /// Writes what `end` says becomes of `page_end` and of the listing: nothing; the
    /// cursor of its next page; or the change cursor, with which nothing is under way any
    /// more.
    pub(super) fn write_page_end(&self, tx: &Transaction<'_>, end: PageEnd, page_end: &ChangePageEnd) -> Result<(), TreeError> {
        let (ChangePageEnd::NextPage(cursor) | ChangePageEnd::UpToDate(cursor)) = page_end;
        let set = |key: &str, value: Option<&str>| shortcut_listings::set(tx, self.root, key, value);
        match end {
            PageEnd::CursorNotWritten | PageEnd::FullListingSweeps => {}
            PageEnd::NextPageWritten => set(meta::LISTING_NEXT_PAGE, Some(cursor.as_str()))?,
            PageEnd::ListingEnds => {
                set(meta::CHANGE_CURSOR, Some(cursor.as_str()))?;
                for key in [meta::LISTING_UNDER_WAY, meta::FULL_LISTING_UNDER_WAY, meta::LISTING_BEGAN_AT_COUNT, meta::LISTING_NEXT_PAGE] {
                    set(key, None)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
