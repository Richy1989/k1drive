use std::time::{Duration, Instant};

use k1drive_dbus::overall::{Overall, Reason, State};
use k1drive_dbus::rows::{Conflict, Event, FreedSpace, KeptBackFiles, KeptBackReason, Transfer};
use k1drive_text::CloudService;
use zbus::{OwnedObjectPath, Variant};

use super::*;
use crate::account_connection::{AccountCall, AccountEvent, CallError, UnsentPurpose, SYNC_INTERFACES};
use crate::app_registration::AppRegistration;
use crate::properties::testing::of;

const PATH: &str = "/io/github/kartas39/K1Drive/Accounts/0123456789ab";

fn record() -> AccountRecord {
    AccountRecord::new(OwnedObjectPath::try_from(PATH).unwrap())
}

/// A record whose first round of reads all answered.
fn available() -> AccountRecord {
    let mut record = record();
    record.fetch();
    record.apply(AccountEvent::AccountFetched { then_mode_call: None, properties: Ok(of([("State", Variant::from(SIGNED_IN))])) });
    record.apply(fetched(1, &[]));
    record
}

fn fetched(round: u64, folder: &[(&'static str, Variant<'static>)]) -> AccountEvent {
    let interfaces = SYNC_INTERFACES
        .iter()
        .map(|interface| {
            let properties = if *interface == k1drive_dbus::FOLDER_INTERFACE_NAME { of(folder.iter().cloned()) } else { of([]) };
            ((*interface).to_owned(), Some(properties))
        })
        .collect();
    AccountEvent::SyncFetched { round, interfaces }
}

fn changed(interface: &str, pairs: impl IntoIterator<Item = (&'static str, Variant<'static>)>) -> AccountEvent {
    AccountEvent::Changed { interface: interface.to_owned(), properties: of(pairs), invalidated: false }
}

fn event(at: i64, path: &str) -> Event {
    Event { at, kind: "downloaded".into(), path: path.into(), detail: String::new() }
}

#[test]
fn the_id_is_the_last_element_and_the_label_falls_back_to_it() {
    let mut record = record();
    assert_eq!(record.id, "0123456789ab");
    assert_eq!(record.label(), "0123456789ab");
    record.apply(changed(k1drive_dbus::ACCOUNT_INTERFACE_NAME, [("Label", Variant::from("Work"))]));
    assert_eq!(record.label(), "Work");
}

#[test]
fn the_space_is_read_with_the_word_of_a_drive_with_no_limit() {
    let mut record = record();
    let space = [("QuotaUsed", Variant::from(5_u64)), ("QuotaTotal", Variant::from(0_u64)), ("QuotaState", Variant::from("unlimited"))];
    record.apply(changed(k1drive_dbus::ACCOUNT_INTERFACE_NAME, space));
    assert_eq!((record.account.quota_used, record.account.quota_total, record.account.quota_state.as_str()), (5, 0, "unlimited"));
}

#[test]
fn fetching_reads_the_account_and_each_interface_of_its_folder() {
    let mut record = record();
    let effects = record.fetch();
    assert_eq!(effects.calls, vec![AccountCall::FetchAccount { then_mode_call: None }, AccountCall::FetchSync { round: 1 }]);
}

#[test]
fn every_interface_answering_makes_the_folder_available_and_loads_its_lists() {
    let mut record = record();
    record.fetch();
    let effects = record.apply(fetched(1, &[("Path", Variant::from("/home/u/OneDrive"))]));
    assert!(record.sync_available);
    assert_eq!(record.folder.path, "/home/u/OneDrive");
    assert_eq!(effects.calls, vec![AccountCall::Recent, AccountCall::Conflicts]);
}

#[test]
fn one_interface_failing_leaves_the_folder_unavailable() {
    let mut record = record();
    record.fetch();
    let AccountEvent::SyncFetched { round, mut interfaces } = fetched(1, &[]) else { unreachable!() };
    interfaces[2].1 = None;
    let effects = record.apply(AccountEvent::SyncFetched { round, interfaces });
    assert!(!record.sync_available);
    assert!(effects.calls.is_empty());
}

/// A new folder read in a round where another interface failed still loads its activity: the
/// load counted is sent, so the events that come meanwhile are not held back for good.
#[test]
fn a_new_folder_read_in_a_failed_round_still_loads_its_activity() {
    let mut record = available();
    record.fetch();
    let AccountEvent::SyncFetched { round, mut interfaces } = fetched(2, &[("Path", Variant::from("/home/u/Other"))]) else { unreachable!() };
    let other = interfaces.iter().position(|(interface, _)| interface != k1drive_dbus::FOLDER_INTERFACE_NAME).unwrap();
    interfaces[other].1 = None;
    let effects = record.apply(AccountEvent::SyncFetched { round, interfaces });
    assert!(!record.sync_available);
    assert!(effects.calls.contains(&AccountCall::Recent), "{:?}", effects.calls);
}

/// A new folder read in a round that succeeds loads the lists once: every load counted is one
/// sent, so the events that come meanwhile are let go when it is answered.
#[test]
fn a_new_folder_read_in_a_round_loads_the_lists_once() {
    let mut record = available();
    let loads = record.activity_loads;
    record.fetch();
    let effects = record.apply(fetched(2, &[("Path", Variant::from("/home/u/Other"))]));
    assert_eq!(effects.calls, vec![AccountCall::Recent, AccountCall::Conflicts]);
    assert_eq!(record.activity_loads, loads + 1);
}

