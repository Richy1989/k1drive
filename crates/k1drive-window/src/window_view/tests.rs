use zbus::zvariant::{OwnedObjectPath, Value};

use super::*;
use crate::daemon_connection::DaemonEvent;
use crate::properties::testing::of;

const FIRST: &str = "/io/github/kartas39/K1Drive/Accounts/aaaaaaaaaaaa";

fn list(paths: &[&str]) -> AccountList {
    let mut list = AccountList::new(String::new(), "1", "c");
    let paths: Vec<OwnedObjectPath> = paths.iter().map(|path| OwnedObjectPath::try_from(*path).unwrap()).collect();
    list.apply_daemon(DaemonEvent::Fetched(Ok(of([("List", Value::from(paths))]))));
    list
}

const fn presence(has_service: bool, has_account: bool, has_folder: bool) -> Presence {
    Presence { has_service, has_account, has_folder }
}

#[test]
fn a_page_with_nothing_to_show_gives_way() {
    // No service: its Status, and Settings.
    let none = presence(false, false, false);
    assert_eq!(resolve(STATUS, none), Some(STATUS));
    assert_eq!(resolve(SIGN_IN, none), Some(STATUS));
    assert_eq!(resolve(ISSUES, none), Some(STATUS));
    assert_eq!(resolve(SETTINGS, none), Some(SETTINGS));
    // No account: adding one.
    let empty = presence(true, false, false);
    assert_eq!(resolve(STATUS, empty), Some(SIGN_IN));
    assert_eq!(resolve(ACCOUNT_SETTINGS, empty), Some(SIGN_IN));
    // No folder: Status and Account Settings, not Issues.
    let no_folder = presence(true, true, false);
    assert_eq!(resolve(ISSUES, no_folder), Some(STATUS));
    assert_eq!(resolve(ACCOUNT_SETTINGS, no_folder), Some(ACCOUNT_SETTINGS));
    assert_eq!(resolve(ISSUES, presence(true, true, true)), Some(ISSUES));
    assert_eq!(resolve("elsewhere", no_folder), None);
}

#[test]
fn a_question_that_leaves_the_folder_says_first_what_is_not_uploaded() {
    let mut list = list(&[FIRST]);
    let record = list.record_mut(FIRST).unwrap();
    record.folder.path = "/home/u/OneDrive".into();
    record.unsent.insert(UnsentPurpose::Prompt, 1);
    let text = dialog_text("disconnect", list.record(FIRST), "");
    assert!(text.starts_with("1 change made here is not uploaded yet: it stays on this device only, as a plain file.\n\nK1Drive stops syncing /home/u/OneDrive and signs out"));
    let record = list.record_mut(FIRST).unwrap();
    record.folder.path.clear();
    record.unsent.clear();
    let text = dialog_text("disconnect", list.record(FIRST), "");
    assert_eq!(text, "K1Drive signs out of this account and forgets it on this device. Nothing in OneDrive is deleted.");
    assert_eq!(dialog_text("serviceLog", None, "the log"), "the log");
    assert_eq!(dialog_text("freeUp", list.record(FIRST), ""), "", "a dialog whose words are all its own");
}

#[test]
fn unpin_all_says_how_much_stays_downloaded() {
    let mut list = list(&[FIRST]);
    let record = list.record_mut(FIRST).unwrap();
    record.folder.pinned_count = 2;
    record.folder.pinned_bytes = 2048;
    assert_eq!(
        unpin_question(list.record(FIRST).unwrap()),
        "2 items (2.00 KiB) are no longer always kept on this device. Their files stay downloaded until you free up space."
    );
}
