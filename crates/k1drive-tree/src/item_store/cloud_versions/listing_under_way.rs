//! The listing under way: what the store keeps of a listing from its beginning to its end,
//! of each cloud file system (`docs/design/shared-folders.md` §3.4), and where the next listing
//! of changes is read from.
//!
//! **State owned:** of a row of `cloud_file_systems`, `change_cursor`, `listing_id`,
//! `is_listing_full`, `listing_began_at_count` and `listing_next_page`, and in `meta` the count
//! the ids come from: read and written here alone. A listing is begun here, goes on here from page
//! to page, and ends here or is given up; what ends a page is decided here ([`decide_page_end`]),
//! from typed cases and with nothing read.
//!
//! **A page says which listing it is a page of.** A listing gets an id when it begins
//! ([`ListingId`]): a full one and a listing of changes alike, each begun by its own call.
//! The caller gives the id back with every page, and a page with another id than that of
//! the listing under way is refused whole: a page of a listing the store gave up for a
//! later one, or of one that ended. No page begins a listing by itself, so the pages of a
//! full listing that was not begun cannot be taken as a listing of changes.
//!
//! One listing of a file system is under way at a time: one that begins gives up the one before,
//! and the listings of the others go on. No listing of changes begins beside a full one under way: it
//! would give it up. The change cursor stays until a listing that ends writes the next, so a file
//! system with none is one that no listing read to its end yet. Listing ids come from one count
//! of the store, so a page's id names its file system too, and a row's mark of the full listing
//! that saw it is one column.

use k1drive_cloud::{ChangeCursor, ChangePageEnd};
use rusqlite::{params, Connection, OptionalExtension, Transaction};

use super::confirmed_cloud_version::read_confirmation_count;
use crate::cloud_file_system::CloudFileSystemId;
use crate::item_store::full_listing_request::{ask_full_listing, forget_full_listing_request, FullListingCause};
use crate::item_store::listed_folders::forget_listed_folders;
use crate::item_store::{refuse, ItemStore};
use crate::{meta, TreeError};

impl ItemStore<'_> {
    /// A full listing begins: from now until a page that is
    /// [`UpToDate`](ChangePageEnd::UpToDate) ends it, what the pages say is all the cloud
    /// has. The listing, with the id its pages are given with and the count of
    /// confirmations it begins at, which the caller gives with its first pages. A listing
    /// that was under way is given up for this one, with the cursor of its next page: a page
    /// of it that comes later is refused. The change cursor stays, and the end of this listing
    /// writes the one that takes its place.
    pub fn begin_full_listing(&mut self, file_system: CloudFileSystemId) -> Result<ListingUnderWay, TreeError> {
        self.write(|tx| ListingUnderWay::begin(tx, file_system, ListingKind::Full))
    }

    /// [`begin_full_listing`](Self::begin_full_listing) of a file system whose cursor the cloud
    /// refused as expired (`410`). What its owner moved from one shared folder into another is named gone by neither,
    /// and both cursors are refused (`docs/design/shared-folders.md` §3.4): a full listing of every
    /// other shared folder in the drive is asked for in the same transaction, so that what this
    /// listing does not see is taken for gone only once each of them has said it does not have it.
    pub fn begin_full_listing_after_refused_cursor(&mut self, file_system: CloudFileSystemId) -> Result<ListingUnderWay, TreeError> {
        self.write(|tx| {
            ask_full_listing(tx, FullListingCause::CursorRefusedInDrive(file_system))?;
            ListingUnderWay::begin(tx, file_system, ListingKind::Full)
        })
    }

    /// A listing of changes begins: what is asked from the change cursor the store has. The
    /// listing, with the id its pages are given with and the count of confirmations it
    /// begins at. A listing of changes that was under way is given up for this one, with
    /// the cursor of its next page: what was stopped is asked again from the change cursor.
    /// Refused when the store has no change cursor, as it has none before the first full
    /// listing ended, and while a full listing is under way, which is not given up for it.
    pub fn begin_delta_listing(&mut self, file_system: CloudFileSystemId) -> Result<ListingUnderWay, TreeError> {
        self.write(|tx| ListingUnderWay::begin(tx, file_system, ListingKind::Delta))
    }

    /// The listing of `file_system` that is under way is given up, where one is: the cloud does not
    /// let the folder be read (`docs/design/shared-folders.md` §3.9), so it may never end, and
    /// nothing waits for it. The next one begins anew; after a full one, for which the file system
    /// has a change cursor still, a full one is asked for again, as a listing of changes would not say
    /// what that one was begun for.
    pub fn give_up_listing(&mut self, file_system: CloudFileSystemId) -> Result<(), TreeError> {
        self.write(|tx| {
            let is_full = ListingUnderWay::find(tx, file_system)?.is_some_and(|listing| listing.kind == ListingKind::Full);
            if is_full && find_change_cursor(tx, file_system)?.is_some() {
                ask_full_listing(tx, FullListingCause::FullListingGivenUp(file_system))?;
            }
            tx.prepare_cached(&format!("UPDATE cloud_file_systems SET {NOTHING_UNDER_WAY} WHERE cloud_file_system_id = ?1"))?.execute([file_system.as_i64()])?;
            Ok(())
        })
    }

    /// The listing the store was given the beginning of and not the end, each until a page
    /// that is [`UpToDate`](ChangePageEnd::UpToDate) leaves nothing to read again. `None`
    /// when none is under way. While one is, the rows may say the cloud does not have an
    /// item, or has it where the folder cannot show it, that a page still to come says
    /// otherwise of. A listing that was stopped goes on with the id found here only from
    /// the next page's cursor the store kept of it: an id names one enumeration of the cloud, so a
    /// full listing asked from the start is begun anew, with a new id.
    pub fn find_listing_under_way(&self, file_system: CloudFileSystemId) -> Result<Option<ListingUnderWay>, TreeError> {
        ListingUnderWay::find(&self.store.conn, file_system)
    }
}

