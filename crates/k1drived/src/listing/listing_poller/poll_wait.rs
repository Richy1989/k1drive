//! How long the listing's poller waits: after a cycle, until the next one is due; and
//! while the account's work is stopped, until a timed pause ends. And whether a push
//! channel is kept beside it. The decisions of the poller's task, as functions of what the
//! schedule, the last cycle, the push channel, the drive and the account's clock said.
//!
//! **State owned:** none.
//!
//! **Tested without the rest**, a test per case:
// test: after_a_cycle_that_ended_the_next_is_due_after_the_interval
// test: while_the_push_channel_is_up_the_next_cycle_is_due_after_the_live_interval
// test: after_a_failure_the_next_cycle_is_due_by_the_retry_schedule
// test: beyond_the_retry_schedule_a_failed_cycle_is_tried_again_after_the_interval
// test: a_failed_cycle_is_tried_again_by_the_retry_schedule_whatever_the_push_channel
// test: a_timed_pause_is_waited_for_until_its_end_and_no_less_than_a_second
// test: a_pause_with_no_end_and_a_hold_are_not_waited_for_by_the_clock
// test: a_drive_that_offers_no_push_channel_is_polled_alone
// test: a_shared_folders_next_cycle_is_due_after_its_interval_or_by_the_retry_schedule
// test: a_shared_folder_whose_drive_lists_no_changes_is_not_listed_again_by_the_clock

use std::time::Duration;

use k1drive_cloud::PushChannelOffer;

use crate::conditions::running::Stop;
use crate::listing::listing_poller::Schedule;
use crate::listing::live::Timing;

/// How the last cycle ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LastCycle {
    /// Whole, or with a page of a listing the store gave up: no failure.
    Ended,
    /// It failed, after so many failures in a row before it.
    Failed { failures_before: usize },
}

/// Whether the push channel is up (`listing::live`): while it is, the cloud says when
/// something changed, and the poll is the safety net alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PushChannelState {
    Up,
    Down,
}

/// How long after the end of the last cycle the next one is due. Pure. After a failure,
/// the wait the retry schedule has for it, and beyond the schedule's end the ordinary
/// interval, whatever the channel; after a cycle that ended, the interval, or the longer
/// one while the channel is up.
pub(crate) fn decide_cycle_wait(schedule: &Schedule, last_cycle: LastCycle, channel: PushChannelState) -> Duration {
    match (last_cycle, channel) {
        (LastCycle::Failed { failures_before }, _) => schedule.retry.get(failures_before).copied().unwrap_or(schedule.interval),
        (LastCycle::Ended, PushChannelState::Up) => schedule.live_interval,
        (LastCycle::Ended, PushChannelState::Down) => schedule.interval,
    }
}

/// How a shared folder's last cycle ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SharedFolderCycleEnd {
    /// Whole, or with a page of a listing the store gave up: no failure.
    Ended,
    /// It failed, after so many failures in a row before it.
    Failed { failures_before: usize },
    /// The owner's drive does not list the shared folder's changes
    /// (`SharedFolderTrouble::ChangesNotListed`).
    ChangesNotListed,
}

/// How long after the end of a shared folder's last cycle its next one is due
/// (`docs/design/shared-folders.md` §3.4); `None`: not by the clock, only at a refresh and the
/// folder's start. Pure. After a cycle that ended, its interval; after a failure, the
/// retry schedule's wait, and beyond its end the interval; a drive that lists no
/// folder's changes answers the same until something changes, and is not asked by the clock.
pub(crate) fn decide_shared_folder_wait(schedule: &Schedule, end: SharedFolderCycleEnd) -> Option<Duration> {
    match end {
        SharedFolderCycleEnd::Ended => Some(schedule.shared_folder_interval),
        SharedFolderCycleEnd::Failed { failures_before } => Some(schedule.retry.get(failures_before).copied().unwrap_or(schedule.shared_folder_interval)),
        SharedFolderCycleEnd::ChangesNotListed => None,
    }
}

/// What a stopped poller waits for beside a refresh and the poll's interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PauseWait {
    /// A timed pause: until the account's clock reads this (unix seconds).
    UntilClock(i64),
    /// A pause until resumed, or the automatic hold: nothing the clock says ends it.
    NotByClock,
}

/// What ends the stop `stop` by the clock, which reads `now`. Pure. A timed pause ends at
/// its time, and is looked at again no sooner than in a second: a pause whose time has
/// passed by a clock that was set does not spin the task.
pub(crate) fn decide_pause_wait(stop: Stop, now: i64) -> PauseWait {
    match stop {
        Stop::Paused(until) if until > 0 => PauseWait::UntilClock(until.max(now.saturating_add(1))),
        Stop::Paused(_) | Stop::Held(_) => PauseWait::NotByClock,
    }
}

/// The live task's waits, where the schedule runs one (`live`) and the drive offers a push
/// channel (`offer`, `CloudCapabilities::push_channel`); `None` runs none, and the poll
/// alone brings changes, every `interval`. Pure.
pub(crate) fn decide_live_timing(live: Option<&Timing>, offer: PushChannelOffer) -> Option<Timing> {
    match offer {
        PushChannelOffer::Offered => live.cloned(),
        PushChannelOffer::NotOffered => None,
    }
}

#[cfg(test)]
mod tests;
