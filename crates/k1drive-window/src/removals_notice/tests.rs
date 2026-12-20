use k1drive_dbus::rows::SharedFolder;
use zbus::zvariant::Value;

use super::*;
use crate::daemon_connection::DaemonEvent;
use crate::properties::testing::of;

const FIRST: &str = "/io/github/kartas39/K1Drive/Accounts/aaaaaaaaaaaa";
const SECOND: &str = "/io/github/kartas39/K1Drive/Accounts/bbbbbbbbbbbb";
const TRIPS: &str = "/home/u/OneDrive/Trips";

fn path(text: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(text).unwrap()
}

fn list(paths: &[&str]) -> AccountList {
    let mut list = AccountList::new(String::new(), "1", "c");
    let listed: Vec<OwnedObjectPath> = paths.iter().map(|text| path(text)).collect();
    list.apply_daemon(DaemonEvent::Fetched(Ok(of([("List", Value::from(listed))]))));
    for text in paths {
        let record = list.record_mut(text).unwrap();
        record.sync_available = true;
        record.account.label = text[text.len() - 4..].to_owned();
    }
    list
}

/// `count` items removed in Trips wait in the first account.
fn wait_for(list: &mut AccountList, count: u32) {
    let removals = if count == 0 { Vec::new() } else { vec![RemovalsToConfirm { path: TRIPS.into(), count }] };
    list.record_mut(FIRST).unwrap().queue.removals_to_confirm = removals;
}

#[test]
fn the_first_is_shown_once_the_removals_have_stood() {
    let since = Instant::now();
    for (passed, decided) in [(0, RemovalsNotice::Nothing), (1999, RemovalsNotice::Nothing), (2000, RemovalsNotice::Show)] {
        assert_eq!(decide_removals_notice(None, 3, since, since + Duration::from_millis(passed)), decided, "{passed} ms");
    }
    assert_eq!(decide_removals_notice(None, 0, since, since + Duration::from_secs(9)), RemovalsNotice::Nothing);
}

#[test]
fn a_count_that_grew_is_shown_and_one_that_fell_only_changes_the_notice() {
    let now = Instant::now();
    assert_eq!(decide_removals_notice(Some(3), 4, now, now), RemovalsNotice::Show);
    assert_eq!(decide_removals_notice(Some(3), 2, now, now), RemovalsNotice::Update);
    assert_eq!(decide_removals_notice(Some(3), 3, now, now), RemovalsNotice::Nothing);
}

#[test]
fn a_notice_is_closed_once_nothing_waits() {
    let now = Instant::now();
    assert_eq!(decide_removals_notice(Some(3), 0, now, now), RemovalsNotice::Close);
}

/// A folder removed file by file: nothing at first, one notice that follows the count, and it
/// goes with the folder.
#[test]
fn one_notice_follows_a_folder_until_nothing_waits_in_it() {
    let mut list = list(&[FIRST]);
    let mut notices = RemovalsNotices::default();
    let start = Instant::now();
    let at = |seconds| start + Duration::from_secs(seconds);
    wait_for(&mut list, 1);
    assert!(notices.follow(&list, at(0)).is_empty());
    assert!(notices.follow(&list, at(1)).is_empty());
    let shown = notices.follow(&list, at(2));
    let [NoticeChange::Show(notice)] = shown.as_slice() else { panic!("{shown:?}") };
    assert_eq!((notice.title.as_str(), notice.account.as_ref()), ("Trips: 1 item removed here", Some(&path(FIRST))));
    assert_eq!(notice.text, "It is still in the owner's OneDrive. Delete for everyone the folder is shared with, or restore here?");
    assert_eq!((notice.shared_folder.as_str(), notice.section), (TRIPS, "removedFromShared"));
    assert!(notices.follow(&list, at(3)).is_empty());

    wait_for(&mut list, 12);
    let shown = notices.follow(&list, at(4));
    assert!(matches!(shown.as_slice(), [NoticeChange::Show(notice)] if notice.title == "Trips: 12 items removed here"), "{shown:?}");
    wait_for(&mut list, 11);
    let shown = notices.follow(&list, at(5));
    assert!(matches!(shown.as_slice(), [NoticeChange::Update(notice)] if notice.count == 11), "{shown:?}");

    // The service is gone: nobody knows what waits, and the notice stays.
    list.record_mut(FIRST).unwrap().sync_available = false;
    wait_for(&mut list, 0);
    assert!(notices.follow(&list, at(6)).is_empty());
    list.record_mut(FIRST).unwrap().sync_available = true;
    assert_eq!(notices.follow(&list, at(7)), [NoticeChange::Close { account: path(FIRST), shared_folder: TRIPS.into() }]);
    assert!(notices.follow(&list, at(8)).is_empty());

    // New removals later are the first again.
    wait_for(&mut list, 1);
    assert!(notices.follow(&list, at(9)).is_empty());
    assert_eq!(notices.follow(&list, at(11)).len(), 1);
}

/// The owner by name where it is known, and the account where there are several.
#[test]
fn the_notice_names_the_owner_and_the_account() {
    let mut list = list(&[FIRST, SECOND]);
    wait_for(&mut list, 2);
    list.record_mut(FIRST).unwrap().folder.shared_folders =
        vec![SharedFolder { path: TRIPS.into(), owner: "Ann".into(), access: "write".into(), state: "syncing".into() }];
    let mut notices = RemovalsNotices::default();
    let now = Instant::now();
    notices.follow(&list, now);
    let shown = notices.follow(&list, now + REMOVALS_NOTICE_DELAY);
    let [NoticeChange::Show(notice)] = shown.as_slice() else { panic!("{shown:?}") };
    assert_eq!(notice.title, "Trips: 2 items removed here — aaaa");
    assert_eq!(notice.text, "They are still in Ann's OneDrive. Delete for everyone the folder is shared with, or restore here?");
}

/// An account that was removed takes its notices with it.
#[test]
fn an_account_that_went_closes_its_notice() {
    let mut first = list(&[FIRST]);
    wait_for(&mut first, 2);
    let mut notices = RemovalsNotices::default();
    let now = Instant::now();
    notices.follow(&first, now);
    notices.follow(&first, now + REMOVALS_NOTICE_DELAY);
    let gone = list(&[SECOND]);
    assert_eq!(notices.follow(&gone, now + REMOVALS_NOTICE_DELAY), [NoticeChange::Close { account: path(FIRST), shared_folder: TRIPS.into() }]);
}
