use k1drive_tree::{DriveId, CloudItemId};

use super::*;

fn item(number: i64) -> LocalItemId {
    LocalItemId::new(number)
}

fn step(class: StepClass, number: i64, other_items: &[i64]) -> RunningStep {
    RunningStep { id: 0, class, item: item(number), other_items: other_items.iter().copied().map(item).collect(), destination: None, sent: 0, total: 0 }
}

fn directory(id: &str) -> CloudItemReference {
    CloudItemReference { drive_id: DriveId::new("drive").unwrap(), item_id: CloudItemId::new(id) }
}

fn items(numbers: &[i64]) -> BTreeSet<LocalItemId> {
    numbers.iter().copied().map(item).collect()
}

#[test]
fn every_row_a_step_carries_has_a_running_step_until_it_ends() {
    let running_steps = RunningSteps::new();
    assert!(running_steps.list_items().is_empty() && running_steps.list_steps().is_empty());
    // A directory's removal carries the rows below it.
    assert!(running_steps.begin(step(StepClass::Metadata, 5, &[6, 7])));
    assert!(running_steps.begin(step(StepClass::Row, 9, &[])));
    assert_eq!(running_steps.list_items(), items(&[5, 6, 7, 9]));
    assert!([5, 6, 7, 9].into_iter().all(|row| running_steps.has_running_step(item(row))));
    assert!(!running_steps.has_running_step(item(8)));
    // Each is given a number of its own as it begins.
    let numbers: Vec<u64> = running_steps.list_steps().iter().map(|step| step.id).collect();
    let numbered = |id, step: RunningStep| RunningStep { id, ..step };
    assert_eq!(running_steps.list_steps(), [numbered(numbers[0], step(StepClass::Metadata, 5, &[6, 7])), numbered(numbers[1], step(StepClass::Row, 9, &[]))]);
    assert!(numbers[0] < numbers[1], "in the order begun");
    assert_eq!(running_steps.end(item(5)), Some(numbered(numbers[0], step(StepClass::Metadata, 5, &[6, 7]))), "the step that ran");
    assert_eq!(running_steps.list_items(), items(&[9]));
    assert!(!running_steps.has_running_step(item(6)));
    // An end of what does not run changes nothing.
    assert_eq!(running_steps.end(item(5)), None);
    assert_eq!(running_steps.end(item(6)), None);
    assert_eq!(running_steps.list_steps(), [numbered(numbers[1], step(StepClass::Row, 9, &[]))]);
    // Begun again, here or in another folder, a step has a number no step had before.
    assert!(running_steps.begin(step(StepClass::Metadata, 5, &[])));
    let elsewhere = RunningSteps::new();
    assert!(elsewhere.begin(step(StepClass::Metadata, 5, &[])));
    let (again, other) = (running_steps.list_steps()[0].id, elsewhere.list_steps()[0].id);
    assert!(again > numbers[1] && other > numbers[1] && again != other, "{again} and {other} after {numbers:?}");
}

/// `steps` with the number each was given taken off: what the test compares, the numbering aside.
fn unnumbered(steps: Vec<RunningStep>) -> Vec<RunningStep> {
    steps.into_iter().map(|step| RunningStep { id: 0, ..step }).collect()
}

#[test]
fn a_step_is_not_begun_for_an_item_that_has_one() {
    let running_steps = RunningSteps::new();
    assert!(running_steps.begin(step(StepClass::Metadata, 5, &[6])));
    assert!(!running_steps.begin(step(StepClass::Content, 5, &[])), "the item itself");
    assert!(!running_steps.begin(step(StepClass::Content, 6, &[])), "a row another step carries");
    assert!(!running_steps.begin(step(StepClass::Folder, 8, &[9, 6])), "a row both steps would carry");
    assert_eq!(running_steps.list_items(), items(&[5, 6]), "nothing of a step that was not begun runs");
    assert_eq!(unnumbered(running_steps.list_steps()), [step(StepClass::Metadata, 5, &[6])]);
    running_steps.end(item(5));
    assert!(running_steps.begin(step(StepClass::Folder, 8, &[9, 6])));
}

