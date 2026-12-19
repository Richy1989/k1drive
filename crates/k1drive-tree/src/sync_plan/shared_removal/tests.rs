use super::*;
use crate::sync_plan::tests::{id, removed_here, synced_directory, synced_file};

#[test]
fn a_removal_in_the_accounts_own_drive_is_sent() {
    assert_eq!(decide_shared_removal(SharedRemovalCase::OfAccount), SharedRemoval::IsSent);
    assert_eq!(SharedRemovalCase::OfAccount.with_unconfirmed_below(id(4)), SharedRemovalCase::OfAccount, "a shortcut takes nothing of what is below it");
}

#[test]
fn a_removal_of_the_owners_item_waits_until_it_is_confirmed() {
    for waits in [SharedRemovalCase::FileNotConfirmed, SharedRemovalCase::DirectoryNotConfirmed] {
        assert_eq!(decide_shared_removal(waits), SharedRemoval::WaitsForAnswer, "{waits:?}");
    }
    for confirmed in [SharedRemovalCase::FileConfirmed, SharedRemovalCase::DirectoryConfirmed] {
        assert_eq!(decide_shared_removal(confirmed), SharedRemoval::IsSent, "{confirmed:?}");
    }
}

#[test]
fn a_file_replaced_by_another_file_is_removed_without_asking() {
    assert_eq!(decide_shared_removal(SharedRemovalCase::FileReplaced), SharedRemoval::IsSent);
}

#[test]
fn a_confirmed_directory_waits_for_what_was_removed_with_it_and_is_not_confirmed() {
    let case = SharedRemovalCase::DirectoryConfirmed.with_unconfirmed_below(id(4));
    assert_eq!(decide_shared_removal(case), SharedRemoval::WaitsForAnswerOf(id(4)));
    let case = SharedRemovalCase::DirectoryNotConfirmed.with_unconfirmed_below(id(4));
    assert_eq!(decide_shared_removal(case), SharedRemoval::WaitsForAnswer, "not confirmed itself, it waits for its own answer");
}

#[test]
fn the_case_of_an_owners_item_is_said_by_its_kind_the_answer_and_what_has_its_name() {
    let (file, directory) = (synced_file(4, id(2), "b.txt"), synced_directory(5, id(2), "b.txt"));
    let removed = removed_here(synced_file(3, id(2), "b.txt"));
    assert_eq!(SharedRemovalCase::of_owners_item(&removed, false, [&directory, &file].into_iter()), SharedRemovalCase::FileReplaced);
    assert_eq!(SharedRemovalCase::of_owners_item(&removed, false, [&directory].into_iter()), SharedRemovalCase::FileNotConfirmed, "a directory of that name is no new version of it");
    assert_eq!(SharedRemovalCase::of_owners_item(&removed, false, std::iter::empty()), SharedRemovalCase::FileNotConfirmed);
    assert_eq!(SharedRemovalCase::of_owners_item(&removed, true, std::iter::empty()), SharedRemovalCase::FileConfirmed);
    let removed = removed_here(synced_directory(3, id(2), "b.txt"));
    assert_eq!(SharedRemovalCase::of_owners_item(&removed, false, [&directory, &file].into_iter()), SharedRemovalCase::DirectoryNotConfirmed, "nothing takes a directory's place over");
    assert_eq!(SharedRemovalCase::of_owners_item(&removed, true, std::iter::empty()), SharedRemovalCase::DirectoryConfirmed);
}
