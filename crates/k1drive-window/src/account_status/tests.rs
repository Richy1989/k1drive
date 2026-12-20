use k1drive_dbus::overall::{Reason, State};
use k1drive_dbus::rows::Transfer;
use k1drive_text::CloudService;
use zbus::zvariant::OwnedObjectPath;

use super::*;
use crate::account_record::{AccountRecord, READ_WRITE};

const NOW: i64 = 1_765_000_000;

/// A read-write account whose folder is in `reason`.
fn record(reason: Reason) -> AccountRecord {
    let mut record = AccountRecord::new(OwnedObjectPath::try_from("/io/github/kartas39/K1Drive/Accounts/0123456789ab").unwrap());
    record.account_available = true;
    record.sync_available = true;
    record.account.mode = READ_WRITE.into();
    record.folder.path = "/home/u/OneDrive".into();
    record.folder.overall_state = Some(reason.state());
    record.folder.overall_reason = Some(reason);
    record.folder.sync_reason = Some(reason);
    record
}

#[test]
fn no_service_is_the_windows_own_state() {
    let mut record = record(Reason::UpToDate);
    record.sync_available = false;
    let status = AccountStatus::of(&record, NOW);
    assert_eq!(status.state, State::Offline);
    assert_eq!(status.headline, "The K1Drive service is not running");
    assert_eq!(status.text, status.headline);
    assert_eq!(status.action, Action::StartService);
    assert!(status.issues_line.is_empty());
}

#[test]
fn the_offline_reasons_offer_their_way_out() {
    let cases = [
        (Reason::SigningIn, "Signing in…", Action::CancelSignIn),
        (Reason::SignedOut, "Signed out of OneDrive", Action::SignIn),
        (Reason::WaitingForSecretService, "Waiting for the wallet", Action::None),
        (Reason::NoFolder, "No OneDrive folder yet", Action::ChooseFolder),
        (Reason::Starting, "Starting…", Action::None),
    ];
    for (reason, headline, action) in cases {
        let status = AccountStatus::of(&record(reason), NOW);
        assert_eq!(status.headline, headline, "{reason:?}");
        assert_eq!(status.text, headline, "{reason:?}");
        assert_eq!(status.action, action, "{reason:?}");
    }
}

#[test]
fn a_folder_that_stopped_says_its_trouble() {
    let mut record = record(Reason::Stopped);
    record.folder.trouble = "the folder was moved".into();
    let status = AccountStatus::of(&record, NOW);
    assert_eq!(status.headline, "Syncing stopped");
    assert_eq!(status.text, "the folder was moved");
    assert_eq!(status.detail, "The folder was moved");
    assert_eq!(status.action, Action::TryAgain);
    record.folder.trouble.clear();
    assert_eq!(AccountStatus::of(&record, NOW).text, "Syncing has stopped");
}

#[test]
fn up_to_date_says_when_it_last_checked_and_ages() {
    let mut record = record(Reason::UpToDate);
    record.folder.last_checked = NOW - 20;
    let status = AccountStatus::of(&record, NOW);
    assert_eq!(status.state, State::Ok);
    assert_eq!(status.headline, "Up to date");
    assert_eq!(status.detail, "Checked 20 s ago");
    assert_eq!(status.text, "Up to date · checked 20 s ago");
    assert!(status.ages);
}

#[test]
fn live_changes_say_live_and_do_not_age() {
    let mut record = record(Reason::UpToDate);
    record.folder.last_checked = NOW - 20;
    record.folder.live_changes = "connected".into();
    let status = AccountStatus::of(&record, NOW);
    assert_eq!(status.text, "Up to date · live");
    assert_eq!(status.detail, "Changes from OneDrive arrive as they happen");
    assert!(!status.ages);
}

