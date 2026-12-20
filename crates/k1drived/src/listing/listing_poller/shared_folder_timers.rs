//! When the listing of each folder shared with the account is due
//! (`docs/design/shared-folders.md` §3.4): at once for one the rows did not have at the last look,
//! at a refresh and at the sync's start, for one whose shortcut the account's listing wrote (Graph
//! writes the pointer for some changes inside), and for one a full listing was asked for of, unless
//! its last cycle failed or its drive did not list its changes; then by
//! [`decide_shared_folder_wait`](crate::listing::listing_poller::poll_wait::decide_shared_folder_wait)
//! after each cycle. None waits for another: one whose listing stopped between two pages goes on
//! from its next page at its own next cycle.
//!
//! **Rows that cannot be read** are read again on the retry schedule, as a cycle that failed is run
//! again, and nothing is due by the clock before that.
//!
//! **State owned:** per shared folder, when its next cycle is due and its failures in a row; and
//! when the rows are read again after they could not be, with those failures in a row: the poller's
//! task's alone, in memory. A folder the rows do not have any more is forgotten at the next look.
//!
//! **Tested without the rest:**
// test: a_new_shared_folder_is_due_at_once_and_then_after_its_wait
// test: a_refresh_and_a_pointer_written_make_a_shared_folder_due
// test: a_full_listing_asked_for_is_due_at_once_unless_the_last_cycle_listed_nothing
// test: a_shared_folder_the_rows_do_not_have_is_forgotten_and_failures_count_up_to_an_end
// test: rows_that_cannot_be_read_are_read_again_on_the_retry_schedule

use std::collections::{BTreeMap, BTreeSet};

use k1drive_tree::CloudFileSystemId;
use tokio::time::Instant;

use super::poll_wait::{decide_shared_folder_wait, SharedFolderCycleEnd};
use super::Schedule;

/// One shared folder's timer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Timer {
    /// `None`: not by the clock.
    due: Option<Instant>,
    failures: usize,
}

/// What the rows and the account's listing say of the shared folders at one look.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct SharedFoldersSeen {
    /// Those the rows have.
    pub(super) present: BTreeSet<CloudFileSystemId>,
    /// Those whose shortcut the account's listing wrote since the last look.
    pub(super) written: BTreeSet<CloudFileSystemId>,
    /// Those a full listing was asked for of and has not begun
    /// (`ItemReader::list_full_listings_requested`).
    pub(super) full_listing_asked: BTreeSet<CloudFileSystemId>,
}

/// The timers of the folders shared with the account.
#[derive(Debug, Default)]
pub(super) struct SharedFolderTimers {
    timers: BTreeMap<CloudFileSystemId, Timer>,
    /// When the rows are read again, after they could not be; `None` when they were read last.
    read_again_at: Option<Instant>,
    /// How many times in a row the rows could not be read.
    read_failures: usize,
}

impl SharedFolderTimers {
    /// Every shared folder is due at `now`: a refresh, and the task's start.
    pub(super) fn refresh(&mut self, now: Instant) {
        self.timers.values_mut().for_each(|timer| timer.due = Some(now));
    }

    /// The rows could not be read at `now`: they are read again after the wait of a cycle that
    /// failed ([`decide_shared_folder_wait`]).
    pub(super) fn note_rows_unread(&mut self, schedule: &Schedule, now: Instant) {
        let wait = decide_shared_folder_wait(schedule, SharedFolderCycleEnd::Failed { failures_before: self.read_failures });
        self.read_again_at = wait.map(|wait| now + wait);
        self.read_failures += 1;
    }

    /// The rows were read, to the end of a round.
    pub(super) fn note_rows_read(&mut self) {
        (self.read_again_at, self.read_failures) = (None, 0);
    }

    /// Follows what was seen at `now`: a new folder is due at once, and so is one whose shortcut
    /// was written and one a full listing was asked for of. The last not while its last cycle
    /// failed: it is on the retry schedule, so that two folders whose cursors are refused time and
    /// again do not ask each other without a wait; nor while it is not listed by the clock, as its
    /// drive does not list its changes: a full listing given up for that is asked for again by the
    /// store. One the rows do not have is forgotten.
    pub(super) fn follow(&mut self, seen: &SharedFoldersSeen, now: Instant) {
        self.timers.retain(|shared, _| seen.present.contains(shared));
        for shared in &seen.present {
            let timer = self.timers.entry(*shared).or_insert(Timer { due: Some(now), failures: 0 });
            if seen.written.contains(shared) || (seen.full_listing_asked.contains(shared) && timer.failures == 0 && timer.due.is_some()) {
                timer.due = Some(timer.due.map_or(now, |due| due.min(now)));
            }
        }
    }

    /// The first of the shared folders, by their ids, whose cycle is due at `now`.
    pub(super) fn find_due(&self, now: Instant) -> Option<CloudFileSystemId> {
        self.timers.iter().find(|(_, timer)| timer.due.is_some_and(|due| due <= now)).map(|(&shared, _)| shared)
    }

    /// How many cycles of `shared` failed in a row before the one that just ended.
    pub(super) fn count_failures(&self, shared: CloudFileSystemId) -> usize {
        self.timers.get(&shared).map_or(0, |timer| timer.failures)
    }

    /// A cycle of `shared` ended as `end` at `now`: its next is due by
    /// [`decide_shared_folder_wait`].
    pub(super) fn note_end(&mut self, shared: CloudFileSystemId, end: SharedFolderCycleEnd, schedule: &Schedule, now: Instant) {
        let Some(timer) = self.timers.get_mut(&shared) else { return };
        timer.failures = match end {
            SharedFolderCycleEnd::Ended => 0,
            SharedFolderCycleEnd::Failed { failures_before } => failures_before + 1,
            SharedFolderCycleEnd::ChangesNotListed => timer.failures,
        };
        timer.due = decide_shared_folder_wait(schedule, end).map(|wait| now + wait);
    }

    /// When the next round is due: when the rows are read again, if they could not be; else the
    /// first next cycle. `None` when none is by the clock.
    pub(super) fn find_next_due(&self) -> Option<Instant> {
        self.read_again_at.or_else(|| self.timers.values().filter_map(|timer| timer.due).min())
    }
}

#[cfg(test)]
mod tests;
