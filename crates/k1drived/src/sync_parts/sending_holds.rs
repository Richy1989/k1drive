//! What holds all sending to the cloud: the state of the sending as a whole, and its ONE
//! owner.
//!
//! **State owned:** the causes that hold now: the folder's sync stopping, the sign-out, the account
//! not being allowed to write, the folder being read-only, the pause, the cloud's throttle with its
//! end, Microsoft not answering the account's requests, the first listing of this run not having
//! ended. Each is set and cleared by its own cause, through the functions here, and every change
//! wakes the plan (`WakeCause::SendingHoldChanged`); none is stored. It is here, below the plan's
//! task, because an upload reads it between two parts and must not know the task. Whether the
//! cloud is full is NOT here: that is `CloudSpace`'s, and holds content alone.
//!
//! **Answers for:** the third source of what the bus shows of what waits — paused, signed
//! out, held back by the cloud (`docs/design/writes.md` §6.1, §7) — and that no step
//! towards the cloud, and no download of a
//! pinned file, starts or goes on meanwhile. Steps towards the folder and of the rows are
//! never held by it.
//!
//! **Tested without the rest:**
// test: a_time_cloud_named_beats_one_that_was_chosen_and_the_later_of_two_stands
// test: with_no_time_named_the_wait_doubles_from_ten_seconds_to_an_hour
// test: a_step_that_went_through_ends_the_chosen_wait
// test: each_cause_is_set_and_cleared_by_itself_and_wakes_the_plan
// test: the_first_cause_in_the_order_of_the_cases_is_the_one_shown
// test: a_throttle_holds_no_download_and_a_pause_does
// test: a_read_only_folder_holds_what_is_sent_and_no_download_and_is_shown_after_the_accounts_refusal
// test: a_download_is_held_by_a_pause_that_is_not_the_hold_shown
// test: a_read_only_folder_that_still_sends_what_was_unsent_is_not_held_for_being_read_only
// test: the_hold_of_an_unreachable_microsoft_follows_the_accounts_reachability_and_asks_a_listing_at_its_start
// test: a_listing_changes_nothing_in_the_cloud_while_writes_are_refused_or_paused

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use k1drive_cloud::MAX_RETRY_AFTER;
use k1drive_cloud::reachability::Reachability;

use crate::account::state::WritesRefusal;

use crate::sync_parts::running_steps::StepClass;
use crate::sync_parts::sync_plan_wake::{SyncPlanWake, WakeCause};

/// Why nothing is sent to the cloud now; the first that holds, in this order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SendingHold {
    /// The folder's sync is stopping.
    Stopping,
    /// The account is signed out.
    SignedOut,
    /// The account may not write to the cloud: why, by the account's own rule
    /// (`account::mode::decide_writes_refusal`).
    WritesNotAllowed { reason: WritesRefusal },
    /// The folder is read-only: what is unsent stays here, not sent and not lost, and is
    /// sent when the folder is read-write again. Set by a switch to read-only
    /// (`sync_tasks::access_mode_change`), before the account gives up the token that
    /// can write. Shown as waiting because the folder is read-only, never as blocked.
    FolderReadOnly,
    /// The account's sync is paused, until a time or until resumed.
    Paused { until: Option<i64> },
    /// The cloud asked to wait, until this time.
    Throttled { until: i64 },
    /// Microsoft does not answer the account's requests
    /// (`k1drive_cloud::reachability`): nothing that can wait is tried until an answer
    /// comes. The listing, which this holds not, goes on asking on its own schedule, and
    /// is asked for a cycle when this begins (`follow_reachability`).
    Unreachable,
    /// No listing of this run of the sync has ended yet: nothing is sent on rows a
    /// stopped daemon left behind the cloud.
    FirstListingNotEnded,
}