#[test]
fn the_tray_counts_what_moves() {
    let mut record = record(Reason::Transferring);
    let transfer = Transfer { id: 0, path: "/a".into(), done: 0, total: 1 };
    record.transfers.downloads = vec![transfer.clone(), transfer.clone()];
    record.transfers.uploads = vec![transfer];
    let status = AccountStatus::of(&record, NOW);
    assert_eq!(status.headline, "Syncing");
    assert_eq!(status.text, "Syncing 3 files");
    let mut record = record_with_pending(1);
    assert_eq!(AccountStatus::of(&record, NOW).text, "1 change will upload shortly");
    record.queue.pending_count = 4;
    assert_eq!(AccountStatus::of(&record, NOW).text, "4 changes will upload shortly");
}

fn record_with_pending(count: u32) -> AccountRecord {
    let mut record = record(Reason::Transferring);
    record.queue.pending_count = count;
    record
}

#[test]
fn paused_and_held_back_offer_their_button() {
    let mut record = record(Reason::Paused);
    record.folder.paused = true;
    let status = AccountStatus::of(&record, NOW);
    assert_eq!(status.headline, "Paused until you resume");
    assert_eq!(status.action, Action::Resume);
    record.folder.paused_until = NOW + 3600;
    assert!(AccountStatus::of(&record, NOW).headline.starts_with("Paused until "));

    let mut record = self::record(Reason::HeldBack);
    record.folder.held_back = "metered".into();
    let status = AccountStatus::of(&record, NOW);
    assert_eq!(status.headline, "Paused: metered connection");
    assert_eq!(status.action, Action::SyncAnyway);
}

#[test]
fn throttled_says_the_wait_left() {
    let mut record = record(Reason::Throttled);
    record.transfers.retry_after = 125;
    let status = AccountStatus::of(&record, NOW);
    assert_eq!(status.headline, "OneDrive asked to wait");
    assert_eq!(status.detail, "2 min left");
    assert_eq!(status.text, "OneDrive asked to wait: 2 min left");
    record.transfers.retry_after = 0;
    assert_eq!(AccountStatus::of(&record, NOW).text, "OneDrive asked to wait");
}

#[test]
fn listing_counts_the_items() {
    let mut record = record(Reason::Listing);
    record.folder.items_listed = 1;
    let status = AccountStatus::of(&record, NOW);
    assert_eq!(status.headline, "Getting your OneDrive ready");
    assert_eq!(status.detail, "1 item so far");
    record.folder.items_listed = 500;
    assert_eq!(AccountStatus::of(&record, NOW).text, "Getting your OneDrive ready: 500 items so far");
}

#[test]
fn unreachable_says_its_trouble_under_the_head_only() {
    let mut record = record(Reason::Unreachable);
    record.folder.trouble = "no network".into();
    let status = AccountStatus::of(&record, NOW);
    assert_eq!(status.headline, "Can't reach OneDrive");
    assert_eq!(status.detail, "No network");
    assert!(status.trouble_line.is_empty());
}

#[test]
fn what_needs_attention_is_said_and_listed() {
    let mut record = record(Reason::Conflicts);
    record.conflict_count = 2;
    record.queue.blocked_count = 1;
    let status = AccountStatus::of(&record, NOW);
    assert_eq!(status.state, State::Warning);
    assert_eq!(status.headline, "Needs your attention");
    assert_eq!(status.attention, "Kept both versions of 2 files changed here and in OneDrive");
    assert_eq!(status.issues_line, "1 change can't upload · Kept both versions of 2 files");

    let mut record = self::record(Reason::QuotaFull);
    record.queue.quota_full = true;
    record.queue.space_waiting_count = 1;
    let status = AccountStatus::of(&record, NOW);
    assert_eq!(status.attention, "OneDrive is full: 1 file waits for space");
    assert_eq!(status.issues_line, "OneDrive is full: 1 file waits for space");
}

#[test]
fn a_read_only_folder_says_so_before_the_detail() {
    let mut record = record(Reason::UpToDate);
    record.account.mode = "read-only".into();
    assert_eq!(AccountStatus::of(&record, NOW).detail, "Read-only");
    record.account.mode = READ_WRITE.into();
    record.folder.writable = false;
    record.folder.last_checked = NOW - 120;
    assert_eq!(AccountStatus::of(&record, NOW).detail, "Read-only for now · Checked 2 min ago");
}

