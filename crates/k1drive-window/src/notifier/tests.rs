use k1drive_text::CloudService;
use zbus::zvariant::Value;

use super::*;
use crate::daemon_connection::DaemonEvent;
use crate::properties::testing::of;

const FIRST: &str = "/io/github/kartas39/K1Drive/Accounts/aaaaaaaaaaaa";
const SECOND: &str = "/io/github/kartas39/K1Drive/Accounts/bbbbbbbbbbbb";

fn path(text: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(text).unwrap()
}

fn list(paths: &[&str]) -> AccountList {
    let mut list = AccountList::new(String::new(), "1", "c");
    let listed: Vec<OwnedObjectPath> = paths.iter().map(|text| path(text)).collect();
    list.apply_daemon(DaemonEvent::Fetched(Ok(of([("List", Value::from(listed))]))));
    for text in paths {
        let record = list.record_mut(text).unwrap();
        record.account_available = true;
        record.sync_available = true;
        record.account.state = SIGNED_IN.into();
        record.account.label = text[text.len() - 4..].to_owned();
    }
    list
}

fn failed(name: &str) -> Event {
    Event { at: 0, kind: "failed".into(), path: format!("/home/u/OneDrive/{name}"), detail: String::new() }
}

#[test]
fn the_first_of_a_kind_goes_at_once_and_the_rest_in_one_summary() {
    let list = list(&[FIRST]);
    let mut notifier = Notifier::default();
    let start = Instant::now();
    let sent = notifier.activity(&list, &path(FIRST), &failed("a.txt"), start);
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].title.as_str(), sent[0].text.as_str()), ("Download failed", "a.txt could not be downloaded."));
    assert_eq!(sent[0].section, "history");
    assert!(notifier.activity(&list, &path(FIRST), &failed("b.txt"), start + Duration::from_secs(1)).is_empty());
    assert!(notifier.activity(&list, &path(FIRST), &failed("c.txt"), start + Duration::from_secs(2)).is_empty());
    assert!(notifier.due(&list, start + Duration::from_secs(9)).is_empty());
    let summary = notifier.due(&list, start + WINDOW);
    assert_eq!(summary.len(), 1);
    assert_eq!((summary[0].text.as_str(), summary[0].count), ("2 more files could not be downloaded.", 2));
    // A quiet window after it: the next one goes at once again.
    assert!(notifier.due(&list, start + WINDOW * 2).is_empty());
    assert_eq!(notifier.activity(&list, &path(FIRST), &failed("d.txt"), start + WINDOW * 2).len(), 1);
}

#[test]
fn with_several_accounts_the_title_names_the_account() {
    let list = list(&[FIRST, SECOND]);
    let conflict = Event { at: 0, kind: "conflict".into(), path: "/home/u/OneDrive/a.txt".into(), detail: "/home/u/OneDrive/a (copy).txt".into() };
    let sent = Notifier::default().activity(&list, &path(SECOND), &conflict, Instant::now());
    assert_eq!(sent[0].title, "Changed on both sides — bbbb");
    assert_eq!(sent[0].text, "a.txt changed here and in OneDrive. Kept both versions: yours is a (copy).txt.");
    assert_eq!(sent[0].show_path, "/home/u/OneDrive/a (copy).txt");
    assert_eq!(sent[0].account, Some(path(SECOND)));
}

#[test]
fn onedrive_turning_full_is_said_once_and_not_at_the_first_answer() {
    let mut list = list(&[FIRST]);
    list.record_mut(FIRST).unwrap().queue.quota_full = true;
    let mut notifier = Notifier::default();
    let now = Instant::now();
    assert!(notifier.observe(&list, now).is_empty());
    list.record_mut(FIRST).unwrap().queue.quota_full = false;
    assert!(notifier.observe(&list, now).is_empty());
    list.record_mut(FIRST).unwrap().queue.quota_full = true;
    let sent = notifier.observe(&list, now);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].title, "OneDrive is full");
    assert!(notifier.observe(&list, now).is_empty());
}

#[test]
fn a_wait_is_said_with_the_first_file_refused() {
    let mut list = list(&[FIRST]);
    let mut notifier = Notifier::default();
    let now = Instant::now();
    notifier.observe(&list, now);
    let record = list.record_mut(FIRST).unwrap();
    record.transfers.retry_after_refusal = "/home/u/OneDrive/big.iso".into();
    record.transfers.retry_after = 61;
    let sent = notifier.observe(&list, now);
    assert_eq!(sent[0].text, "OneDrive asked this device to wait about 2 minutes. big.iso opens after that.");
}