#[test]
fn an_older_round_gives_its_values_but_does_not_decide() {
    let mut record = record();
    record.fetch();
    record.fetch();
    record.apply(fetched(1, &[("Path", Variant::from("/old"))]));
    assert_eq!(record.folder.path, "/old");
    assert!(!record.sync_available);
    record.apply(fetched(2, &[("Path", Variant::from("/new"))]));
    assert!(record.sync_available);
}

#[test]
fn a_new_folder_clears_the_error_and_loads_the_lists_again() {
    let mut record = available();
    record.sync_error = "refused".into();
    let effects = record.apply(changed(k1drive_dbus::FOLDER_INTERFACE_NAME, [("Path", Variant::from("/home/u/Other"))]));
    assert!(record.sync_error.is_empty());
    assert_eq!(effects.calls, vec![AccountCall::Recent, AccountCall::Conflicts]);
}

#[test]
fn a_new_conflict_count_loads_the_conflicts() {
    let mut record = available();
    let effects = record.apply(changed(k1drive_dbus::CONFLICTS_INTERFACE_NAME, [("Count", Variant::from(2u32))]));
    assert_eq!(effects.calls, vec![AccountCall::Conflicts]);
}

#[test]
fn invalidated_properties_are_read_again() {
    let mut record = available();
    let effects = record.apply(AccountEvent::Changed {
        interface: k1drive_dbus::TRANSFERS_INTERFACE_NAME.into(),
        properties: of([]),
        invalidated: true,
    });
    assert_eq!(effects.calls, vec![AccountCall::FetchSync { round: 2 }]);
}

#[test]
fn overall_transfers_and_the_reserve_are_read() {
    let mut record = available();
    record.apply(changed(
        k1drive_dbus::FOLDER_INTERFACE_NAME,
        [
            ("Overall", Variant::from(Overall { state: "syncing".into(), reason: "transferring".into() })),
            ("SyncReason", Variant::from("transferring")),
            ("FreeSpaceReserve", Variant::from(500_000u64)),
        ],
    ));
    record.apply(changed(
        k1drive_dbus::TRANSFERS_INTERFACE_NAME,
        [("Downloads", Variant::from(vec![Transfer { id: 0, path: "/a".into(), done: 1, total: 2 }])), ("PoolSize", Variant::from(8u32))],
    ));
    assert_eq!((record.folder.overall_state, record.folder.overall_reason), (Some(State::Syncing), Some(Reason::Transferring)));
    assert_eq!(record.folder.sync_reason, Some(Reason::Transferring));
    assert_eq!(record.folder.free_space_reserve, FREE_SPACE_RESERVE_LIMIT);
    assert_eq!(record.transfers.downloads.len(), 1);
    assert_eq!(record.transfers.pool_size, 8);
}

#[test]
fn the_service_gone_clears_what_moves_and_keeps_the_pool_size() {
    let mut record = available();
    record.apply(changed(
        k1drive_dbus::TRANSFERS_INTERFACE_NAME,
        [
            ("Downloads", Variant::from(vec![Transfer { id: 0, path: "/a".into(), done: 1, total: 2 }])),
            ("DownloadSpeed", Variant::from(100u64)),
            ("PoolSize", Variant::from(8u32)),
        ],
    ));
    record.not_uploaded.known = true;
    record.service_gone();
    assert!(!record.available());
    assert!(record.transfers.downloads.is_empty());
    assert_eq!(record.transfers.download_speed, 0);
    assert_eq!(record.transfers.pool_size, 8);
    assert!(!record.not_uploaded.known);
}

#[test]
fn two_way_sync_waits_in_the_browser_until_the_mode_turns() {
    let mut record = available();
    let effects = record.set_mode(READ_WRITE, false);
    assert_eq!(effects.calls, vec![AccountCall::SetMode { mode: READ_WRITE.into(), force: false, call: 1 }]);
    assert_eq!(record.switching_to, READ_WRITE);
    let effects =
        record.apply(AccountEvent::ModeSet { call: 1, mode: READ_WRITE.into(), answer: Ok("https://login.example/x".into()) });
    assert_eq!(effects.open.as_deref(), Some("https://login.example/x"));
    assert_eq!(effects.calls, vec![AccountCall::FetchAccount { then_mode_call: Some(1) }]);
    assert!(record.mode_sign_in_pending());
    // Read again while the browser waits: the switch goes on.
    record.apply(AccountEvent::AccountFetched { then_mode_call: Some(1), properties: Ok(of([])) });
    assert!(record.mode_sign_in_pending());
    record.apply(changed(k1drive_dbus::ACCOUNT_INTERFACE_NAME, [("Mode", Variant::from(READ_WRITE))]));
    assert!(record.switching_to.is_empty());
    assert!(record.sign_in_url.is_empty());
}