/// Whether `hold` holds a step of `class`. Pure. Every hold holds what is sent
/// (`Content`, `Metadata`); a download is held by the stop, the sign-out, the pause and
/// an unreachable Microsoft alone; a step towards the folder or of the rows by none. Private: who asks whether a
/// step is held asks `SendingHolds::is_held` or `list_held_classes`, which ask this of
/// every hold.
fn decide_is_held(hold: Option<&SendingHold>, class: StepClass) -> bool {
    let Some(hold) = hold else { return false };
    match class {
        StepClass::Content | StepClass::Metadata => true,
        StepClass::Download => matches!(hold, SendingHold::Stopping | SendingHold::SignedOut | SendingHold::Paused { .. } | SendingHold::Unreachable),
        StepClass::Folder | StepClass::Hash | StepClass::Row => false,
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Holds {
    is_stopping: bool,
    is_signed_out: bool,
    writes_refusal: Option<WritesRefusal>,
    is_folder_read_only: bool,
    paused_until: Option<Option<i64>>,
    throttled_until: Option<i64>,
    /// Whether the end of the throttle is one chosen here: the cloud named none.
    is_throttle_end_chosen: bool,
    /// The wait chosen last when the cloud named none, doubled each time.
    chosen_wait: Option<Duration>,
    is_unreachable: bool,
    has_listing_ended: bool,
}

impl Holds {
    /// Every cause that holds at `now`, in the order of the cases.
    fn list(&self, now: i64) -> Vec<SendingHold> {
        let paused = self.paused_until.filter(|until| until.is_none_or(|until| until > now));
        let holds = [
            self.is_stopping.then_some(SendingHold::Stopping),
            self.is_signed_out.then_some(SendingHold::SignedOut),
            self.writes_refusal.clone().map(|reason| SendingHold::WritesNotAllowed { reason }),
            self.is_folder_read_only.then_some(SendingHold::FolderReadOnly),
            paused.map(|until| SendingHold::Paused { until }),
            self.find_throttle_end(now).map(|until| SendingHold::Throttled { until }),
            self.is_unreachable.then_some(SendingHold::Unreachable),
            (!self.has_listing_ended).then_some(SendingHold::FirstListingNotEnded),
        ];
        holds.into_iter().flatten().collect()
    }

    /// When the throttle ends, while it lasts at `now`.
    fn find_throttle_end(&self, now: i64) -> Option<i64> {
        self.throttled_until.filter(|until| *until > now)
    }

    /// The cloud refused a request at `now` and asked to wait `retry_after` (at most an
    /// hour), or named no time. While a wait is under way: a time the cloud named takes
    /// the place of a chosen one, even a shorter one; of two named times the later end
    /// stands; a refusal that names none adds nothing. With no wait under way a refusal
    /// that names none waits ten seconds, twice the last such wait each time, up to an
    /// hour.
    fn throttle(&mut self, retry_after: Option<Duration>, now: i64) {
        let end_under_way = self.find_throttle_end(now);
        match retry_after {
            Some(wait) => {
                let until = now + wait.min(MAX_RETRY_AFTER).as_secs().max(1) as i64;
                if self.is_throttle_end_chosen || end_under_way.is_none_or(|end| until > end) {
                    self.throttled_until = Some(until);
                }
                self.is_throttle_end_chosen = false;
            }
            None if end_under_way.is_some() => {}
            None => {
                let wait = self.chosen_wait.map_or(THROTTLE_FIRST, |last| (last * 2).min(BACKOFF_MAX));
                self.throttled_until = Some(now + wait.as_secs().max(1) as i64);
                self.is_throttle_end_chosen = true;
                self.chosen_wait = Some(wait);
            }
        }
    }
}

/// What holds one folder's sending.
pub(crate) struct SendingHolds {
    holds: std::sync::Mutex<Holds>,
    sync_plan_wake: Arc<SyncPlanWake>,
}

impl SendingHolds {
    /// Makes `change` to what holds, and wakes the plan when it changed something: after
    /// this part's lock is let go. A hold set or ended is said at `debug`. Whether it
    /// changed something.
    fn change(&self, change: impl FnOnce(&mut Holds)) -> bool {
        let is_changed = {
            let mut holds = crate::panic::lock(&self.holds);
            let before = holds.clone();
            change(&mut holds);
            let is_changed = *holds != before;
            if is_changed {
                tracing::debug!("what holds all sending changed: from {before:?} to {:?}", *holds);
            }
            is_changed
        };
        if is_changed {
            self.sync_plan_wake.wake(WakeCause::SendingHoldChanged);
        }
        is_changed
    }

    /// Nothing holds but the first listing. Made by the folder's start.
    pub fn new(sync_plan_wake: Arc<SyncPlanWake>) -> Self {
        SendingHolds { holds: std::sync::Mutex::default(), sync_plan_wake }
    }

    /// The hold that is SHOWN now, at the time `now`: the first that holds, in the order
    /// of the cases; `None` when sending may go on. A throttle or a timed pause whose end
    /// passed holds no more. For what the bus and the published plan say. Whether a step
    /// is held is not asked of it ([`is_held`](Self::is_held)): a later cause may hold a
    /// class the first does not.
    pub(crate) fn find(&self, now: i64) -> Option<SendingHold> {
        crate::panic::lock(&self.holds).list(now).into_iter().next()
    }

    /// The soonest time at which something that holds at `now` ends by itself, Unix
    /// seconds; `None` when nothing that holds does. Of every hold, not of the one shown
    /// alone: a timed pause behind a hold that ends by nothing still frees the downloads
    /// at its end. For the plan's task's timer.
    pub(crate) fn find_end(&self, now: i64) -> Option<i64> {
        let ends = crate::panic::lock(&self.holds).list(now).into_iter().filter_map(|hold| match hold {
            SendingHold::Paused { until } => until,
            SendingHold::Throttled { until } => Some(until),
            SendingHold::Stopping | SendingHold::SignedOut | SendingHold::WritesNotAllowed { .. } | SendingHold::FolderReadOnly | SendingHold::Unreachable | SendingHold::FirstListingNotEnded => None,
        });
        ends.min()
    }

    /// The account's pause began or ended. Called by `account_folder/sync_settings/pause.rs`.
    pub(crate) fn set_paused(&self, paused_until: Option<Option<i64>>) {
        self.change(|holds| holds.paused_until = paused_until);
    }

    /// A step was answered that the account is signed out; or the account signed in.
    pub(crate) fn set_signed_out(&self, is_signed_out: bool) {
        self.change(|holds| holds.is_signed_out = is_signed_out);
    }

    /// Why the account may not write to the cloud now, or none
    /// (`account_folder::folder_lifecycle::mode::decide_account_holds`, by the account's own rule
    /// `account::mode::decide_writes_refusal`: `config.toml` cannot be read or records no
    /// drive, the token reaches another drive than the recorded one, the sign-in grants no
    /// writes, the drive is not seen yet). Called by the owner's watcher of the account
    /// (`account_folder::folder_lifecycle::mode::watch_account`) whenever what that function answers
    /// changed; what stands at the start is given with the start
    /// (`StandingSendingHolds::writes_refusal`). That the folder is read-only is NOT
    /// given here: that is a hold of its own
    /// ([`set_folder_read_only`](Self::set_folder_read_only)), with another setter.
    pub(crate) fn set_writes_refusal(&self, refusal: Option<WritesRefusal>) {
        self.change(|holds| holds.writes_refusal = refusal);
    }

    /// The folder was switched to read-only, or back to read-write: the hold
    /// `SendingHold::FolderReadOnly`, shown after `WritesNotAllowed` and before `Paused`
    /// in the order of the cases; it holds what is sent and no download. Called by
    /// `sync_tasks::access_mode_change` alone — at a switch, and at a start for a folder
    /// wanted read-only — which is its one setter: the account's own refusal is
    /// `set_writes_refusal`'s, and neither clears the other.
    pub(crate) fn set_folder_read_only(&self, is_read_only: bool) {
        self.change(|holds| holds.is_folder_read_only = is_read_only);
    }

    /// The cloud throttled a step, naming `retry_after` or nothing (`docs/design/writes.md`
    /// §6.2).
    pub fn throttle(&self, retry_after: Option<Duration>, now: i64) {
        self.change(|holds| holds.throttle(retry_after, now));
    }

    /// A step towards the cloud went through: a chosen wait starts from ten seconds again.
    pub(crate) fn pass(&self) {
        // Nothing that holds changes: the plan is not woken.
        crate::panic::lock(&self.holds).chosen_wait = None;
    }

    /// The hold [`SendingHold::Unreachable`] follows `reachability`, the account's, from
    /// now on: set while Microsoft does not answer the account's requests, cleared by the
    /// first answer. When it begins, `ask_listing` is called: the listing, which nothing
    /// here holds, is what asks Microsoft again, and a listing whose next cycle is far
    /// (the push channel up) would leave everything held until then. Called by the
    /// start of the folder's sync, once the listing's poller runs; the account's
    /// reachability outlives this run, and keeps no more than a weak reference to these
    /// holds. Each change is said in the journal.
    pub(crate) fn follow_reachability(self: &Arc<Self>, reachability: &Reachability, ask_listing: impl Fn() + Send + Sync + 'static) {
        let holds = Arc::downgrade(self);
        reachability.set_observer(Arc::new(move |is_unreachable| {
            let Some(holds) = holds.upgrade() else { return };
            if !holds.change(|holds| holds.is_unreachable = is_unreachable) {
                return;
            }
            if is_unreachable {
                tracing::warn!("Microsoft does not answer the account's requests: nothing is downloaded or sent in the background until it answers");
                ask_listing();
            } else {
                tracing::info!("Microsoft answers the account's requests again");
            }
        }));
    }

    /// A listing ended. Called by the plan's task on `WakeCause::ListingEnded`.
    pub(crate) fn set_listing_ended(&self) {
        self.change(|holds| holds.has_listing_ended = true);
    }

    /// Whether a step of `class` is held now, at the time `now`: by ANY cause that holds,
    /// not by the first alone — a pause holds a download also while the hold that is
    /// shown is one that holds no download. What the plan's task and an upload between
    /// two parts ask; [`find`](Self::find) is what is shown.
    pub(crate) fn is_held(&self, class: StepClass, now: i64) -> bool {
        crate::panic::lock(&self.holds).list(now).iter().any(|hold| decide_is_held(Some(hold), class))
    }

    /// Whether a request that is no step may change something in the cloud at `now`, if only a hash the
    /// cloud keeps: not while the account is signed out, may not write, or is paused, nor of a folder
    /// that is read-only. Asked by the listing, which is held by nothing here.
    pub(crate) fn may_change_cloud(&self, now: i64) -> bool {
        let holds = crate::panic::lock(&self.holds).list(now);
        !holds.iter().any(|hold| matches!(hold, SendingHold::Stopping | SendingHold::SignedOut | SendingHold::WritesNotAllowed { .. } | SendingHold::FolderReadOnly | SendingHold::Paused { .. }))
    }

    /// Every class of step that is held at `now`, as [`is_held`](Self::is_held) answers
    /// each: read once, under one lock, for the pure choice of which steps start
    /// (`sync_plan_task::step_choice::decide_steps_to_start`).
    pub(crate) fn list_held_classes(&self, now: i64) -> BTreeSet<StepClass> {
        let holds = crate::panic::lock(&self.holds).list(now);
        let classes = [StepClass::Content, StepClass::Metadata, StepClass::Download, StepClass::Folder, StepClass::Hash, StepClass::Row];
        classes.into_iter().filter(|class| holds.iter().any(|hold| decide_is_held(Some(hold), *class))).collect()
    }

    /// The folder's sync is stopping: nothing new is started, uploads stop after their
    /// part.
    pub(crate) fn set_stopping(&self) {
        self.change(|holds| holds.is_stopping = true);
    }
}

/// Retries of a step that failed for a reason expected to pass: 1 s,
/// doubling, at most an hour (provisional). Never dropped.
pub(crate) const BACKOFF_FIRST: Duration = Duration::from_secs(1);
pub(crate) const BACKOFF_MAX: Duration = Duration::from_secs(3600);
/// Throttled without `Retry-After`: 10 s, doubling, at most an hour (provisional).
pub(crate) const THROTTLE_FIRST: Duration = Duration::from_secs(10);

#[cfg(test)]
mod tests;