#[test]
fn a_sign_out_is_news_after_a_moment_unless_asked_for_or_the_account_went() {
    let mut list = list(&[FIRST]);
    let mut notifier = Notifier::default();
    let start = Instant::now();
    notifier.observe(&list, start);
    list.record_mut(FIRST).unwrap().account.state = SIGNED_OUT.into();
    notifier.observe(&list, start);
    assert!(notifier.due(&list, start + Duration::from_secs(1)).is_empty());
    let sent = notifier.due(&list, start + SIGN_OUT_DELAY);
    assert_eq!(sent[0].title, "Signed out of OneDrive");

    // Asked for: no news.
    list.record_mut(FIRST).unwrap().account.state = SIGNED_IN.into();
    notifier.observe(&list, start);
    notifier.sign_out_asked(&list, &path(FIRST));
    list.record_mut(FIRST).unwrap().account.state = SIGNED_OUT.into();
    notifier.observe(&list, start);
    assert!(notifier.due(&list, start + SIGN_OUT_DELAY * 2).is_empty());

    // The account went before the moment was over: nothing.
    let mut list = self::list(&[FIRST]);
    let mut notifier = Notifier::default();
    notifier.observe(&list, start);
    list.record_mut(FIRST).unwrap().account.state = SIGNED_OUT.into();
    notifier.observe(&list, start);
    let empty = self::list(&[]);
    notifier.observe(&empty, start);
    assert!(notifier.due(&empty, start + SIGN_OUT_DELAY).is_empty());
}

/// A full disk is told by the daemon's code, and by no sentence: the one an older daemon
/// stored is a failure like any other.
#[test]
fn failures_are_told_apart() {
    assert_eq!(classify("failed", "no-disk-space"), Failure::DiskFull);
    assert_eq!(classify("failed", "not enough disk space"), Failure::Download);
    assert_eq!(classify("failed", "network"), Failure::Download);
    assert_eq!(classify("upload-failed", ""), Failure::Upload);
    assert_eq!(classify("downloaded", ""), Failure::None);
}

/// The kinds a notification hangs on are the daemon's own words (`ActivityKind`): a rename on
/// either side fails here, not in a user's tray.
#[test]
fn the_notified_kinds_are_the_daemons_own_words() {
    use k1drive_tree::ActivityKind;
    assert_eq!(classify(ActivityKind::Failed.as_str(), "busy"), Failure::Download);
    assert_eq!(classify(ActivityKind::UploadFailed.as_str(), ""), Failure::Upload);
    for kind in [ActivityKind::Conflict, ActivityKind::NotRemovedHere, ActivityKind::NameTakenInCloud] {
        assert!(of_event(&event(kind.as_str(), "a.txt", "b.txt"), CloudService::OneDrive).is_some(), "no notice of {kind:?}");
    }
}

fn event(kind: &str, name: &str, detail: &str) -> Event {
    Event { at: 0, kind: kind.into(), path: format!("/home/u/OneDrive/{name}"), detail: detail.into() }
}

#[test]
fn everyday_activity_is_quiet() {
    let kinds = [
        "downloaded",
        "freed",
        "added",
        "updated",
        "removed",
        "moved",
        "uploaded",
        "cloud-moved",
        "cloud-deleted",
        "restored",
        "first-sync-began",
        "first-sync-ended",
    ];
    for kind in kinds {
        assert_eq!(of_event(&event(kind, "a.txt", ""), CloudService::OneDrive), None, "{kind}");
    }
}