#[test]
fn two_way_sync_ends_on_a_last_error() {
    let mut record = available();
    record.set_mode(READ_WRITE, false);
    record.apply(AccountEvent::ModeSet { call: 1, mode: READ_WRITE.into(), answer: Ok("https://x".into()) });
    record.apply(changed(k1drive_dbus::ACCOUNT_INTERFACE_NAME, [("LastError", Variant::from("denied"))]));
    assert!(record.switching_to.is_empty());
}

#[test]
fn a_switch_needing_no_sign_in_ends_once_read_again() {
    let mut record = available();
    record.set_mode(READ_ONLY, false);
    let effects = record.apply(AccountEvent::ModeSet { call: 1, mode: READ_ONLY.into(), answer: Ok(String::new()) });
    assert!(effects.open.is_none());
    record.apply(AccountEvent::AccountFetched { then_mode_call: Some(1), properties: Ok(of([])) });
    assert!(record.switching_to.is_empty());
}

#[test]
fn a_refused_switch_says_why() {
    let mut record = available();
    record.set_mode(READ_WRITE, false);
    let error = CallError { name: "io.github.kartas39.K1Drive.Error.NotSignedIn".into(), message: "no".into(), values: Default::default() };
    record.apply(AccountEvent::ModeSet { call: 1, mode: READ_WRITE.into(), answer: Err(error) });
    assert!(record.switching_to.is_empty());
    assert!(record.account_error.starts_with("This account is not signed in."));
}

#[test]
fn the_answer_to_an_older_switch_is_dropped() {
    let mut record = available();
    record.set_mode(READ_WRITE, false);
    record.set_mode(READ_ONLY, false);
    let effects = record.apply(AccountEvent::ModeSet { call: 1, mode: READ_WRITE.into(), answer: Ok("https://x".into()) });
    assert_eq!(effects, Effects::default());
    assert_eq!(record.switching_to, READ_ONLY);
}

#[test]
fn cancel_ends_a_switch_waiting_in_the_browser() {
    let mut record = available();
    assert_eq!(record.cancel_mode_switch(), Effects::default());
    record.set_mode(READ_WRITE, false);
    record.apply(AccountEvent::ModeSet { call: 1, mode: READ_WRITE.into(), answer: Ok("https://x".into()) });
    let effects = record.cancel_mode_switch();
    assert_eq!(effects.calls, vec![AccountCall::CancelSignIn]);
    assert!(record.switching_to.is_empty());
    // Its answer comes too late.
    record.apply(AccountEvent::AccountFetched { then_mode_call: Some(1), properties: Ok(of([])) });
    assert!(record.switching_to.is_empty());
}

#[test]
fn the_service_gone_ends_a_switch() {
    let mut record = available();
    record.set_mode(READ_WRITE, false);
    record.service_gone();
    assert!(record.switching_to.is_empty());
    assert_eq!(record.account_error, "The switch to two-way sync stopped: the K1Drive service stopped. Turn it on again.");
}

/// Sign In Again, asked or waiting in the browser, ends with the service, and says so; the
/// page of a service that has left is dropped, opens nothing and shows no card, and Sign In
/// Again can be asked again.
#[test]
fn the_service_gone_ends_a_sign_in_and_says_so() {
    let said = "The sign-in stopped: the K1Drive service stopped. Sign in again.";
    let mut record = available();
    record.sign_in();
    record.apply(AccountEvent::SignInUrl(Ok("https://login".into())));
    assert_eq!(record.browser_sign_in(), Some(BrowserSignIn::Again));
    record.service_gone();
    assert_eq!((record.browser_sign_in(), record.account_error.as_str()), (None, said));

    let mut record = available();
    record.sign_in();
    record.service_gone();
    assert_eq!(record.account_error, said);
    assert_eq!(record.apply(AccountEvent::SignInUrl(Ok("https://login".into()))), Effects::default());
    assert_eq!((record.browser_sign_in(), record.account_error.as_str()), (None, said));
    record.account_available = true;
    assert_eq!(record.sign_in().calls, vec![AccountCall::BeginSignIn]);

    // The consent to reach all files, and nothing asked: nothing said.
    let mut record = available();
    ask_all_files(&mut record, Ok("https://all"));
    record.service_gone();
    assert!(!record.asking_all_files() && record.sign_in_url.is_empty());
    assert_eq!(record.account_error, "Access to files shared with you was not allowed: the K1Drive service stopped. Allow it again.");

    let mut record = available();
    record.service_gone();
    assert_eq!(record.account_error, "");
}

#[test]
fn modes_refused_otherwise_name_the_mode_and_the_message() {
    let error = CallError { name: "io.github.kartas39.K1Drive.Error.Failed".into(), message: "no drive".into(), values: Default::default() };
    assert_eq!(mode_refusal_text(READ_WRITE, &error, CloudService::OneDrive), "Two-way sync was not turned on: no drive");
    assert_eq!(mode_refusal_text(READ_ONLY, &error, CloudService::OneDrive), "Read-only was not turned on: no drive");
    let error = CallError { name: "io.github.kartas39.K1Drive.Error.ModeNotGranted".into(), message: String::new(), values: Default::default() };
    assert!(mode_refusal_text(READ_WRITE, &error, CloudService::OneDrive).starts_with("This account's sign-in does not allow"));
}

