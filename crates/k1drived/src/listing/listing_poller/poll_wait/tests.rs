use std::time::Duration;

use super::*;
use crate::conditions::running::Hold;

const INTERVAL: Duration = Duration::from_secs(60);
const LIVE_INTERVAL: Duration = Duration::from_secs(300);
const RETRY: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(15)];
const SHARED_FOLDER_INTERVAL: Duration = Duration::from_secs(600);

fn schedule() -> Schedule {
    Schedule { interval: INTERVAL, retry: RETRY.to_vec(), live_interval: LIVE_INTERVAL, live: None, shared_folder_interval: SHARED_FOLDER_INTERVAL }
}

#[test]
fn a_shared_folders_next_cycle_is_due_after_its_interval_or_by_the_retry_schedule() {
    assert_eq!(decide_shared_folder_wait(&schedule(), SharedFolderCycleEnd::Ended), Some(SHARED_FOLDER_INTERVAL));
    assert_eq!(decide_shared_folder_wait(&schedule(), SharedFolderCycleEnd::Failed { failures_before: 0 }), Some(RETRY[0]));
    assert_eq!(decide_shared_folder_wait(&schedule(), SharedFolderCycleEnd::Failed { failures_before: 1 }), Some(RETRY[1]));
    assert_eq!(decide_shared_folder_wait(&schedule(), SharedFolderCycleEnd::Failed { failures_before: 2 }), Some(SHARED_FOLDER_INTERVAL));
}

#[test]
fn a_shared_folder_whose_drive_lists_no_changes_is_not_listed_again_by_the_clock() {
    assert_eq!(decide_shared_folder_wait(&schedule(), SharedFolderCycleEnd::ChangesNotListed), None);
}

#[test]
fn after_a_cycle_that_ended_the_next_is_due_after_the_interval() {
    assert_eq!(decide_cycle_wait(&schedule(), LastCycle::Ended, PushChannelState::Down), INTERVAL);
}

#[test]
fn while_the_push_channel_is_up_the_next_cycle_is_due_after_the_live_interval() {
    assert_eq!(decide_cycle_wait(&schedule(), LastCycle::Ended, PushChannelState::Up), LIVE_INTERVAL);
}

#[test]
fn after_a_failure_the_next_cycle_is_due_by_the_retry_schedule() {
    assert_eq!(decide_cycle_wait(&schedule(), LastCycle::Failed { failures_before: 0 }, PushChannelState::Down), RETRY[0]);
    assert_eq!(decide_cycle_wait(&schedule(), LastCycle::Failed { failures_before: 1 }, PushChannelState::Down), RETRY[1]);
}

#[test]
fn beyond_the_retry_schedule_a_failed_cycle_is_tried_again_after_the_interval() {
    assert_eq!(decide_cycle_wait(&schedule(), LastCycle::Failed { failures_before: 2 }, PushChannelState::Down), INTERVAL);
    assert_eq!(decide_cycle_wait(&schedule(), LastCycle::Failed { failures_before: 9 }, PushChannelState::Up), INTERVAL);
    let no_retries = Schedule { retry: Vec::new(), ..schedule() };
    assert_eq!(decide_cycle_wait(&no_retries, LastCycle::Failed { failures_before: 0 }, PushChannelState::Down), INTERVAL);
}

#[test]
fn a_failed_cycle_is_tried_again_by_the_retry_schedule_whatever_the_push_channel() {
    assert_eq!(decide_cycle_wait(&schedule(), LastCycle::Failed { failures_before: 0 }, PushChannelState::Up), RETRY[0]);
}

#[test]
fn a_timed_pause_is_waited_for_until_its_end_and_no_less_than_a_second() {
    assert_eq!(decide_pause_wait(Stop::Paused(1_500), 1_000), PauseWait::UntilClock(1_500));
    // Its time has passed, or is this very second: looked at again in a second.
    assert_eq!(decide_pause_wait(Stop::Paused(900), 1_000), PauseWait::UntilClock(1_001));
    assert_eq!(decide_pause_wait(Stop::Paused(1_000), 1_000), PauseWait::UntilClock(1_001));
}

#[test]
fn a_pause_with_no_end_and_a_hold_are_not_waited_for_by_the_clock() {
    assert_eq!(decide_pause_wait(Stop::Paused(0), 1_000), PauseWait::NotByClock);
    assert_eq!(decide_pause_wait(Stop::Held(Hold::Metered), 1_000), PauseWait::NotByClock);
}

#[test]
fn a_drive_that_offers_no_push_channel_is_polled_alone() {
    let live = Timing::default();
    assert!(decide_live_timing(Some(&live), PushChannelOffer::Offered).is_some());
    assert!(decide_live_timing(Some(&live), PushChannelOffer::NotOffered).is_none());
    assert!(decide_live_timing(None, PushChannelOffer::Offered).is_none(), "a schedule that runs none");
}
