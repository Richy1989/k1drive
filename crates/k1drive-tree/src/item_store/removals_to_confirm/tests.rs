use super::*;
use crate::item_store::tests::listed_drive::{in_other_drive, listed_file, listed_shortcut, other_reference, write_listing_of_changes};
use crate::item_store::tests::shared_folder::SharedFolder;
use crate::item_store::tests::shown_items::{assert_rules_hold, show, show_listed_file};
use crate::item_store::tests::make_file;
use crate::model::LocalVersionChange;
use crate::{ChangePageEnd, ListingRoot, StepCommitOutcome};

/// The items that wait for an answer, all of the shared folder of the fixture.
fn waiting(shared: &mut SharedFolder) -> Vec<LocalItemId> {
    let shortcut = shared.shortcut;
    let removals = shared.store.item_store().reader().list_removals_to_confirm().unwrap();
    assert!(removals.iter().all(|removal| removal.shortcut == shortcut), "{removals:?}");
    removals.into_iter().map(|removal| removal.item).collect()
}

#[test]
fn the_removals_of_a_shared_folder_wait_for_an_answer_each_with_its_shortcut() {
    let mut shared = SharedFolder::listed();
    let directory = shared.show_directory("D", "T", "d");
    let (first, second) = (shared.show_file("F", "D", "f"), shared.show_file("G", "T", "g"));
    assert_eq!(waiting(&mut shared), []);
    for item in [second, first, directory] {
        shared.remove(item);
    }
    assert_eq!(waiting(&mut shared), [second, first, directory], "in the order they were made");
    // The owner removes one too: nothing of it is left to answer for.
    shared.list(&[crate::model::CloudChange::Removed(other_reference("G").item_id)]);
    assert_eq!(waiting(&mut shared), [first, directory]);
}

#[test]
fn what_is_removed_in_the_accounts_own_drive_or_was_not_sent_yet_is_not_asked() {
    let mut shared = SharedFolder::listed();
    let own = show_listed_file(&mut shared.store, "O", "R", "own", "h1");
    let made = make_file(&mut shared.store, shared.shortcut, "made");
    for item in [own, made, shared.shortcut] {
        shared.remove(item);
    }
    assert_eq!(waiting(&mut shared), [], "the account's own file, a file only here, the shortcut itself");
}

#[test]
fn a_file_replaced_by_another_is_not_asked() {
    let mut shared = SharedFolder::listed();
    let (first, second) = (shared.show_file("A", "T", "a.txt"), shared.show_file("B", "T", "b.txt"));
    shared.store.item_store().apply(&LocalVersionChange::SavedOver { replacing: first, replaced: second }).unwrap();
    assert!(shared.row(second).local.is_none(), "a rename over a file removes it here");
    assert_eq!(waiting(&mut shared), []);
    // The other file goes too: nobody has the name any more, and both are asked.
    shared.remove(first);
    assert_eq!(waiting(&mut shared), [second, first]);
}

#[test]
fn nothing_is_asked_once_the_shortcut_was_removed_here() {
    let mut shared = SharedFolder::listed();
    let file = shared.show_file("F", "T", "f");
    shared.remove(file);
    assert_eq!(waiting(&mut shared), [file]);
    shared.remove(shared.shortcut);
    assert_eq!(waiting(&mut shared), []);
}

#[test]
fn a_confirmed_removal_waits_no_more_and_one_made_again_is_asked_anew() {
    let mut shared = SharedFolder::listed();
    let (first, later) = (shared.show_file("F", "T", "f"), shared.show_file("G", "T", "g"));
    shared.remove(first);
    let shortcut = shared.shortcut;
    assert_eq!(shared.store.item_store().confirm_removals(shortcut).unwrap(), 1);
    assert_eq!(waiting(&mut shared), []);
    assert_eq!(shared.store.item_store().confirm_removals(shortcut).unwrap(), 0, "answered already");
    // The answer is for what was asked: a later removal waits for one of its own.
    shared.remove(later);
    assert_eq!(waiting(&mut shared), [later]);
    // Nor is it for the same file removed again after it came back: the owner changed it.
    shared.list(&[in_other_drive(listed_file("F", "T", "f", (4, "h-new"), "e-new"))]);
    let row = shared.row(first);
    assert_eq!(shared.store.item_store().commit_show_item(&ItemVersions::of(&row), false).unwrap(), StepCommitOutcome::Written);
    shared.remove(first);
    assert_eq!(waiting(&mut shared), [later, first]);
}

#[test]
fn a_restored_removal_is_an_item_of_the_cloud_the_folder_does_not_show_yet() {
    let mut shared = SharedFolder::listed();
    let directory = shared.show_directory("D", "T", "d");
    let (file, confirmed) = (shared.show_file("F", "D", "f"), shared.show_file("G", "T", "g"));
    let shortcut = shared.shortcut;
    shared.remove(confirmed);
    assert_eq!(shared.store.item_store().confirm_removals(shortcut).unwrap(), 1);
    shared.remove(file);
    shared.remove(directory);
    assert_eq!(shared.store.item_store().restore_removed(shortcut).unwrap(), 2);
    for item in [directory, file] {
        let row = shared.row(item);
        assert!(row.local.is_none() && row.cloud.is_some() && row.synced_place.is_none() && row.unsent_since.is_none(), "{row:?}");
    }
    assert!(shared.row(confirmed).synced_place.is_some(), "what was answered Delete for is being removed");
    assert_eq!(waiting(&mut shared), []);
    // Shown again as any item of the cloud, the directory first.
    for item in [directory, file] {
        let row = shared.row(item);
        assert_eq!(shared.store.item_store().commit_show_item(&ItemVersions::of(&row), false).unwrap(), StepCommitOutcome::Written);
    }
    assert_rules_hold(&mut shared.store);
}

#[test]
fn an_answer_is_for_one_shared_folder() {
    let mut shared = SharedFolder::listed();
    let file = shared.show_file("F", "T", "f");
    write_listing_of_changes(&mut shared.store, &[listed_shortcut("S2", "R", "second", "T2")]);
    let second = show(&mut shared.store, "S2");
    let listing = shared.store.item_store().begin_full_listing(ListingRoot::Shortcut(second)).unwrap();
    let page = [in_other_drive(listed_file("H", "T2", "h", (3, "h-H"), "e-H"))];
    assert!(shared.store.item_store().write_listed_changes(listing.id, &page, listing.began_at_count, &ChangePageEnd::UpToDate("link-2".into())).unwrap().is_cursor_written());
    let row = shared.store.item_store().find_bound_item(&other_reference("H")).unwrap().unwrap();
    let other = row.local_item_id;
    assert_eq!(shared.store.item_store().commit_show_item(&ItemVersions::of(&row), false).unwrap(), StepCommitOutcome::Written);
    shared.remove(file);
    shared.remove(other);
    let removals = shared.store.item_store().reader().list_removals_to_confirm().unwrap();
    assert_eq!(removals, [RemovalToConfirm { shortcut: shared.shortcut, item: file }, RemovalToConfirm { shortcut: second, item: other }]);
    assert_eq!(shared.store.item_store().confirm_removals(second).unwrap(), 1);
    assert_eq!(waiting(&mut shared), [file]);
}