#[test]
fn sign_in_again_opens_its_page_and_the_page_goes_when_signing_in_ends() {
    let mut record = available();
    assert_eq!(record.sign_in().calls, vec![AccountCall::BeginSignIn]);
    let effects = record.apply(AccountEvent::SignInUrl(Ok("https://login".into())));
    assert_eq!(effects.open.as_deref(), Some("https://login"));
    record.apply(changed(k1drive_dbus::ACCOUNT_INTERFACE_NAME, [("State", Variant::from(SIGNING_IN))]));
    assert_eq!(record.sign_in_url, "https://login");
    record.apply(changed(k1drive_dbus::ACCOUNT_INTERFACE_NAME, [("State", Variant::from(SIGNED_IN))]));
    assert!(record.sign_in_url.is_empty());
}

#[test]
fn a_refused_call_is_the_error_and_the_next_call_clears_it() {
    let mut record = available();
    record.apply(AccountEvent::AccountCallDone(Err("taken".into())));
    assert_eq!(record.account_error, "taken");
    record.set_label("  Home ");
    assert!(record.account_error.is_empty());
    record.apply(AccountEvent::SyncCallDone(Err("busy".into())));
    assert_eq!(record.sync_error, "busy");
    // Reading the skipped list again leaves an error not seen yet.
    record.load_skipped();
    assert_eq!(record.sync_error, "busy");
    record.pause(3600);
    assert!(record.sync_error.is_empty());
}

#[test]
fn a_label_is_sent_trimmed() {
    let mut record = available();
    assert_eq!(record.set_label("  Home ").calls, vec![AccountCall::SetLabel("Home".into())]);
}

#[test]
fn an_event_signalled_while_recent_is_on_its_way_is_kept_once() {
    let mut record = available();
    // The first load is on its way: an event comes, and the answer has it too.
    record.apply(AccountEvent::ActivityAdded(event(20, "/b")));
    record.apply(AccountEvent::ActivityAdded(event(30, "/c")));
    record.apply(AccountEvent::Recent(Ok(vec![event(20, "/b"), event(10, "/a")])));
    let paths: Vec<&str> = record.activity.iter().map(|event| event.path.as_str()).collect();
    assert_eq!(paths, ["/c", "/b", "/a"]);
    // Signalled twice: listed once.
    record.apply(AccountEvent::ActivityAdded(event(30, "/c")));
    assert_eq!(record.activity.len(), 3);
}

#[test]
fn conflicts_are_newest_first_each_copy_once() {
    let mut record = available();
    let conflict = |at, kept: &str| Conflict { at, original: "/o".into(), kept: kept.into(), how: "copy".into() };
    record.apply(AccountEvent::Conflicts(Ok(vec![conflict(1, "/k1"), conflict(3, "/k2"), conflict(2, "/k1")])));
    let kept: Vec<&str> = record.conflicts.iter().map(|conflict| conflict.kept.as_str()).collect();
    assert_eq!(kept, ["/k2", "/k1"]);
    assert_eq!(record.conflicts_total, 2);
    assert_eq!(record.conflicts[1].at, 2);
}

/// A conflict leaves the list as it is dismissed: a second press asks nothing. Either answer
/// reads the list again, which brings back one that could not be dismissed.
#[test]
fn a_conflict_is_dismissed_once_and_the_list_read_again() {
    let mut record = available();
    let conflict = |kept: &str| Conflict { at: 1, original: "/o".into(), kept: kept.into(), how: "copy".into() };
    record.apply(AccountEvent::Conflicts(Ok(vec![conflict("/k"), conflict("/l")])));
    assert_eq!(record.dismiss_conflict("/k").calls, vec![AccountCall::Dismiss("/k".into())]);
    assert_eq!((record.conflicts.len(), record.conflicts_total), (1, 1));
    assert_eq!(record.dismiss_conflict("/k"), Effects::default());
    assert_eq!(record.apply(AccountEvent::Dismissed(Ok(()))).calls, vec![AccountCall::Conflicts]);
    record.dismiss_conflict("/l");
    assert_eq!(record.apply(AccountEvent::Dismissed(Err("refused".into()))).calls, vec![AccountCall::Conflicts]);
    assert_eq!(record.sync_error, "refused");
}

/// Sign In Again pressed twice before it answers asks once: the second would be refused.
#[test]
fn sign_in_again_is_asked_once_until_it_answers() {
    let mut record = available();
    assert_eq!(record.sign_in().calls, vec![AccountCall::BeginSignIn]);
    assert_eq!(record.sign_in(), Effects::default());
    record.apply(AccountEvent::SignInUrl(Err("no browser".into())));
    assert_eq!(record.sign_in().calls, vec![AccountCall::BeginSignIn]);
}

#[test]
fn freeing_up_says_what_it_did() {
    let mut record = available();
    assert_eq!(record.free_up_space().calls, vec![AccountCall::FreeUpSpace]);
    assert_eq!(record.free_up_space(), Effects::default());
    record.apply(AccountEvent::FreedUp(Ok(FreedSpace { files: 0, bytes: 0 })));
    assert_eq!(record.free_up_result, "Nothing was freed up.");
    record.free_up_space();
    record.apply(AccountEvent::FreedUp(Ok(FreedSpace { files: 1, bytes: 1536 })));
    assert_eq!(record.free_up_result, "Freed 1 file (1.50 KiB).");
    record.free_up_space();
    record.apply(AccountEvent::FreedUp(Ok(FreedSpace { files: 3, bytes: 1024 })));
    assert_eq!(record.free_up_result, "Freed 3 files (1.00 KiB).");
    record.free_up_space();
    record.apply(AccountEvent::FreedUp(Err("busy".into())));
    assert_eq!(record.free_up_result, "Could not free up space: busy");
}

