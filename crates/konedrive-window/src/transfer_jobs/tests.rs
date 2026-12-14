use konedrive_dbus::TransferOutcome;

use super::*;

fn row(id: u64, path: &str, done: u64, total: u64) -> Transfer {
    Transfer { id, path: path.into(), done, total }
}

fn starts(commands: &[JobCommand]) -> Vec<String> {
    commands
        .iter()
        .filter_map(|command| match command {
            JobCommand::Start { value, .. } => Some(value.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_transfer_becomes_a_job_after_two_seconds_and_ends_as_done() {
    let mut jobs = TransferJobs::new(Direction::Download);
    let mut ids = JobIds::default();
    let start = Instant::now();
    assert!(jobs.reconcile(&[row(4, "/o/a.iso", 0, 100)], "", &mut ids, start).is_empty());
    assert!(jobs.tick("", &mut ids, start + Duration::from_secs(1)).is_empty());
    let shown = jobs.tick("", &mut ids, start + PROMOTE_AFTER);
    assert_eq!(
        shown,
        [
            JobCommand::Start { id: 1, title: "Downloading from OneDrive".into(), label: "File".into(), value: "a.iso".into() },
            JobCommand::Progress { id: 1, done: 0, total: Some(100), speed: None },
        ]
    );
    let later = start + PROMOTE_AFTER + Duration::from_secs(1);
    assert_eq!(
        jobs.reconcile(&[row(4, "/o/a.iso", 50, 100)], "", &mut ids, later),
        [JobCommand::Progress { id: 1, done: 50, total: Some(100), speed: Some(50) }]
    );
    // Gone from the list: it waits for its end, however long, and ends as the end says.
    assert!(jobs.reconcile(&[], "", &mut ids, later).is_empty());
    assert!(jobs.tick("", &mut ids, later + Duration::from_secs(60)).is_empty());
    assert_eq!(jobs.end(4, TransferOutcome::Done, "", "", &mut ids, later), [JobCommand::Finish { id: 1, error: None }]);
    assert!(jobs.end(4, TransferOutcome::Done, "", "", &mut ids, later).is_empty(), "once");
}

#[test]
fn a_short_transfer_shows_nothing_and_a_failure_ends_its_job_with_why() {
    let mut jobs = TransferJobs::new(Direction::Upload);
    let mut ids = JobIds::default();
    let start = Instant::now();
    jobs.reconcile(&[row(1, "/o/short", 0, 1)], "Work", &mut ids, start);
    assert!(jobs.end(1, TransferOutcome::Failed, "The name is not allowed.", "Work", &mut ids, start).is_empty(), "never shown");
    assert!(jobs.reconcile(&[], "Work", &mut ids, start + Duration::from_secs(1)).is_empty());
    jobs.reconcile(&[row(2, "/o/long", 0, 0)], "Work", &mut ids, start);
    let shown = jobs.tick("Work", &mut ids, start + PROMOTE_AFTER);
    assert!(matches!(&shown[0], JobCommand::Start { title, .. } if title == "Uploading to OneDrive — Work"));
    assert!(matches!(shown[1], JobCommand::Progress { total: None, .. }));
    let ended = jobs.end(2, TransferOutcome::Failed, "The name is not allowed.", "Work", &mut ids, start + PROMOTE_AFTER);
    assert_eq!(ended, [JobCommand::Finish { id: 1, error: Some("The name is not allowed.".into()) }]);
}

/// Stopped, or to be tried again: the job goes without a word, and a try again is a new job.
#[test]
fn a_transfer_that_stops_or_is_tried_again_goes_without_a_word() {
    let mut jobs = TransferJobs::new(Direction::Download);
    let mut ids = JobIds::default();
    let start = Instant::now();
    jobs.reconcile(&[row(1, "/o/a.iso", 10, 100), row(2, "/o/b.iso", 10, 100)], "", &mut ids, start);
    jobs.tick("", &mut ids, start + PROMOTE_AFTER);
    assert_eq!(jobs.end(1, TransferOutcome::Retry, "network", "", &mut ids, start + PROMOTE_AFTER), [JobCommand::Kill { id: 1 }]);
    assert_eq!(jobs.end(2, TransferOutcome::Stopped, "stopped", "", &mut ids, start + PROMOTE_AFTER), [JobCommand::Kill { id: 2 }]);

    let again = start + PROMOTE_AFTER + Duration::from_secs(5);
    jobs.reconcile(&[row(3, "/o/a.iso", 0, 100)], "", &mut ids, again);
    assert_eq!(starts(&jobs.tick("", &mut ids, again + PROMOTE_AFTER)), ["a.iso"], "the next try, a job of its own");
}

/// The end is sent at once, the list a moment later: a transfer that ended is not taken
/// from a list that still has it, nor from one read before the end that comes after a list
/// without it.
#[test]
fn an_end_that_comes_before_the_list_drops_the_transfer_ends_its_job_once() {
    let mut jobs = TransferJobs::new(Direction::Download);
    let mut ids = JobIds::default();
    let start = Instant::now();
    let listed = [row(7, "/o/big.iso", 1000, 5000)];
    jobs.reconcile(&listed, "", &mut ids, start);
    jobs.tick("", &mut ids, start + PROMOTE_AFTER);
    let ended = jobs.end(7, TransferOutcome::Failed, "This computer's disk is full.", "", &mut ids, start + PROMOTE_AFTER);
    assert_eq!(ended, [JobCommand::Finish { id: 1, error: Some("This computer's disk is full.".into()) }]);
    let later = start + PROMOTE_AFTER * 3;
    assert!(jobs.reconcile(&listed, "", &mut ids, later).is_empty(), "still listed: not a new transfer");
    assert!(jobs.tick("", &mut ids, later).is_empty());
    assert!(jobs.reconcile(&[], "", &mut ids, later).is_empty());
    assert!(jobs.end(7, TransferOutcome::Failed, "", "", &mut ids, later).is_empty());
    assert!(jobs.reconcile(&listed, "", &mut ids, later).is_empty(), "a reading from before the end, answered late");
    assert!(jobs.tick("", &mut ids, later + PROMOTE_AFTER).is_empty());

    // Ended before any list had it, then listed by one coalesced before the end: never shown.
    assert!(jobs.end(8, TransferOutcome::Done, "", "", &mut ids, later).is_empty());
    assert!(jobs.reconcile(&[], "", &mut ids, later).is_empty());
    assert!(jobs.reconcile(&[row(8, "/o/quick.txt", 1, 1)], "", &mut ids, later).is_empty());
    assert!(jobs.tick("", &mut ids, later + PROMOTE_AFTER).is_empty());
}

/// The job for the rest ends as the transfers that ended in it did: done when all were,
/// failed with why once one failed, gone without a word once one stopped or will be tried
/// again and none failed.
#[test]
fn the_job_for_the_rest_ends_as_its_transfers_did() {
    let full = "This computer's disk is full.";
    let cases = [
        ([(TransferOutcome::Done, ""), (TransferOutcome::Done, "")], JobCommand::Finish { id: 6, error: None }),
        ([(TransferOutcome::Done, ""), (TransferOutcome::Retry, "network")], JobCommand::Kill { id: 6 }),
        ([(TransferOutcome::Failed, full), (TransferOutcome::Stopped, "stopped")], JobCommand::Finish { id: 6, error: Some(full.into()) }),
        ([(TransferOutcome::Stopped, "stopped"), (TransferOutcome::Done, "")], JobCommand::Kill { id: 6 }),
    ];
    for (ends, expected) in cases {
        let mut jobs = TransferJobs::new(Direction::Download);
        let mut ids = JobIds::default();
        let start = Instant::now();
        let rows: Vec<Transfer> = (0..7).map(|index| row(index, &format!("/o/{index}"), 10, 100)).collect();
        jobs.reconcile(&rows, "", &mut ids, start);
        jobs.tick("", &mut ids, start + PROMOTE_AFTER);
        // The two last are the rest's, its job the sixth.
        let first = jobs.end(5, ends[0].0, ends[0].1, "", &mut ids, start + PROMOTE_AFTER);
        assert!(!first.iter().any(|command| matches!(command, JobCommand::Finish { .. } | JobCommand::Kill { .. })), "one is left: {first:?}");
        let last = jobs.end(6, ends[1].0, ends[1].1, "", &mut ids, start + PROMOTE_AFTER);
        assert_eq!(last, [expected], "{ends:?}");
    }
}

/// A transfer renamed while it runs keeps its job, which says the new name.
#[test]
fn a_transfer_renamed_meanwhile_keeps_its_job() {
    let mut jobs = TransferJobs::new(Direction::Upload);
    let mut ids = JobIds::default();
    let start = Instant::now();
    jobs.reconcile(&[row(1, "/o/draft.odt", 1, 10)], "", &mut ids, start);
    jobs.tick("", &mut ids, start + PROMOTE_AFTER);
    let renamed = jobs.reconcile(&[row(1, "/o/final.odt", 1, 10)], "", &mut ids, start + PROMOTE_AFTER);
    assert_eq!(renamed, [JobCommand::Describe { id: 1, label: "File".into(), value: "final.odt".into() }]);
    assert_eq!(jobs.end(1, TransferOutcome::Done, "", "", &mut ids, start + PROMOTE_AFTER), [JobCommand::Finish { id: 1, error: None }]);
}

#[test]
fn past_five_the_rest_are_one_job_and_take_a_place_that_frees() {
    let mut jobs = TransferJobs::new(Direction::Download);
    let mut ids = JobIds::default();
    let start = Instant::now();
    let rows: Vec<Transfer> = (0..7).map(|index| row(index, &format!("/o/{index}"), 10, 100)).collect();
    jobs.reconcile(&rows, "", &mut ids, start);
    let shown = jobs.tick("", &mut ids, start + PROMOTE_AFTER);
    assert_eq!(starts(&shown), ["0", "1", "2", "3", "4", "and 1 more file"]);
    assert!(shown.contains(&JobCommand::Describe { id: 6, label: String::new(), value: "and 2 more files".into() }));
    assert!(shown.contains(&JobCommand::Progress { id: 6, done: 20, total: Some(200), speed: None }));
    let failed = jobs.end(0, TransferOutcome::Failed, "gone", "", &mut ids, start + PROMOTE_AFTER);
    assert_eq!(failed[0], JobCommand::Finish { id: 1, error: Some("gone".into()) });
    assert_eq!(starts(&failed), ["5"]);
    assert!(failed.contains(&JobCommand::Describe { id: 6, label: String::new(), value: "and 1 more file".into() }));
    // One of the rest ended: the job for the rest says so.
    let rest = jobs.end(6, TransferOutcome::Done, "", "", &mut ids, start + PROMOTE_AFTER);
    assert_eq!(rest, [JobCommand::Finish { id: 6, error: None }]);
    assert_eq!(jobs.kill_all().len(), 5);
}

/// The service gone: every job, the one for the rest too, ends with an error at once.
#[test]
fn a_service_that_stops_fails_every_job_at_once() {
    let mut jobs = TransferJobs::new(Direction::Download);
    let mut ids = JobIds::default();
    let start = Instant::now();
    let rows: Vec<Transfer> = (0..6).map(|index| row(index, &format!("/o/f{index}.bin"), index * 10, 1000)).collect();
    jobs.reconcile(&rows, "", &mut ids, start);
    assert_eq!(starts(&jobs.tick("", &mut ids, start + PROMOTE_AFTER)).len(), 6);
    let failed = jobs.fail_all("the KOneDrive service stopped");
    assert_eq!(failed.len(), 6);
    assert!(failed.iter().all(|command| matches!(command, JobCommand::Finish { error: Some(why), .. } if why == "the KOneDrive service stopped")));
    assert!(jobs.fail_all("again").is_empty());
}
