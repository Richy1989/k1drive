use k1drive_dbus::rows::{Conflict, KeptBack, KeptBackFiles, KeptBackReason, RemovalsToConfirm};
use slint::Model;
use zbus::zvariant::OwnedObjectPath;

use super::*;
use crate::account_record::{AccountRecord, SkippedRow};

const NOW: i64 = 1_765_000_000;

fn record() -> AccountRecord {
    AccountRecord::new(OwnedObjectPath::try_from("/io/github/kartas39/K1Drive/Accounts/0123456789ab").unwrap())
}

fn reason(group: &str, reason: &str, count: u32, bytes: u64) -> KeptBackReason {
    KeptBackReason { group: group.into(), reason: reason.into(), count, bytes }
}

#[test]
fn nothing_needs_attention_until_something_is_listed() {
    let mut record = record();
    assert!(data(Some(&record)).nothing);
    record.not_uploaded.summary = vec![reason("waiting", "quiet-time", 1, 0)];
    assert!(data(Some(&record)).nothing);
    assert!(!cant_upload(Some(&record)));
    record.folder.skipped_count = 1;
    assert!(!data(Some(&record)).nothing);
}

#[test]
fn a_reason_one_action_fixes_says_its_count_and_size() {
    let mut record = record();
    record.not_uploaded.summary = vec![reason("one-action", "quota-exceeded", 2, 2048), reason("one-action", "forbidden", 1, 0)];
    let rows = one_action(Some(&record));
    assert_eq!(rows[0].text, "2 changes: OneDrive is full: free some space in OneDrive.");
    assert_eq!(rows[0].size, "2.00 KiB");
    assert!(rows[0].space && !rows[0].forbidden);
    assert!(rows[1].text.starts_with("1 change: OneDrive does not allow this change"));
    assert_eq!(rows[1].size, "");
    assert!(rows[1].forbidden && !rows[1].space);
}

#[test]
fn files_of_a_reason_are_listed_once_it_is_opened() {
    let mut record = record();
    record.not_uploaded.summary = vec![reason("per-file", "name-reserved", 3, 0)];
    record.not_uploaded.files.insert(
        "name-reserved".into(),
        KeptBackFiles {
            items: vec![
                KeptBack { path: "/f/CON".into(), reason: "name-reserved".into() },
                KeptBack { path: "/f/x".into(), reason: "refused: no".into() },
            ],
            total: 3,
        },
    );
    let rows = per_file(Some(&record));
    assert_eq!(rows[0].text, "3 files: A name OneDrive reserves: rename it to upload it.");
    assert!(!rows[0].open);
    assert_eq!(rows[0].files.row_count(), 0);
    record.not_uploaded.shown.insert("name-reserved".into());
    let rows = per_file(Some(&record));
    assert!(rows[0].open);
    assert_eq!(rows[0].files.row_data(0).unwrap().why, "Show in folder");
    assert_eq!(rows[0].files.row_data(1).unwrap().why, "OneDrive refused it: no");
    assert_eq!(rows[0].more, "and 1 more");
}

#[test]
fn kept_versions_say_where_under_which_name_and_when() {
    let mut record = record();
    record.conflicts =
        vec![Conflict { at: NOW, original: "/h/OneDrive/a.txt".into(), kept: "/h/OneDrive/a (copy).txt".into(), how: "copy".into() }];
    record.conflicts_total = 3;
    let rows = conflicts(Some(&record), NOW);
    assert_eq!(rows[0].name, "a.txt");
    assert_eq!(rows[0].folder, "In /h/OneDrive");
    assert_eq!(rows[0].copy, "Changed here and in OneDrive: OneDrive's version keeps the name, yours is a (copy).txt");
    assert!(rows[0].kept.starts_with("Kept "));
    assert_eq!(data(Some(&record)).conflicts_more, "and 2 more");
}

#[test]
fn only_the_first_skipped_are_listed() {
    let mut record = record();
    record.skipped = (0..SKIPPED_SHOWN + 2).map(|i| SkippedRow { path: format!("/p{i}"), why: "why".into() }).collect();
    assert_eq!(skipped(Some(&record)).len(), SKIPPED_SHOWN);
    assert_eq!(data(Some(&record)).skipped_more, "and 2 more");
}

#[test]
fn the_badge_counts_kept_versions_and_blocked_changes() {
    let mut record = record();
    record.conflict_count = 2;
    record.queue.blocked_count = 1;
    assert_eq!(badge(Some(&record)), 3);
    assert_eq!(badge(None), 0);
}

/// A shared folder that cannot sync is listed by its path, with what to do; one that syncs is
/// not, and needs no attention.
#[test]
fn a_shared_folder_that_cannot_sync_is_listed_with_what_to_do() {
    let shared = |path: &str, state: &str| k1drive_dbus::rows::SharedFolder { path: path.into(), owner: "Ann".into(), access: "write".into(), state: state.into() };
    let mut record = record();
    record.folder.shared_folders = vec![shared("/h/OneDrive/Trips", "syncing")];
    assert!(list_unreadable_shared_folders(Some(&record)).is_empty() && data(Some(&record)).nothing);
    record.folder.shared_folders.push(shared("/h/OneDrive/Old", "unreachable"));
    let listed = list_unreadable_shared_folders(Some(&record));
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path, "/h/OneDrive/Old");
    assert!(listed[0].why.contains("Ask the owner"), "{}", listed[0].why);
    assert!(!data(Some(&record)).nothing);
}

/// What was removed in shared folders has a list of its own: each folder with its count, whose
/// it is and the first of its items, and nothing of it under Can't Upload.
#[test]
fn removals_that_wait_are_listed_by_shared_folder_and_not_under_cant_upload() {
    let removed = |path: &str| KeptBack { path: path.into(), reason: "removal-not-confirmed".into() };
    let mut record = record();
    record.folder.shared_folders =
        vec![k1drive_dbus::rows::SharedFolder { path: "/h/OneDrive/Trips".into(), owner: "Ann".into(), access: "write".into(), state: "syncing".into() }];
    record.queue.blocked_count = 4;
    record.queue.removals_to_confirm = vec![
        RemovalsToConfirm { path: "/h/OneDrive/Trips".into(), count: 3 },
        RemovalsToConfirm { path: "/h/OneDrive/Trip".into(), count: 1 },
    ];
    record.not_uploaded.summary = vec![reason("one-action", "removal-not-confirmed", 4, 0)];
    let rows = list_removals_to_confirm(Some(&record));
    assert_eq!((rows[0].name.as_str(), rows[0].items.as_str()), ("Trips", ""), "the files are not read yet");
    assert_eq!(rows[0].text, "3 items removed here are still in Ann's OneDrive");
    assert_eq!(rows[1].text, "1 item removed here is still in the owner's OneDrive");

    record.not_uploaded.files.insert(
        "removal-not-confirmed".into(),
        KeptBackFiles { items: vec![removed("/h/OneDrive/Trips/a.txt"), removed("/h/OneDrive/Trip/one"), removed("/h/OneDrive/Trips/2025/b.txt")], total: 4 },
    );
    let rows = list_removals_to_confirm(Some(&record));
    assert_eq!(rows[0].items, "a.txt\n2025/b.txt\nand 1 more");
    assert_eq!(rows[1].items, "one");
    assert_eq!(rows[0].path, "/h/OneDrive/Trips");

    assert!(one_action(Some(&record)).is_empty() && !cant_upload(Some(&record)));
    assert!(!data(Some(&record)).nothing);
    assert_eq!(badge(Some(&record)), 4);
}
