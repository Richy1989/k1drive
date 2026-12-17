use zbus::zvariant::{OwnedObjectPath, Value};

use k1drive_dbus::overall::{Reason, State};

use super::*;
use crate::daemon_connection::DaemonEvent;
use crate::properties::testing::of;

const FIRST: &str = "/io/github/kartas39/K1Drive/Accounts/aaaaaaaaaaaa";
const SECOND: &str = "/io/github/kartas39/K1Drive/Accounts/bbbbbbbbbbbb";
const GIB: u64 = 1024 * 1024 * 1024;

fn list(paths: &[&str]) -> AccountList {
    let mut list = AccountList::new(String::new(), "1", "c");
    let paths: Vec<OwnedObjectPath> = paths.iter().map(|path| OwnedObjectPath::try_from(*path).unwrap()).collect();
    list.apply_daemon(DaemonEvent::Fetched(Ok(of([("List", Value::from(paths))]))));
    list
}

#[test]
fn a_onedrive_is_nearly_full_from_nine_tenths_and_full_at_its_total() {
    assert_eq!(quota_level(0, 0, false, false), QuotaLevel::Unknown);
    assert_eq!(quota_level(412 * GIB, 1024 * GIB, false, false), QuotaLevel::Normal);
    assert_eq!(quota_level(921 * GIB, 1024 * GIB, false, false), QuotaLevel::Normal, "just under nine tenths");
    assert_eq!(quota_level(922 * GIB, 1024 * GIB, false, false), QuotaLevel::NearlyFull);
    assert_eq!(quota_level(1024 * GIB, 1024 * GIB, false, false), QuotaLevel::Full);
    assert_eq!(quota_level(2 * GIB, 1024 * GIB, false, true), QuotaLevel::Full, "an upload found no room");
    assert_eq!(quota_level(0, 0, false, true), QuotaLevel::Full, "the daemon's word, with no total known yet");
    assert_eq!(quota_level(5 * GIB, 0, true, false), QuotaLevel::Unlimited, "a drive with no limit");
    assert_eq!(quota_level(5 * GIB, 0, true, true), QuotaLevel::Full, "the daemon's word holds there too");
}

#[test]
fn an_avatar_has_the_first_letters_and_a_colour_of_its_own() {
    assert_eq!(avatar("work").0, "W");
    assert_eq!(avatar("Anna Maria Berg").0, "AB");
    assert_eq!(avatar("").0, "");
    assert_eq!(avatar("Work").1, avatar("Work").1);
}

#[test]
fn every_account_says_its_state_what_needs_the_user_and_its_space() {
    let mut list = list(&[FIRST, SECOND]);
    let first = list.record_mut(FIRST).unwrap();
    first.account_available = true;
    first.sync_available = true;
    first.folder.path = "/home/u/OneDrive".into();
    first.account.label = "Family Photos".into();
    first.account.email = "ann@outlook.com".into();
    first.account.quota_used = 412 * GIB;
    first.account.quota_total = 1024 * GIB;
    first.folder.overall_state = Some(State::Warning);
    first.folder.overall_reason = Some(Reason::Conflicts);
    first.conflict_count = 2;
    first.queue.blocked_count = 1;

    let summaries = summaries(&list, 0);
    assert_eq!(summaries.len(), 2, "every account, in the list's order");
    let first = &summaries[0];
    assert_eq!((first.id.as_str(), first.label.as_str(), first.email.as_str()), ("aaaaaaaaaaaa", "Family Photos", "ann@outlook.com"));
    assert_eq!(first.initial, "FP");
    assert_eq!((first.state.as_str(), first.icon.as_str(), first.headline.as_str()), ("warning", "cloud_error", "Needs your attention"));
    assert_eq!(first.issues, 3, "the conflicts and the changes OneDrive refuses");
    assert_eq!(first.quota_level, QuotaLevel::Normal);
    assert!((first.quota_part - 412.0 / 1024.0).abs() < 1e-6);
    assert_eq!((first.quota_used.as_str(), first.quota_left.as_str()), ("412.00 GiB", "612.00 GiB"));

    // The second has told nothing yet: no space to show.
    let second = &summaries[1];
    assert_eq!(second.label, "bbbbbbbbbbbb", "the id stands for a name not set");
    assert_eq!(second.quota_level, QuotaLevel::Unknown);
    assert_eq!((second.quota_part, second.quota_used.as_str(), second.quota_left.as_str()), (0.0, "", ""));
}

/// A drive with no limit shows the space it uses and no bar.
#[test]
fn a_drive_with_no_limit_says_the_space_it_uses_alone() {
    let mut list = list(&[FIRST]);
    let record = list.record_mut(FIRST).unwrap();
    record.account.quota_used = 5 * GIB;
    record.account.quota_state = UNLIMITED.into();
    let summary = summary(list.record(FIRST).unwrap(), 0);
    assert_eq!(summary.quota_level, QuotaLevel::Unlimited);
    assert_eq!((summary.quota_part, summary.quota_used.as_str(), summary.quota_left.as_str()), (0.0, "5.00 GiB", ""));
}

/// An upload that found no room makes OneDrive full whatever its sizes say; the bar still shows
/// the part the sizes under it say.
#[test]
fn a_onedrive_the_daemon_finds_full_is_full_at_the_part_it_uses() {
    let mut list = list(&[FIRST]);
    let record = list.record_mut(FIRST).unwrap();
    record.account.quota_used = 99 * GIB;
    record.account.quota_total = 100 * GIB;
    record.queue.quota_full = true;
    let summary = summary(list.record(FIRST).unwrap(), 0);
    assert_eq!(summary.quota_level, QuotaLevel::Full);
    assert_eq!(summary.quota_part, 0.99);
    assert_eq!(summary.quota_left, "1.00 GiB");
}