#[test]
fn progress_told_for_an_item_with_no_running_step_is_dropped() {
    let running_steps = RunningSteps::new();
    running_steps.tell_progress(item(5), 10, 100);
    assert!(running_steps.list_steps().is_empty());
    assert!(running_steps.begin(step(StepClass::Content, 5, &[])));
    running_steps.tell_progress(item(5), 10, 100);
    running_steps.tell_progress(item(6), 99, 100);
    assert_eq!(unnumbered(running_steps.list_steps()), [RunningStep { sent: 10, total: 100, ..step(StepClass::Content, 5, &[]) }]);
    running_steps.end(item(5));
    running_steps.tell_progress(item(5), 20, 100);
    assert!(running_steps.list_steps().is_empty());
}

#[test]
fn the_directories_the_running_steps_send_into_are_listed_once_each() {
    let running_steps = RunningSteps::new();
    for (number, destination) in [(1, Some("D1")), (2, None), (3, Some("D2")), (4, Some("D1"))] {
        assert!(running_steps.begin(RunningStep { destination: destination.map(directory), ..step(StepClass::Metadata, number, &[]) }));
    }
    assert_eq!(running_steps.list_destinations(), [directory("D1"), directory("D2")]);
}

#[tokio::test]
async fn the_requests_are_aborted_at_a_stop_and_the_steps_towards_the_folder_are_left_running() {
    let running_steps = RunningSteps::new();
    let classes = [StepClass::Content, StepClass::Metadata, StepClass::Row, StepClass::Download, StepClass::Folder];
    let mut tasks = Vec::new();
    for (number, class) in (1..).zip(classes) {
        assert!(running_steps.begin(step(class, number, &[number + 10])));
        let task = tokio::spawn(std::future::pending::<()>());
        running_steps.keep_abort_handle(item(number), task.abort_handle());
        tasks.push(task);
    }
    let withdrawal = running_steps.watch_withdrawal(item(4)).expect("the download runs");
    assert_eq!(running_steps.count_steps_to_settle(), 2);
    assert_eq!(running_steps.abort_requests(), [item(1), item(2), item(3)], "every step whose request is in flight, but the download and the one towards the folder");
    let left = tasks.split_off(3);
    for (task, class) in tasks.into_iter().zip(classes) {
        assert!(task.await.unwrap_err().is_cancelled(), "{class:?}");
    }
    tokio::task::yield_now().await;
    assert!(left.iter().all(|task| !task.is_finished()), "neither a download nor a step towards the folder is aborted");
    assert_eq!(*withdrawal.borrow(), Some(WithdrawalCause::SyncStopped), "the download is told to give the plan's asking up");
    assert_eq!(running_steps.list_items(), items(&[4, 14, 5, 15]), "the rows of what was aborted have no running step");
    assert_eq!(running_steps.count_steps_to_settle(), 2);
    running_steps.end(item(4));
    running_steps.end(item(5));
    assert_eq!(running_steps.count_steps_to_settle(), 0);
    left.iter().for_each(|task| task.abort());
    // A handle for a step that runs no more is dropped.
    let late = tokio::spawn(std::future::pending::<()>());
    running_steps.keep_abort_handle(item(1), late.abort_handle());
    assert!(running_steps.abort_requests().is_empty());
    tokio::task::yield_now().await;
    assert!(!late.is_finished());
    late.abort();
}