#[test]
fn what_is_kept_back_is_read_at_most_once_a_second() {
    let mut record = available();
    let start = Instant::now();
    record.set_files_shown("too-big", true);
    let effects = record.load_not_uploaded(start);
    assert_eq!(effects.calls, vec![AccountCall::NotUploadedSummary, AccountCall::NotUploadedFiles("too-big".into())]);
    assert!(record.load_not_uploaded(start + Duration::from_millis(300)).calls.is_empty());
    assert!(record.tick(start + Duration::from_millis(600)).calls.is_empty());
    let effects = record.tick(start + Duration::from_millis(1000));
    assert_eq!(effects.calls[0], AccountCall::NotUploadedSummary);
    assert!(record.tick(start + Duration::from_millis(2500)).calls.is_empty());
}

#[test]
fn the_summary_drops_the_files_of_a_reason_gone_and_counts_what_cannot_upload() {
    let mut record = available();
    let files = KeptBackFiles { items: Vec::new(), total: 0 };
    record.apply(AccountEvent::NotUploadedFiles("gone".into(), Ok(files.clone())));
    record.apply(AccountEvent::NotUploadedFiles("forbidden".into(), Ok(files)));
    let row = |group: &str, reason: &str, bytes| KeptBackReason { group: group.into(), reason: reason.into(), count: 1, bytes };
    record.apply(AccountEvent::NotUploadedSummary(Ok(vec![
        row("one-action", "forbidden", 10),
        row("per-file", "invalid-name", 5),
        row("waiting", "waiting-for-space", 100),
    ])));
    assert!(record.not_uploaded.known);
    assert_eq!(record.not_uploaded.blocked_bytes, 15);
    assert!(record.not_uploaded.files.contains_key("forbidden"));
    assert!(!record.not_uploaded.files.contains_key("gone"));
}

#[test]
fn ignore_patterns_are_added_once_and_removed() {
    let mut record = available();
    record.apply(changed(k1drive_dbus::FOLDER_INTERFACE_NAME, [("IgnorePatterns", Variant::from(vec!["*.tmp".to_owned()]))]));
    assert_eq!(record.add_ignore_pattern(" *.tmp "), Effects::default());
    assert_eq!(record.add_ignore_pattern("  "), Effects::default());
    assert_eq!(
        record.add_ignore_pattern(" *.bak ").calls,
        vec![AccountCall::SetIgnorePatterns(vec!["*.tmp".into(), "*.bak".into()])]
    );
    assert_eq!(record.remove_ignore_pattern("*.tmp").calls, vec![AccountCall::SetIgnorePatterns(Vec::new())]);
    assert_eq!(record.remove_ignore_pattern("*.none"), Effects::default());
}

#[test]
fn forgetting_then_registering_registers_once_forgotten() {
    let mut record = available();
    assert_eq!(record.move_to("/new".into()).calls, vec![AccountCall::Unregister { register: "/new".into() }]);
    let effects = record.apply(AccountEvent::Unregistered { register: "/new".into(), answer: Ok(()) });
    assert_eq!(effects.calls, vec![AccountCall::Register("/new".into())]);
    let effects = record.apply(AccountEvent::Unregistered { register: "/new".into(), answer: Err("no".into()) });
    assert!(effects.calls.is_empty());
    assert_eq!(record.sync_error, "no");
}

#[test]
fn the_unsent_count_is_zero_until_read() {
    let mut record = available();
    record.unsent.insert(UnsentPurpose::Prompt, 5);
    assert_eq!(record.read_unsent(UnsentPurpose::Prompt).calls, vec![AccountCall::UnsentCount(UnsentPurpose::Prompt)]);
    assert_eq!(record.unsent[&UnsentPurpose::Prompt], 0);
    record.apply(AccountEvent::UnsentCount(UnsentPurpose::Prompt, Some(3)));
    assert_eq!(record.unsent[&UnsentPurpose::Prompt], 3);
}

/// Read again while the queue moves: one read at a time, and one more once it answers, so the
/// last answer is the newest; a count that could not be read leaves what was said.
#[test]
fn the_unsent_count_is_read_one_at_a_time_and_kept_when_not_read() {
    let mut record = available();
    let call = vec![AccountCall::UnsentCount(UnsentPurpose::Prompt)];
    assert_eq!(record.read_unsent(UnsentPurpose::Prompt).calls, call);
    assert!(record.read_unsent_again(UnsentPurpose::Prompt).calls.is_empty());
    assert!(record.read_unsent_again(UnsentPurpose::Prompt).calls.is_empty());
    assert_eq!(record.apply(AccountEvent::UnsentCount(UnsentPurpose::Prompt, Some(3))).calls, call);
    assert!(record.apply(AccountEvent::UnsentCount(UnsentPurpose::Prompt, None)).calls.is_empty());
    assert_eq!(record.unsent[&UnsentPurpose::Prompt], 3);
    assert_eq!(record.read_unsent_again(UnsentPurpose::Prompt).calls, call);
    record.apply(AccountEvent::UnsentCount(UnsentPurpose::Prompt, Some(0)));
    assert_eq!(record.unsent[&UnsentPurpose::Prompt], 0);
}