/// The columns of a listing under way, as they are while none is.
const NOTHING_UNDER_WAY: &str = "listing_id = NULL, is_listing_full = NULL, listing_began_at_count = NULL, listing_next_page = NULL";

/// The change cursor of `file_system`, where its next listing of changes is asked from.
pub(crate) fn find_change_cursor(conn: &Connection, file_system: CloudFileSystemId) -> Result<Option<ChangeCursor>, TreeError> {
    let cursor: Option<Option<String>> = conn.prepare_cached("SELECT change_cursor FROM cloud_file_systems WHERE cloud_file_system_id = ?1")?.query_row([file_system.as_i64()], |row| row.get(0)).optional()?;
    Ok(cursor.flatten().map(ChangeCursor::new))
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
    /// What it lists.
    pub file_system: CloudFileSystemId,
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

impl ListingUnderWay {
    /// [`ItemStore::find_listing_under_way`]: a listing is under way while the store keeps its id.
    pub(in crate::item_store) fn find(conn: &Connection, file_system: CloudFileSystemId) -> Result<Option<Self>, TreeError> {
        Ok(Self::list_where(conn, "cloud_file_system_id = ?1", [file_system.as_i64()])?.pop())
    }

    /// Those of every file system.
    pub(in crate::item_store) fn list(conn: &Connection) -> Result<Vec<Self>, TreeError> {
        Self::list_where(conn, "TRUE", [])
    }

    /// Those of the file systems whose row `condition` holds for with `values`.
    fn list_where(conn: &Connection, condition: &str, values: impl rusqlite::Params) -> Result<Vec<Self>, TreeError> {
        let sql = format!("SELECT cloud_file_system_id, listing_id, is_listing_full, listing_began_at_count, listing_next_page FROM cloud_file_systems WHERE listing_id IS NOT NULL AND {condition} ORDER BY cloud_file_system_id");
        let mut statement = conn.prepare_cached(&sql)?;
        let found = statement.query_map(values, |row| {
            Ok(Self {
                file_system: CloudFileSystemId::new(row.get(0)?),
                id: ListingId(row.get::<_, i64>(1)? as u64),
                kind: if row.get(2)? { ListingKind::Full } else { ListingKind::Delta },
                began_at_count: row.get::<_, i64>(3)? as u64,
                next_page: row.get::<_, Option<String>>(4)?.map(ChangeCursor::new),
            })
        })?;
        Ok(found.collect::<Result<_, _>>()?)
    }

    /// A listing of `file_system` and of `kind` begins, at the count of confirmations the store has
    /// reached, with the next id; the one of it that was under way is given up. A full listing
    /// takes away the request for one (`full_listing_request`), and forgets which directories were
    /// listed (`listed_folders`). Refused, with nothing written, for a
    /// listing of changes of a file system that has no change cursor or whose full listing is under
    /// way, and for a file system the store does not have.
    pub(super) fn begin(tx: &Transaction<'_>, file_system: CloudFileSystemId, kind: ListingKind) -> Result<Self, TreeError> {
        let listed: u64 = meta::get(tx, meta::LISTING_COUNT)?.and_then(|count| count.parse().ok()).unwrap_or(0);
        let listing = Self { file_system, id: ListingId(listed + 1), kind, began_at_count: read_confirmation_count(tx)?, next_page: None };
        match kind {
            ListingKind::Full => {
                forget_full_listing_request(tx, file_system)?;
                forget_listed_folders(tx)?;
            }
            ListingKind::Delta if find_change_cursor(tx, file_system)?.is_none() => {
                return Err(refuse("the store has no change cursor to ask a listing of changes from: a full listing is begun".to_owned()));
            }
            ListingKind::Delta if Self::find(tx, file_system)?.is_some_and(|under_way| under_way.kind == ListingKind::Full) => {
                return Err(refuse(format!("a full listing of the cloud file system {file_system} is under way: a listing of changes is not begun in its place")));
            }
            ListingKind::Delta => {}
        }
        let sql = "UPDATE cloud_file_systems SET listing_id = ?2, is_listing_full = ?3, listing_began_at_count = ?4, listing_next_page = NULL WHERE cloud_file_system_id = ?1";
        let begun = tx.prepare_cached(sql)?.execute(params![file_system.as_i64(), listing.id.0 as i64, kind == ListingKind::Full, listing.began_at_count as i64])?;
        if begun == 0 {
            return Err(refuse(format!("the store has no cloud file system {file_system}: no listing of it begins")));
        }
        meta::set(tx, meta::LISTING_COUNT, Some(&listing.id.to_string()))?;
        Ok(listing)
    }

    /// The listing under way, for a page that says it is a page of `listing` and that its fetch
    /// began at the count `fetch_began_at_count`: of whichever file system keeps the id. Refused
    /// when the page is not that listing's: none has it under way — it ended, or was given up for
    /// another; the fetch is said to have begun at a count the store has not reached, or before
    /// the listing began.
    pub(super) fn find_of_page(conn: &Connection, listing: ListingId, fetch_began_at_count: u64) -> Result<Self, TreeError> {
        let Some(under_way) = Self::list_where(conn, "listing_id = ?1", [listing.0 as i64])?.pop() else {
            return Err(refuse(format!("the page is of the listing {listing}, which no cloud file system has under way: it ended, or the store gave it up for another")));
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
    /// any other file system's listing under way began at, whose pages may be older than such a
    /// removal; while it goes on 0, so that only a row that was never stamped goes.
    pub(super) fn binding_alone_left_after_count(&self, conn: &Connection, end: PageEnd) -> Result<u64, TreeError> {
        if end != PageEnd::ListingEnds {
            return Ok(0);
        }
        let sql = "SELECT MIN(listing_began_at_count) FROM cloud_file_systems WHERE listing_id IS NOT NULL AND cloud_file_system_id != ?1";
        let of_others: Option<i64> = conn.prepare_cached(sql)?.query_row([self.file_system.as_i64()], |row| row.get(0))?;
        Ok(of_others.map_or(self.began_at_count, |count| self.began_at_count.min(count as u64)))
    }

    /// Writes what `end` says becomes of `page_end` and of the listing: nothing; the
    /// cursor of its next page; or the change cursor, with which nothing is under way any
    /// more.
    pub(super) fn write_page_end(&self, tx: &Transaction<'_>, end: PageEnd, page_end: &ChangePageEnd) -> Result<(), TreeError> {
        let (ChangePageEnd::NextPage(cursor) | ChangePageEnd::UpToDate(cursor)) = page_end;
        let set = match end {
            PageEnd::CursorNotWritten | PageEnd::FullListingSweeps => return Ok(()),
            PageEnd::NextPageWritten => "listing_next_page = ?2".to_owned(),
            PageEnd::ListingEnds => format!("change_cursor = ?2, {NOTHING_UNDER_WAY}"),
        };
        tx.prepare_cached(&format!("UPDATE cloud_file_systems SET {set} WHERE cloud_file_system_id = ?1"))?.execute(params![self.file_system.as_i64(), cursor.as_str()])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