/// A commit is a job of the store's thread: an abort would drop the task that waits for
/// it, the job would write all the same, and nobody would be told.
#[tokio::test]
async fn a_step_whose_commit_has_begun_is_left_to_a_stop_and_settled() {
    let running_steps = RunningSteps::new();
    let mut tasks = Vec::new();
    for (number, class) in (1..).zip([StepClass::Content, StepClass::Metadata, StepClass::Row]) {
        assert!(running_steps.begin(step(class, number, &[number + 10])));
        let task = tokio::spawn(std::future::pending::<()>());
        running_steps.keep_abort_handle(item(number), task.abort_handle());
        tasks.push(task);
    }
    assert_eq!(running_steps.count_steps_to_settle(), 0, "a request in flight is not waited for");
    assert!(running_steps.begin_commit(item(2)));
    assert!(running_steps.begin_commit(item(3)));
    assert!(running_steps.begin_commit(item(3)), "said twice, the same");
    assert_eq!(running_steps.count_steps_to_settle(), 2);
    assert_eq!(running_steps.abort_requests(), [item(1)]);
    assert!(tasks.remove(0).await.unwrap_err().is_cancelled());
    tokio::task::yield_now().await;
    assert!(tasks.iter().all(|task| !task.is_finished()), "a step that commits is not aborted");
    assert_eq!(running_steps.list_items(), items(&[2, 12, 3, 13]), "and runs until it is settled");
    // One that was aborted is told so when it asks: it does not commit.
    assert!(!running_steps.begin_commit(item(1)));
    assert!(!running_steps.begin_commit(item(12)), "asked by the step's own item");
    running_steps.end(item(2));
    running_steps.end(item(3));
    assert_eq!(running_steps.count_steps_to_settle(), 0);
    tasks.iter().for_each(|task| task.abort());
}

/// What the plan's loop gives up when a pin is taken off: the downloads of the items it
/// names, each told once, and nothing else; no task is aborted, and every step runs until
/// it is settled.
#[tokio::test]
async fn the_downloads_of_the_items_named_are_withdrawn_once_and_every_other_step_is_left() {
    let running_steps = RunningSteps::new();
    let mut tasks = Vec::new();
    for (number, class) in (1..).zip([StepClass::Download, StepClass::Download, StepClass::Content]) {
        assert!(running_steps.begin(step(class, number, &[])));
        let task = tokio::spawn(std::future::pending::<()>());
        running_steps.keep_abort_handle(item(number), task.abort_handle());
        tasks.push(task);
    }
    let watched: Vec<_> = [1, 2].into_iter().map(|number| running_steps.watch_withdrawal(item(number)).expect("a download runs")).collect();

    assert_eq!(running_steps.withdraw_downloads(&items(&[1, 3]), WithdrawalCause::PinTakenOff), [item(1)], "the second is not named, the third is no download");
    assert_eq!(*watched[0].borrow(), Some(WithdrawalCause::PinTakenOff));
    assert_eq!(*watched[1].borrow(), None);
    tokio::task::yield_now().await;
    assert!(tasks.iter().all(|task| !task.is_finished()), "no step's task is aborted");
    assert_eq!(running_steps.list_items(), items(&[1, 2, 3]), "the step withdrawn runs until it is settled");
    assert!(running_steps.withdraw_downloads(&items(&[1]), WithdrawalCause::PinTakenOff).is_empty(), "a download is told once");
    assert!(running_steps.abort_requests().contains(&item(3)));
    assert_eq!(*watched[0].borrow(), Some(WithdrawalCause::PinTakenOff), "the first cause stands");
    assert_eq!(*watched[1].borrow(), Some(WithdrawalCause::SyncStopped));
    assert_eq!(running_steps.watch_withdrawal(item(3)).map(|watched| *watched.borrow()), None, "no step of it runs");
    tasks.iter().for_each(|task| task.abort());
}

#[test]
fn a_stop_aborts_a_request_in_flight_of_every_class_but_the_one_towards_the_folder_and_the_download() {
    for class in [StepClass::Content, StepClass::Metadata, StepClass::Hash, StepClass::Row] {
        assert!(decide_is_aborted_at_stop(class, StepPhase::RequestInFlight), "{class:?}");
        assert!(!decide_is_aborted_at_stop(class, StepPhase::CommitBegun), "{class:?}");
    }
    for class in [StepClass::Folder, StepClass::Download] {
        assert!(!decide_is_aborted_at_stop(class, StepPhase::RequestInFlight), "{class:?}");
        assert!(!decide_is_aborted_at_stop(class, StepPhase::CommitBegun), "{class:?}");
    }
}