#[test]
fn the_web_page_is_opened_and_a_refusal_shown() {
    let mut record = available();
    assert_eq!(record.open_on_web(), Effects::default());
    record.apply(changed(k1drive_dbus::FOLDER_INTERFACE_NAME, [("Path", Variant::from("/home/u/OneDrive"))]));
    assert_eq!(record.open_on_web().calls, vec![AccountCall::WebUrl("/home/u/OneDrive".into())]);
    assert_eq!(record.apply(AccountEvent::WebUrl(Ok("https://onedrive".into()))).open.as_deref(), Some("https://onedrive"));
    record.apply(AccountEvent::WebUrl(Err("NotSignedIn".into())));
    assert_eq!(record.sync_error, "NotSignedIn");
}

#[test]
fn files_moving_keep_the_order_they_were_first_seen_in() {
    let row = |id: u64, path: &str, done: u64| Transfer { id, path: path.into(), done, total: 10 };
    let mut shown = vec![row(1, "/a", 1), row(2, "/b", 1)];
    in_seen_order(&mut shown, vec![row(3, "/c", 0), row(2, "/b", 5)]);
    assert_eq!(shown, vec![row(2, "/b", 5), row(3, "/c", 0)]);
    // Renamed while it moves: the same transfer, in its place.
    in_seen_order(&mut shown, vec![row(3, "/c", 1), row(2, "/renamed", 6)]);
    assert_eq!(shown, vec![row(2, "/renamed", 6), row(3, "/c", 1)]);
}

const OWN: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

fn own() -> AppRegistration {
    AppRegistration { client_id: OWN.into(), tenant: "contoso.onmicrosoft.com".into(), secret: String::new(), ..AppRegistration::default() }
}

/// Asks for a change of app registration to `to`, and answers it with `url`.
fn change(record: &mut AccountRecord, to: &AppRegistration, url: Result<&str, &str>) -> Effects {
    let call = match record.set_app_registration(to).calls.as_slice() {
        [AccountCall::SetAppRegistration { call, .. }] => *call,
        calls => panic!("{calls:?}"),
    };
    record.apply(AccountEvent::AppRegistrationSet { call, answer: url.map(str::to_owned).map_err(str::to_owned) })
}

/// Asks for a switch to `mode`, and answers it with the page of its sign-in.
fn switch(record: &mut AccountRecord, mode: &str) {
    let call = match record.set_mode(mode, false).calls.as_slice() {
        [AccountCall::SetMode { call, .. }] => *call,
        calls => panic!("{calls:?}"),
    };
    record.apply(AccountEvent::ModeSet { call, mode: mode.into(), answer: Ok("https://mode".into()) });
}

/// A change of app registration opens its sign-in and waits for it, as the command line does:
/// until ClientId and Tenant are the new ones, LastError says why not, the account is signed
/// out, or it is given up. What it asked for is what the dialog opens with until a change goes
/// through.
#[test]
fn a_change_of_app_registration_waits_for_its_sign_in() {
    let mut record = available();
    assert_eq!(record.registration_to_edit(), &AppRegistration::default());

    // Refused in the browser: LastError says why, and the registration stays. Asked for, it is
    // under way before its answer comes; trimmed, as the daemon trims it.
    let typed = AppRegistration { client_id: format!(" {OWN}"), tenant: "contoso.onmicrosoft.com ".into(), secret: String::new(), ..AppRegistration::default() };
    let effects = record.set_app_registration(&typed);
    assert_eq!(
        effects.calls,
        vec![AccountCall::SetAppRegistration { client_id: OWN.into(), tenant: "contoso.onmicrosoft.com".into(), call: 1 }]
    );
    assert!(record.changing_registration());
    assert!(!record.registration_sign_in_pending());
    let effects = record.apply(AccountEvent::AppRegistrationSet { call: 1, answer: Ok("https://login.example/x".into()) });
    assert_eq!(effects.open.as_deref(), Some("https://login.example/x"));
    assert_eq!(effects.calls, vec![AccountCall::FetchAccount { then_mode_call: None }]);
    assert!(record.registration_sign_in_pending());
    assert!(record.changing_to_own_registration());
    // Read again while the browser waits, with LastError cleared: the change goes on.
    record.apply(AccountEvent::AccountFetched { then_mode_call: None, properties: Ok(of([("LastError", Variant::from(""))])) });
    assert!(record.registration_sign_in_pending());
    record.apply(changed(k1drive_dbus::ACCOUNT_INTERFACE_NAME, [("LastError", Variant::from("another OneDrive"))]));
    assert!(!record.changing_registration());
    assert!(record.sign_in_url.is_empty());
    assert_eq!(record.registration_to_edit(), &own());

    // Given up here: the daemon's sign-in is cancelled.
    change(&mut record, &own(), Ok("https://x"));
    assert_eq!(record.cancel_registration_change().calls, vec![AccountCall::CancelSignIn]);
    assert!(!record.changing_registration());
    assert!(record.sign_in_url.is_empty());
    assert_eq!(record.cancel_registration_change(), Effects::default());

    // Signed out meanwhile: the sign-out gave it up.
    change(&mut record, &own(), Ok("https://x"));
    record.apply(changed(k1drive_dbus::ACCOUNT_INTERFACE_NAME, [("State", Variant::from("signed-out"))]));
    assert!(!record.changing_registration());
    assert!(record.sign_in_url.is_empty());
    record.apply(changed(k1drive_dbus::ACCOUNT_INTERFACE_NAME, [("State", Variant::from(SIGNED_IN))]));

    // Through: the new registration, and the dialog opens with it.
    change(&mut record, &own(), Ok("https://x"));
    record.apply(changed(
        k1drive_dbus::ACCOUNT_INTERFACE_NAME,
        [("ClientId", Variant::from(OWN)), ("Tenant", Variant::from("contoso.onmicrosoft.com")), ("AppRegistrationChanges", Variant::from(1u64))],
    ));
    assert_eq!(record.account.registration, own());
    assert!(!record.changing_registration());
    assert!(record.sign_in_url.is_empty());
    assert_eq!(record.registration_to_edit(), &own());

    // The registration it has already: no sign-in. A refused call says so.
    assert_eq!(change(&mut record, &own(), Ok("")), Effects::default());
    assert!(!record.changing_registration());
    change(&mut record, &AppRegistration { client_id: "bad".into(), tenant: String::new(), secret: String::new(), ..AppRegistration::default() }, Err("invalid client ID"));
    assert!(!record.changing_registration());
    assert_eq!(record.account_error, "The app registration was not changed: invalid client ID");
}