#[test]
fn each_failure_says_what_and_where() {
    let notice = of_event(&event("failed", "big.iso", "no-disk-space"), CloudService::OneDrive).unwrap();
    assert_eq!((notice.event, notice.section), ("diskFull", "status"));
    assert!(notice.text.contains("big.iso"), "{}", notice.text);

    let notice = of_event(&event("failed", "a.txt", "network"), CloudService::OneDrive).unwrap();
    assert_eq!((notice.event, notice.section), ("downloadFailed", "history"));
    assert_eq!(notice.text, "a.txt could not be downloaded. OneDrive could not be reached.");

    let notice = of_event(&event("not-removed-here", "Notebooks", ""), CloudService::OneDrive).unwrap();
    assert_eq!((notice.event, notice.section), ("notRemovedHere", "notInFolder"));
    assert_eq!(notice.text, "Notebooks cannot be removed here. It holds items that can't be shown in the folder. Remove it in OneDrive.");
    assert_eq!(notice.show_path, "");
    // In a folder shared with the account, the notice sends nobody to delete the owner's items.
    let notice = of_event(&event("not-removed-here", "Trips/plans", "shared"), CloudService::OneDrive).unwrap();
    assert_eq!(notice.text, "plans cannot be removed here. It holds the owner's items that can't be shown in the folder. Deleting it in OneDrive deletes them for everyone.");
    let notice = of_event(&event("not-removed-here", "Trips/plans", "shown-at-shortcut: /home/u/OneDrive/Inner"), CloudService::OneDrive).unwrap();
    assert_eq!(
        notice.text,
        "plans cannot be removed here. It holds a folder that is shown at its own shortcut, /home/u/OneDrive/Inner. Deleting it in OneDrive deletes that folder for everyone."
    );

    let notice = of_event(&event("name-taken-in-onedrive", "IT", "onenote"), CloudService::OneDrive).unwrap();
    assert_eq!((notice.event, notice.section, notice.title.as_str()), ("nameTaken", "notInFolder", "Name taken in OneDrive"));
    assert_eq!(
        notice.text,
        "IT can't be used here. OneDrive has an item of this name, not shown under it in the folder. A OneNote notebook, shown here as a file: \
         its name and .onenote.html. Rename it in OneDrive to use the name."
    );
    assert_eq!(notice.show_path, "");
    // In a folder shared with the account, the notice sends nobody to rename the owner's item.
    let notice = of_event(&event("name-taken-in-onedrive", "Trips/IT", "in-shared-folder: unsupported"), CloudService::OneDrive).unwrap();
    assert_eq!(
        notice.text,
        "IT can't be used here. The owner has an item of this name, not shown under it in the folder. It is neither a file nor a folder K1Drive can show. \
         Renaming it in OneDrive renames it for everyone."
    );
}

#[test]
fn a_change_that_cannot_go_up_says_why_and_a_full_onedrive_says_so() {
    let notice = of_event(&event("upload-failed", "a:b.txt", "name-characters"), CloudService::OneDrive).unwrap();
    assert_eq!((notice.event, notice.section, notice.title.as_str()), ("uploadFailed", "cantUpload", "Can't upload"));
    assert!(notice.text.starts_with("a:b.txt can't upload. A name OneDrive refuses"), "{}", notice.text);
    assert_eq!(notice.show_path, "/home/u/OneDrive/a:b.txt");

    let notice = of_event(&event("upload-failed", "big.iso", "quota-exceeded"), CloudService::OneDrive).unwrap();
    assert_eq!((notice.title.as_str(), notice.section), ("OneDrive is full", "cantUpload"));
    assert_eq!(notice.text, "big.iso can't upload until there is space in OneDrive.");
}

#[test]
fn never_signed_in_is_quiet_and_a_sign_out_not_asked_for_after_one_that_was_is_news() {
    let mut list = list(&[FIRST]);
    let mut notifier = Notifier::default();
    let start = Instant::now();
    for state in [SIGNED_OUT, "signing-in", SIGNED_OUT] {
        list.record_mut(FIRST).unwrap().account.state = state.into();
        assert!(notifier.observe(&list, start).is_empty());
    }
    assert!(notifier.due(&list, start + SIGN_OUT_DELAY * 4).is_empty());

    // Signed out here: quiet; then signed in again, and out without asking: news.
    list.record_mut(FIRST).unwrap().account.state = SIGNED_IN.into();
    notifier.observe(&list, start);
    notifier.sign_out_asked(&list, &path(FIRST));
    list.record_mut(FIRST).unwrap().account.state = SIGNED_OUT.into();
    notifier.observe(&list, start);
    assert!(notifier.due(&list, start + SIGN_OUT_DELAY).is_empty());
    list.record_mut(FIRST).unwrap().account.state = SIGNED_IN.into();
    notifier.observe(&list, start);
    list.record_mut(FIRST).unwrap().account.state = SIGNED_OUT.into();
    notifier.observe(&list, start);
    let sent = notifier.due(&list, start + SIGN_OUT_DELAY);
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].event, sent[0].section), ("signedOut", "status"));
}

#[test]
fn a_service_that_restarts_tells_nothing_again() {
    let mut list = list(&[FIRST]);
    let mut notifier = Notifier::default();
    let now = Instant::now();
    notifier.observe(&list, now);
    list.record_mut(FIRST).unwrap().queue.quota_full = true;
    assert_eq!(notifier.observe(&list, now).len(), 1);

    // The service leaves and comes back with OneDrive still full and the account signed in.
    let record = list.record_mut(FIRST).unwrap();
    record.sync_available = false;
    record.account_available = false;
    record.account.state = String::new();
    assert!(notifier.observe(&list, now).is_empty());
    let record = list.record_mut(FIRST).unwrap();
    record.sync_available = true;
    record.account_available = true;
    record.account.state = SIGNED_IN.into();
    assert!(notifier.observe(&list, now).is_empty());
    assert!(notifier.due(&list, now + WINDOW).is_empty());
}
