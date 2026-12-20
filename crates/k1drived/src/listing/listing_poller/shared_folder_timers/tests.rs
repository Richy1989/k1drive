use std::time::Duration;

use super::*;

fn shared(id: i64) -> CloudFileSystemId {
    CloudFileSystemId::new(id)
}

fn set<const N: usize>(ids: [i64; N]) -> BTreeSet<CloudFileSystemId> {
    ids.into_iter().map(shared).collect()
}

/// The rows have `ids`, and nothing else was seen.
fn present<const N: usize>(ids: [i64; N]) -> SharedFoldersSeen {
    SharedFoldersSeen { present: set(ids), ..SharedFoldersSeen::default() }
}

fn schedule() -> Schedule {
    Schedule { shared_folder_interval: Duration::from_secs(300), retry: vec![Duration::from_secs(5)], ..Schedule::default() }
}

/// Every shared folder due at `now`, each ended as it is found; the timers of before the look.
fn end_all_due(timers: &mut SharedFolderTimers, now: Instant) -> BTreeSet<CloudFileSystemId> {
    let mut due = BTreeSet::new();
    while let Some(found) = timers.find_due(now) {
        assert!(due.insert(found), "{found} twice");
        timers.note_end(found, SharedFolderCycleEnd::Ended, &schedule(), now);
    }
    due
}

#[test]
fn a_new_shared_folder_is_due_at_once_and_then_after_its_wait() {
    let now = Instant::now();
    let mut timers = SharedFolderTimers::default();
    timers.follow(&present([2]), now);
    assert_eq!(end_all_due(&mut timers, now), set([2]));
    assert_eq!(timers.find_next_due(), Some(now + Duration::from_secs(300)));
    timers.follow(&present([2, 3]), now);
    assert_eq!(end_all_due(&mut timers, now), set([3]));
    assert_eq!(end_all_due(&mut timers, now + Duration::from_secs(300)), set([2, 3]));

    for id in [2, 3] {
        timers.note_end(shared(id), SharedFolderCycleEnd::ChangesNotListed, &schedule(), now);
    }
    assert_eq!(timers.find_next_due(), None);
}

#[test]
fn a_refresh_and_a_pointer_written_make_a_shared_folder_due() {
    let now = Instant::now();
    let mut timers = SharedFolderTimers::default();
    timers.follow(&present([2, 3, 4]), now);
    assert_eq!(end_all_due(&mut timers, now), set([2, 3, 4]));
    timers.note_end(shared(3), SharedFolderCycleEnd::Failed { failures_before: 0 }, &schedule(), now);

    timers.follow(&SharedFoldersSeen { written: set([3, 9]), ..present([2, 3, 4]) }, now);
    assert_eq!(end_all_due(&mut timers, now), set([3]), "also while it is on the retry schedule");

    timers.refresh(now);
    assert_eq!(end_all_due(&mut timers, now), set([2, 3, 4]));
}

/// Two folders of one drive whose cursors are refused time and again ask a full listing of each
/// other, and one given up is asked for again: the one that failed waits for the retry schedule, and
/// the one whose drive does not list its changes for a refresh, so the poller does not spin.
#[test]
fn a_full_listing_asked_for_is_due_at_once_unless_the_last_cycle_listed_nothing() {
    let (now, after) = (Instant::now(), Duration::from_secs);
    let mut timers = SharedFolderTimers::default();
    timers.follow(&present([2, 3]), now);
    end_all_due(&mut timers, now);
    let asked = SharedFoldersSeen { full_listing_asked: set([2, 3]), ..present([2, 3]) };
    timers.follow(&asked, now);
    assert_eq!(end_all_due(&mut timers, now), set([2, 3]));

    timers.note_end(shared(2), SharedFolderCycleEnd::Failed { failures_before: 0 }, &schedule(), now);
    timers.note_end(shared(3), SharedFolderCycleEnd::ChangesNotListed, &schedule(), now);
    timers.follow(&asked, now);
    assert_eq!((timers.find_due(now), timers.find_next_due()), (None, Some(now + after(5))));
    timers.refresh(now);
    assert_eq!(end_all_due(&mut timers, now), set([2, 3]));
}

#[test]
fn a_shared_folder_the_rows_do_not_have_is_forgotten_and_failures_count_up_to_an_end() {
    let now = Instant::now();
    let mut timers = SharedFolderTimers::default();
    timers.follow(&present([2, 3]), now);
    for failures_before in [0, 1] {
        timers.note_end(shared(3), SharedFolderCycleEnd::Failed { failures_before }, &schedule(), now);
    }
    assert_eq!(timers.count_failures(shared(3)), 2);
    assert_eq!(timers.find_next_due(), Some(now));
    timers.note_end(shared(3), SharedFolderCycleEnd::Ended, &schedule(), now);
    assert_eq!(timers.count_failures(shared(3)), 0);

    timers.follow(&present([3]), now);
    assert_eq!(end_all_due(&mut timers, now + Duration::from_secs(300)), set([3]));
    timers.note_end(shared(2), SharedFolderCycleEnd::Failed { failures_before: 0 }, &schedule(), now);
    assert_eq!(timers.count_failures(shared(2)), 0);
}

/// Nothing is due by the clock before the rows are read again, however long a shared folder is due;
/// a refresh given meanwhile is kept.
#[test]
fn rows_that_cannot_be_read_are_read_again_on_the_retry_schedule() {
    let (now, after) = (Instant::now(), Duration::from_secs);
    let mut timers = SharedFolderTimers::default();
    timers.note_rows_unread(&schedule(), now);
    assert_eq!(timers.find_next_due(), Some(now + after(5)), "also before the first look");
    timers.follow(&present([2]), now);
    assert_eq!(timers.find_next_due(), Some(now + after(5)));
    timers.note_rows_unread(&schedule(), now);
    assert_eq!(timers.find_next_due(), Some(now + after(300)), "beyond the schedule's end the interval");

    timers.note_end(shared(2), SharedFolderCycleEnd::Ended, &schedule(), now);
    timers.refresh(now + after(1));
    timers.note_rows_read();
    assert_eq!(timers.find_next_due(), Some(now + after(1)));
    timers.note_rows_unread(&schedule(), now);
    assert_eq!(timers.find_next_due(), Some(now + after(5)), "the failures are counted anew");
}