/// Asks for the consent to reach all files, and answers it with `url`.
fn ask_all_files(record: &mut AccountRecord, url: Result<&str, &str>) -> Effects {
    let call = match record.ask_all_files_consent().calls.as_slice() {
        [AccountCall::BeginAllFilesConsent { call }] => *call,
        calls => panic!("{calls:?}"),
    };
    record.apply(AccountEvent::AllFilesConsentBegun { call, answer: url.map(str::to_owned).map_err(str::to_owned) })
}

/// The consent to reach all files opens its sign-in and waits for it, as the command line does:
/// until `AllFilesConsent` says given, LastError says why not, the account is signed out, or it
/// is given up. One needed no more is read again, to show why.
#[test]
fn the_consent_to_reach_all_files_waits_for_its_sign_in() {
    let mut record = available();
    record.apply(changed(k1drive_dbus::ACCOUNT_INTERFACE_NAME, [("AllFilesConsent", Variant::from(ALL_FILES_NOT_GIVEN))]));
    assert_eq!(record.account.all_files_consent, ALL_FILES_NOT_GIVEN);

    // Refused in the browser: LastError says why, and the consent stays not given.
    let effects = ask_all_files(&mut record, Ok("https://login.example/all"));
    assert_eq!(effects.open.as_deref(), Some("https://login.example/all"));
    assert_eq!(effects.calls, vec![AccountCall::FetchAccount { then_mode_call: None }]);
    assert!(record.asking_all_files() && record.all_files_sign_in_pending());
    record.apply(AccountEvent::AccountFetched { then_mode_call: None, properties: Ok(of([("LastError", Variant::from(""))])) });
    assert!(record.all_files_sign_in_pending(), "LastError cleared: it goes on");
    record.apply(changed(k1drive_dbus::ACCOUNT_INTERFACE_NAME, [("LastError", Variant::from("Need admin approval"))]));
    assert!(!record.asking_all_files() && record.sign_in_url.is_empty());

    // Given up here: the daemon's sign-in is cancelled.
    ask_all_files(&mut record, Ok("https://x"));
    assert_eq!(record.cancel_all_files_consent().calls, vec![AccountCall::CancelSignIn]);
    assert!(!record.asking_all_files() && record.sign_in_url.is_empty());
    assert_eq!(record.cancel_all_files_consent(), Effects::default());

    // Signed out meanwhile.
    ask_all_files(&mut record, Ok("https://x"));
    record.apply(changed(k1drive_dbus::ACCOUNT_INTERFACE_NAME, [("State", Variant::from("signed-out"))]));
    assert!(!record.asking_all_files() && record.sign_in_url.is_empty());
    record.apply(changed(k1drive_dbus::ACCOUNT_INTERFACE_NAME, [("State", Variant::from(SIGNED_IN))]));

    // Through.
    ask_all_files(&mut record, Ok("https://x"));
    record.apply(changed(k1drive_dbus::ACCOUNT_INTERFACE_NAME, [("AllFilesConsent", Variant::from(ALL_FILES_GIVEN))]));
    assert!(!record.asking_all_files() && record.sign_in_url.is_empty());

    // Needed no more: read again. A refused call says so.
    assert_eq!(ask_all_files(&mut record, Ok("")).calls, vec![AccountCall::FetchAccount { then_mode_call: None }]);
    assert!(!record.asking_all_files());
    ask_all_files(&mut record, Err("not signed in"));
    assert!(!record.asking_all_files());
    assert_eq!(record.account_error, "Access to all files was not asked for: not signed in");

    // It takes the place of a switch to two-way that waits, and a change of app registration
    // takes its place; an answer come late is dropped.
    switch(&mut record, READ_WRITE);
    ask_all_files(&mut record, Ok("https://all"));
    assert!(record.switching_to.is_empty() && record.all_files_sign_in_pending());
    let call = match record.ask_all_files_consent().calls.as_slice() {
        [AccountCall::BeginAllFilesConsent { call }] => *call,
        calls => panic!("{calls:?}"),
    };
    change(&mut record, &own(), Ok("https://registration"));
    assert!(!record.asking_all_files() && record.registration_sign_in_pending());
    assert_eq!(record.apply(AccountEvent::AllFilesConsentBegun { call, answer: Ok("https://late".into()) }), Effects::default());
    assert_eq!(record.sign_in_url, "https://registration");
}

