use super::*;
use crate::sync_parts::running_steps::StepClass;

fn item(number: i64) -> LocalItemId {
    LocalItemId::new(number)
}

fn step(id: u64, number: i64) -> RunningStep {
    RunningStep { id, class: StepClass::Content, item: item(number), other_items: Vec::new(), destination: None, sent: 0, total: 9 }
}

fn row(id: u64, path: &str) -> Transfer {
    Transfer { id, path: path.into(), done: 0, total: 9 }
}

/// Listed, renamed, then dropped from the list as its file went: taken once, under the path
/// of the last list that had it. A step never listed has nothing to take.
#[test]
fn an_upload_listed_once_is_taken_once_under_the_path_it_was_listed_with_last() {
    let mut listed = ListedUploads::default();
    let running = [step(7, 2), step(8, 3)];
    listed.note(&[row(7, "/f/draft.odt")], &running);
    listed.note(&[row(7, "/f/final.odt")], &running);
    listed.note(&[], &running);
    assert_eq!(listed.take(7), Some(ListedUpload { item: item(2), path: "/f/final.odt".into() }));
    assert_eq!(listed.take(7), None, "once");
    assert_eq!(listed.take(8), None, "never listed");
    // A row of no running step is no upload of this task's.
    listed.note(&[row(9, "/f/other")], &running);
    assert_eq!(listed.take(9), None);
}

#[test]
fn the_uploads_of_the_steps_a_stop_aborts_are_taken_by_their_items() {
    let mut listed = ListedUploads::default();
    let running = [step(7, 2), step(8, 3), step(9, 4)];
    listed.note(&[row(7, "/f/a"), row(8, "/f/b"), row(9, "/f/c")], &running);
    let aborted = listed.take_items(&[item(2), item(4), item(5)]);
    assert_eq!(aborted, [(7, ListedUpload { item: item(2), path: "/f/a".into() }), (9, ListedUpload { item: item(4), path: "/f/c".into() })]);
    assert_eq!(listed.take(8).map(|listed| listed.path), Some("/f/b".into()), "a step the stop left is settled as any other");
    assert_eq!(listed.take_items(&[item(2)]), []);
}
