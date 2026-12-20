//! What wakes a folder's sync plan, and why.
//!
//! **State owned:** the causes given since the plan's task last took them, and the signal
//! the task sleeps on. Anyone who holds the wake may add a cause ([`SyncPlanWake::wake`]);
//! the plan's task alone takes them ([`SyncPlanWake::wait`]). It is here, below every part
//! that wakes the plan — the mount, the steps, the listing — because each of them is built
//! before the task is, and none of them knows the task.
//!
//! **Answers for:** the one wake of the plan, given by whoever
//! wrote something a plan is made from.
//!
//! **Tested without the rest:**
// test: a_cause_given_before_the_wait_is_answered_at_once
// test: causes_given_while_nobody_waits_are_answered_together_and_once
// test: a_wait_with_nothing_given_ends_when_a_cause_is_given

use std::collections::BTreeSet;

/// Why the plan is made again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum WakeCause {
    /// A write operation of the mount wrote a local version, or the last writer closed.
    LocalVersionWritten,
    /// The listing cycle wrote a page into the rows.
    ListingPageWritten,
    /// A listing ended: what waited for it can be judged.
    ListingEnded,
    /// The listing of a shared folder was given up: the cloud does not let the folder be read,
    /// and what waited for that listing waits for it no more.
    ListingGivenUp,
    /// A step finished, whatever came of it.
    StepFinished,
    /// The user answered: a pin set or taken off, or what was removed in a folder shared with
    /// the account is to be deleted or restored.
    UserAnswered,
    /// A refresh was asked for (`Folder.Refresh`): every next try is due, and what
    /// the cloud refused as not allowed is tried again.
    RefreshAsked,
    /// The quota was read: the cloud may have space again, or none.
    QuotaRead,
    /// What holds all sending changed: the pause, the sign-in, the network, the access
    /// mode, the list of ignored names.
    SendingHoldChanged,
    /// A request whose answer was never committed was settled by reading the cloud
    /// (`cloud_steps::lost_answers`): its item and the directory it was sent into are
    /// busy no more, and its answer may be written. The task makes a plan, and nothing
    /// else.
    RequestRecordSettled,
    /// The next try of what is left to clean in the cloud — a cancel, a removal of an
    /// item an upload left, the reading of a request record — is due at another time
    /// than the task's timer was set with. The task makes a plan, which sets its timer
    /// (`sync_plan_task::decide_next_wake`), and nothing else.
    NextCleaningTryChanged,
    /// A download a program asked for — a read, `Files.Hydrate` — put a pinned file on the
    /// disk (`ItemDownloader::run_download`): what is left to download is read again. The
    /// task makes a plan, and nothing else.
    ///
    /// The pinned files missing are found only when a plan is made, and a download that a
    /// program asked for ends no step. Without this, the file would stay among them, with
    /// its whole size, until something else made a plan: during a pause or a hold of the
    /// account's work, until that ends, as no step starts and no listing runs then. An open
    /// for writing wakes the plan with `LocalVersionWritten`, and a landing for the plan's
    /// own step with that step's end.
    ///
    /// A file that is not pinned changes nothing of what a plan reads or counts, and gives
    /// none: a program that reads a thousand of them makes no plan. A thousand pinned ones
    /// make no more plans than the plan's own downloads of them would: the causes given
    /// while a plan is made are taken together.
    PinnedFileLanded,
}

/// The wake of one folder's plan.
pub(crate) struct SyncPlanWake {
    given: std::sync::Mutex<BTreeSet<WakeCause>>,
    signal: tokio::sync::Notify,
}

impl SyncPlanWake {
    /// A wake nobody was given yet. Made by the folder's start before the mount, so that
    /// the mount's write operations hold it from their first job (`docs/design/sync.md`
    /// §8.4).
    pub fn new() -> Self {
        SyncPlanWake { given: std::sync::Mutex::new(BTreeSet::new()), signal: tokio::sync::Notify::new() }
    }

    /// The plan is to be made again, for `cause`. Called from any thread, async or not;
    /// never waits. Called after the row is written, never before: the task reads the
    /// rows when it wakes.
    pub(crate) fn wake(&self, cause: WakeCause) {
        crate::panic::lock(&self.given).insert(cause);
        // After the lock is let go. With nobody waiting the signal is kept for the next
        // wait, which finds the cause either way.
        self.signal.notify_one();
    }

    /// Waits until a cause is given and takes all that were. Called by the plan's task
    /// alone, in a `select` with its timer and its stop (`sync_plan_task`).
    pub(crate) async fn wait(&self) -> BTreeSet<WakeCause> {
        loop {
            let given = std::mem::take(&mut *crate::panic::lock(&self.given));
            if !given.is_empty() {
                return given;
            }
            // A signal kept from a cause that was taken already ends this at once, and the
            // next round finds nothing and waits again.
            self.signal.notified().await;
        }
    }
}

#[cfg(test)]
mod tests;