#[test]
fn a_running_scan_says_when_it_started_and_why() {
    let mut record = record(Reason::UpToDate);
    record.scan.state = "running".into();
    record.scan.reason = "start".into();
    record.scan.started = NOW - 120;
    let status = AccountStatus::of(&record, NOW);
    assert_eq!(status.scan_line, "Checking local files — started 2 min ago, as syncing started");
    assert!(status.ages);
}

#[test]
fn an_unknown_state_is_offline() {
    let mut record = record(Reason::UpToDate);
    record.folder.overall_state = None;
    assert_eq!(AccountStatus::of(&record, NOW).state, State::Offline);
}

#[test]
fn under_what_needs_attention_the_line_says_what_the_sync_is_doing() {
    let mut record = record(Reason::Conflicts);
    record.conflict_count = 1;
    record.folder.last_checked = NOW - 20;
    record.folder.sync_reason = Some(Reason::UpToDate);
    let status = AccountStatus::of(&record, NOW);
    assert_eq!((status.headline.as_str(), status.detail.as_str()), ("Needs your attention", "Up to date · checked 20 s ago"));
    assert_eq!(status.text, "Up to date · checked 20 s ago");
    assert_eq!(status.action, Action::None);

    // The button ends the pause the folder is in too.
    record.folder.sync_reason = Some(Reason::Paused);
    let status = AccountStatus::of(&record, NOW);
    assert_eq!(status.detail, "Paused until you resume · checked 20 s ago");
    assert_eq!(status.action, Action::Resume);
    record.folder.sync_reason = Some(Reason::HeldBack);
    record.folder.held_back = "metered".into();
    let status = AccountStatus::of(&record, NOW);
    assert_eq!(status.detail, "Paused: metered connection · checked 20 s ago");
    assert_eq!(status.action, Action::SyncAnyway);

    // OneDrive's wait and the first listing say how long and how far, with no check's time.
    record.folder.sync_reason = Some(Reason::Throttled);
    record.transfers.retry_after = 125;
    let status = AccountStatus::of(&record, NOW);
    assert_eq!((status.detail.as_str(), status.text.as_str()), ("OneDrive asked to wait", "OneDrive asked to wait: 2 min left"));
    assert!(!status.ages);
    record.folder.sync_reason = Some(Reason::Listing);
    record.folder.items_listed = 500;
    let status = AccountStatus::of(&record, NOW);
    assert_eq!(status.detail, "Getting your OneDrive ready");
    assert_eq!(status.text, "Getting your OneDrive ready: 500 items so far");
}

/// A Google Drive account says Google Drive where a OneDrive account says OneDrive.
#[test]
fn a_google_drive_account_names_google_drive() {
    let google = |reason: Reason| {
        let mut record = record(reason);
        record.account.service = CloudService::GoogleDrive;
        record
    };
    assert_eq!(AccountStatus::of(&google(Reason::SignedOut), NOW).headline, "Signed out of Google Drive");
    assert_eq!(AccountStatus::of(&google(Reason::Unreachable), NOW).headline, "Can't reach Google Drive");
    let mut full = google(Reason::QuotaFull);
    full.queue.space_waiting_count = 2;
    assert_eq!(AccountStatus::of(&full, NOW).attention, "Google Drive is full: 2 files wait for space");
}

/// The removals that wait for an answer are said as what they are, beside what can't upload.
#[test]
fn removals_that_wait_are_said_apart_from_what_cannot_upload() {
    let mut record = record(Reason::Blocked);
    record.queue.blocked_count = 12;
    record.queue.removals_to_confirm = vec![k1drive_dbus::rows::RemovalsToConfirm { path: "/h/OneDrive/Trips".into(), count: 12 }];
    let status = AccountStatus::of(&record, NOW);
    assert_eq!((status.attention.as_str(), status.issues_line.as_str()), ("12 items removed in shared folders wait for your answer", "12 items removed in shared folders wait for your answer"));
    record.queue.blocked_count = 13;
    let status = AccountStatus::of(&record, NOW);
    assert_eq!(status.issues_line, "1 change can't upload · 12 items removed in shared folders wait for your answer");
}
