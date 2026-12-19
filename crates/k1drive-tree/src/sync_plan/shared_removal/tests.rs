use super::*;
use crate::sync_plan::tests::{id, removed_here, synced_directory, synced_file};

/// A removal in a shared folder nobody answered for.
fn unanswered() -> SharedRemovalCase {
    SharedRemovalCase { is_in_shared_folder: true, ..SharedRemovalCase::default() }
}

#[test]
fn a_removal_in_the_accounts_own_drive_is_sent() {
    for has_unconfirmed_below in [false, true] {
        let case = SharedRemovalCase { is_in_shared_folder: false, has_unconfirmed_below, ..unanswered() };
        assert_eq!(decide_shared_removal(case), SharedRemoval::IsSent, "{case:?}");
    }
}

#[test]
fn a_removal_of_the_owners_item_waits_until_it_is_confirmed() {
    assert_eq!(decide_shared_removal(unanswered()), SharedRemoval::WaitsForAnswer);
    assert_eq!(decide_shared_removal(SharedRemovalCase { is_confirmed: true, ..unanswered() }), SharedRemoval::IsSent);
}

#[test]
fn a_file_replaced_by_another_file_is_removed_without_asking() {
    assert_eq!(decide_shared_removal(SharedRemovalCase { is_replaced: true, ..unanswered() }), SharedRemoval::IsSent);
}

#[test]
fn a_directory_waits_while_anything_removed_with_it_is_not_confirmed() {
    let case = SharedRemovalCase { is_confirmed: true, has_unconfirmed_below: true, ..unanswered() };
    assert_eq!(decide_shared_removal(case), SharedRemoval::WaitsForAnswer);
}

#[test]
fn a_file_is_replaced_by_a_file_shown_under_its_name_and_by_nothing_else() {
    let removed = removed_here(synced_file(3, id(2), "b.txt"));
    let (file, directory) = (synced_file(4, id(2), "b.txt"), synced_directory(5, id(2), "b.txt"));
    assert!(is_file_replaced(&removed, [&directory, &file].into_iter()));
    assert!(!is_file_replaced(&removed, [&directory].into_iter()), "a directory of that name is no new version of it");
    assert!(!is_file_replaced(&removed, std::iter::empty()));
    assert!(!is_file_replaced(&removed_here(synced_directory(3, id(2), "b.txt")), [&directory].into_iter()), "a directory takes nothing over");
}
