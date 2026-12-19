use zbus::zvariant::{OwnedObjectPath, Value};

use super::*;
use crate::daemon_connection::DaemonEvent;
use crate::properties::testing::of;
use k1drive_text::CloudService;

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

/// A question that leaves the folder says first how many items wait to be sent, whatever they
/// are (a deletion is sent, not uploaded), and says it no more once none waits: its text is
/// built again at every change.
#[test]
fn a_question_that_leaves_the_folder_says_first_what_waits_to_be_sent() {
    let mut list = list(&[FIRST]);
    let record = list.record_mut(FIRST).unwrap();
    record.folder.path = "/home/u/OneDrive".into();
    record.unsent.insert(UnsentPurpose::Prompt, 1);
    let text = dialog_text("disconnect", list.record(FIRST), "");
    let first = "1 item is waiting to be sent to OneDrive: new or changed files and folders, renames, deletions. If you go on, it is not sent.";
    assert!(text.starts_with(&format!("{first}\n\nK1Drive stops syncing /home/u/OneDrive and signs out")), "{text}");
    assert!(text.contains("stay there as local files"), "{text}");
    list.record_mut(FIRST).unwrap().unsent.insert(UnsentPurpose::Prompt, 3);
    let text = dialog_text("anotherFolder", list.record(FIRST), "");
    let first = "3 items are waiting to be sent to OneDrive: new or changed files and folders, renames, deletions. If you go on, they are not sent.";
    assert!(text.starts_with(&format!("{first}\n\nYou choose an empty folder")), "{text}");
    let record = list.record_mut(FIRST).unwrap();
    record.unsent.insert(UnsentPurpose::Prompt, 0);
    record.account.service = CloudService::GoogleDrive;
    let text = dialog_text("anotherFolder", list.record(FIRST), "");
    assert!(text.starts_with("You choose an empty folder, and your Google Drive moves there"), "{text}");
    list.record_mut(FIRST).unwrap().account.service = CloudService::OneDrive;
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

/// The card of a sign-in in the browser says what it is for, by the company in what the sign-in
/// asks and the service in the rest, what Cancel leaves, and, for an app registration of the
/// user's own, what to do when the company refuses it.
#[test]
fn the_card_of_a_sign_in_says_what_it_waits_for_and_what_cancel_leaves() {
    let wait = |kind, service, own_registration| BrowserWait { kind, account: None, service, own_registration, url: String::new() };
    assert_eq!(
        browser_wait_text(&wait(BrowserSignIn::Adding, CloudService::OneDrive, false)),
        (
            "Sign In in Your Browser".to_owned(),
            "K1Drive waits until you sign in to Microsoft in your browser. Cancel adds no account.".to_owned()
        )
    );
    let (title, text) = browser_wait_text(&wait(BrowserSignIn::Again, CloudService::GoogleDrive, false));
    assert_eq!(title, "Sign In in Your Browser");
    assert_eq!(text, "K1Drive waits until you sign in to Google again in your browser. Cancel leaves the account signed out.");
    let (title, text) = browser_wait_text(&wait(BrowserSignIn::TwoWay, CloudService::GoogleDrive, false));
    assert_eq!(title, "Allow Two-Way Sync in Your Browser");
    assert_eq!(text, "K1Drive waits until you allow it, in your browser, to change your files in Google Drive. Cancel keeps the folder read-only.");
    let (title, text) = browser_wait_text(&wait(BrowserSignIn::Registration, CloudService::OneDrive, true));
    assert_eq!(title, "Sign In with the New App Registration");
    assert!(text.starts_with("K1Drive waits until you sign in to Microsoft with the new app registration in your browser. Cancel keeps"));
    assert!(text.ends_with("see “Your own app registration” in the user guide, then Cancel."));
    let (_, text) = browser_wait_text(&wait(BrowserSignIn::Adding, CloudService::OneDrive, true));
    assert!(text.ends_with("then Cancel."), "an adding with the user's own registration");
    let (title, text) = browser_wait_text(&wait(BrowserSignIn::AllFiles, CloudService::OneDrive, false));
    assert_eq!(title, "Allow Access in Your Browser");
    assert_eq!(
        text,
        "K1Drive waits until you allow it, in your browser, to reach the files shared with you and your organization's libraries. \
         Cancel keeps this account to its own files."
    );
}