/// One sign-in of the account at a time: a change of app registration, a switch to two-way and
/// Sign In Again each give up the one waiting before them, and an answer to one given up is
/// dropped.
#[test]
fn one_sign_in_of_the_account_waits_at_a_time() {
    let mut record = available();
    switch(&mut record, READ_WRITE);
    assert!(record.mode_sign_in_pending());
    let call = match record.set_app_registration(&own()).calls.as_slice() {
        [AccountCall::SetAppRegistration { call, .. }] => *call,
        calls => panic!("{calls:?}"),
    };
    assert!(record.switching_to.is_empty());
    assert!(record.sign_in_url.is_empty());
    record.apply(AccountEvent::AppRegistrationSet { call, answer: Ok("https://registration".into()) });
    assert!(record.registration_sign_in_pending());

    switch(&mut record, READ_WRITE);
    assert!(!record.changing_registration());
    assert_eq!(record.sign_in_url, "https://mode");
    // The change's answer, come late, is dropped.
    assert_eq!(record.apply(AccountEvent::AppRegistrationSet { call, answer: Ok("https://late".into()) }), Effects::default());

    record.sign_in();
    record.apply(AccountEvent::SignInUrl(Ok("https://again".into())));
    assert!(record.switching_to.is_empty());
    assert_eq!(record.sign_in_url, "https://again");

    // A switch to read-only that waits for what is unsent is no sign-in, and stays.
    record.set_mode(READ_ONLY, false);
    record.set_app_registration(&own());
    assert_eq!(record.switching_to, READ_ONLY);
}

/// A Google Drive account signed in again with the client ID it has and another secret: the
/// registration the window sees stays, and the change ends when `AppRegistrationChanges` rises.
#[test]
fn a_google_drive_accounts_change_to_another_secret_ends_when_the_changes_rise() {
    let mut record = available();
    record.account.service = CloudService::GoogleDrive;
    record.account.registration.client_id = "1-x.apps.googleusercontent.com".into();
    record.account.registration_changes = 4;
    let to = AppRegistration { client_id: "1-x.apps.googleusercontent.com".into(), tenant: String::new(), secret: "GOCSPX-new".into(), ..AppRegistration::default() };
    let call = match record.set_app_registration(&to).calls.as_slice() {
        [AccountCall::SetAppRegistrationWithSecret { call, .. }] => *call,
        calls => panic!("{calls:?}"),
    };
    record.apply(AccountEvent::AppRegistrationSet { call, answer: Ok("https://accounts.example/x".into()) });
    assert!(record.registration_sign_in_pending());
    record.apply(changed(k1drive_dbus::ACCOUNT_INTERFACE_NAME, [("State", Variant::from(SIGNED_IN)), ("AppRegistrationChanges", Variant::from(5u64))]));
    assert!(!record.changing_registration());
    assert!(record.sign_in_url.is_empty());
}

#[test]
fn the_service_gone_ends_a_change_of_app_registration() {
    let mut record = available();
    change(&mut record, &own(), Ok("https://x"));
    record.service_gone();
    assert!(!record.changing_registration());
    assert!(record.sign_in_url.is_empty());
    assert_eq!(record.account_error, "The app registration was not changed: the K1Drive service stopped. Change it again.");
}

/// The removals of shared folders that wait: their items are read with what is kept back, and
/// the answer is the folder's.
#[test]
fn removals_that_wait_are_read_and_answered_by_shared_folder() {
    let mut record = available();
    let waiting = vec![RemovalsToConfirm { path: "/h/OneDrive/Trips".into(), count: 2 }];
    record.apply(changed(k1drive_dbus::UPLOAD_QUEUE_INTERFACE_NAME, [("RemovalsToConfirm", Variant::from(waiting.clone()))]));
    assert_eq!(record.queue.removals_to_confirm, waiting);
    assert_eq!(
        record.load_not_uploaded(Instant::now()).calls,
        vec![AccountCall::NotUploadedSummary, AccountCall::NotUploadedFiles("removal-not-confirmed".into())]
    );
    for answer in [RemovalsAnswer::Delete, RemovalsAnswer::Restore] {
        assert_eq!(
            record.answer_removals("/h/OneDrive/Trips", answer).calls,
            vec![AccountCall::AnswerRemovals { shared_folder: "/h/OneDrive/Trips".into(), answer }]
        );
    }
}
