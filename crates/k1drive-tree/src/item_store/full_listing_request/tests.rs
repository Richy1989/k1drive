use super::*;
use crate::item_store::tests::listed_drive::{listed_shortcut, write_listing_of_changes};
use crate::item_store::tests::shared_folder::{shared_folder_id, SharedFolder};
use crate::item_store::tests::shown_items::store_in_file_with_listed_root;
use crate::model::CloudChange;
use crate::TreeStore;

fn is_requested(store: &mut TreeStore) -> bool {
    store.item_store().reader().is_full_listing_requested(CloudFileSystemId::OWN).unwrap()
}

#[test]
fn a_full_listing_that_was_asked_for_is_still_asked_for_after_the_store_is_opened_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tree.sqlite");
    let mut store = store_in_file_with_listed_root(&path);
    assert!(!is_requested(&mut store), "nothing was asked for");
    store.item_store().request_full_listing(FullListingCause::PlanFault(LocalItemId::ROOT)).unwrap();
    store.item_store().request_full_listing(FullListingCause::BoundByMarkAtStart(CloudFileSystemId::OWN)).unwrap();
    assert!(is_requested(&mut store));
    drop(store);

    let mut store = TreeStore::open(&path).unwrap();
    assert!(is_requested(&mut store));
    let cause: String = store.conn.query_row("SELECT full_listing_requested FROM cloud_file_systems WHERE cloud_file_system_id = 1", [], |row| row.get(0)).unwrap();
    assert_eq!(cause, "the plan cannot judge item 1", "asked twice is asked once: the first cause is kept, for the journal");
    assert!(TreeStore::open_read_only(&path).unwrap().read_items(|reader| reader.is_full_listing_requested(CloudFileSystemId::OWN)).unwrap());
}

#[test]
fn beginning_a_full_listing_takes_the_request_away() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store_in_file_with_listed_root(&dir.path().join("tree.sqlite"));
    store.item_store().request_full_listing(FullListingCause::BoundByMarkAtStart(CloudFileSystemId::OWN)).unwrap();
    store.item_store().begin_full_listing(CloudFileSystemId::OWN).unwrap();
    assert!(!is_requested(&mut store));
    store.item_store().request_full_listing(FullListingCause::BoundByMarkAtStart(CloudFileSystemId::OWN)).unwrap();
    assert!(is_requested(&mut store), "asked for again while one is under way: the next one");
}

#[test]
fn beginning_a_listing_of_changes_leaves_the_request() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store_in_file_with_listed_root(&dir.path().join("tree.sqlite"));
    store.item_store().request_full_listing(FullListingCause::BoundByMarkAtStart(CloudFileSystemId::OWN)).unwrap();
    store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
    assert!(is_requested(&mut store));
}

/// A full listing given up, as the cloud does not let the folder be read, is asked for again: the
/// change cursor from before it would begin a listing of changes, which does not say what the full one
/// was begun for. Not the first listing of a folder, with no cursor: the next is a full one by itself;
/// nor a listing of changes.
#[test]
fn a_full_listing_given_up_is_asked_for_again_but_for_the_first() {
    let mut shared = SharedFolder::listed();
    let given_up = |shared: &mut SharedFolder, folder| {
        shared.store.item_store().give_up_listing(folder).unwrap();
        assert_eq!(shared.store.item_store().find_listing_under_way(folder).unwrap(), None);
        shared.store.item_store().reader().is_full_listing_requested(folder).unwrap()
    };
    let folder = shared.id;
    shared.store.item_store().begin_delta_listing(folder).unwrap();
    assert!(!given_up(&mut shared, folder));
    shared.store.item_store().begin_full_listing(folder).unwrap();
    assert!(given_up(&mut shared, folder));
    write_listing_of_changes(&mut shared.store, &[listed_shortcut("S2", "R", "second", "U")]);
    let second = shared_folder_id(&mut shared.store, "U");
    shared.store.item_store().begin_full_listing(second).unwrap();
    assert!(!given_up(&mut shared, second));
}

/// Every file system, each with whether a full listing of it is asked for.
fn requested(store: &mut TreeStore, file_systems: &[CloudFileSystemId]) -> Vec<bool> {
    file_systems.iter().map(|file_system| store.item_store().reader().is_full_listing_requested(*file_system).unwrap()).collect()
}

/// The shared folders `T`, `B` inside it and `U` beside it in one drive, and `V` in another.
#[test]
fn a_cause_names_the_file_systems_it_is_asked_of() {
    let mut shared = SharedFolder::listed();
    let directory = shared.show_directory("B", "T", "b");
    let file = shared.show_file("F", "T", "f");
    let CloudChange::Present(elsewhere) = listed_shortcut("S4", "R", "elsewhere", "V") else { unreachable!() };
    let in_third_drive = crate::CloudItemReference { drive_id: crate::DriveId::new("d3").unwrap(), item_id: crate::CloudItemId::new("V") };
    let elsewhere = CloudChange::Present(crate::CloudItemState { shortcut_target: Some(in_third_drive.clone()), ..elsewhere });
    write_listing_of_changes(&mut shared.store, &[listed_shortcut("S2", "R", "inner", "B"), listed_shortcut("S3", "R", "beside", "U"), elsewhere]);
    let [inner, beside] = ["B", "U"].map(|folder| shared_folder_id(&mut shared.store, folder));
    let other_drive = shared.store.item_store().reader().read_cloud_file_systems().unwrap().find_of_folder(&in_third_drive).unwrap().id;
    let all = [CloudFileSystemId::OWN, shared.id, inner, beside, other_drive];
    assert_eq!(requested(&mut shared.store, &all), [false; 5]);

    let outer = shared.id;
    for (cause, asked) in [
        (FullListingCause::PlanFault(file), [false, true, false, false, false]),
        (FullListingCause::PlanFault(directory), [true, false, false, false, false]),
        (FullListingCause::PlanFault(LocalItemId::new(999)), [false; 5]),
        (FullListingCause::BoundByMarkAtStart(beside), [false, false, false, true, false]),
        (FullListingCause::MissingCloudFacts, [true, false, false, false, false]),
        (FullListingCause::CursorRefusedInDrive(outer), [false, false, true, true, false]),
        (FullListingCause::CursorRefusedInDrive(other_drive), [false; 5]),
        (FullListingCause::RowsOfInnerFolder(outer), [false, true, false, false, false]),
        (FullListingCause::FullListingGivenUp(beside), [false, false, false, true, false]),
    ] {
        shared.store.conn.execute("UPDATE cloud_file_systems SET full_listing_requested = NULL", []).unwrap();
        shared.store.item_store().request_full_listing(cause).unwrap();
        assert_eq!(requested(&mut shared.store, &all), asked, "{cause:?}");
    }
    shared.store.conn.execute("UPDATE cloud_file_systems SET full_listing_requested = NULL", []).unwrap();
    shared.store.item_store().request_full_listing(FullListingCause::CursorRefusedInDrive(outer)).unwrap();
    shared.store.item_store().begin_full_listing(inner).unwrap();
    assert_eq!(requested(&mut shared.store, &all), [false, false, false, true, false], "the one that began");
}
