use super::*;
use crate::item_store::tests::listed_drive::{listed_gone, listed_shortcut, write_listing_of_changes};
use crate::item_store::tests::shared_folder::SharedFolder;
use crate::item_store::tests::shown_items::{bound, store_in_file_with_listed_root};
use crate::TreeStore;

fn is_requested(store: &mut TreeStore) -> bool {
    store.item_store().reader().is_full_listing_requested(ListingRoot::Drive).unwrap()
}

#[test]
fn a_full_listing_that_was_asked_for_is_still_asked_for_after_the_store_is_opened_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tree.sqlite");
    let mut store = store_in_file_with_listed_root(&path);
    assert!(!is_requested(&mut store), "nothing was asked for");
    store.item_store().request_full_listing(FullListingCause::PlanFault(LocalItemId::new(7))).unwrap();
    store.item_store().request_full_listing(FullListingCause::BoundByMarkAtStart).unwrap();
    assert!(is_requested(&mut store));
    drop(store);

    let mut store = TreeStore::open(&path).unwrap();
    assert!(is_requested(&mut store));
    assert_eq!(store.meta(crate::meta::FULL_LISTING_REQUESTED).unwrap().as_deref(), Some("the plan cannot judge item 7"), "asked twice is asked once: the first cause is kept, for the journal");
    assert!(TreeStore::open_read_only(&path).unwrap().read_items(|reader| reader.is_full_listing_requested(ListingRoot::Drive)).unwrap());
}

#[test]
fn beginning_a_full_listing_takes_the_request_away() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store_in_file_with_listed_root(&dir.path().join("tree.sqlite"));
    store.item_store().request_full_listing(FullListingCause::BoundByMarkAtStart).unwrap();
    store.item_store().begin_full_listing(ListingRoot::Drive).unwrap();
    assert!(!is_requested(&mut store));
    store.item_store().request_full_listing(FullListingCause::BoundByMarkAtStart).unwrap();
    assert!(is_requested(&mut store), "asked for again while one is under way: the next one");
}

#[test]
fn beginning_a_listing_of_changes_leaves_the_request() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store_in_file_with_listed_root(&dir.path().join("tree.sqlite"));
    store.item_store().request_full_listing(FullListingCause::BoundByMarkAtStart).unwrap();
    store.item_store().begin_delta_listing(ListingRoot::Drive).unwrap();
    assert!(is_requested(&mut store));
}

/// A shortcut to `B`, a folder in the first shared folder, comes and goes: the first's next listing
/// is asked for, and no other's. One that was under way when it went did not name what is in `B`:
/// the one after it is asked for.
#[test]
fn a_folder_whose_own_shortcut_is_gone_asks_for_a_full_listing_of_the_root_it_is_in() {
    let mut shared = SharedFolder::listed();
    shared.show_directory("B", "T", "b");
    let outer = ListingRoot::Shortcut(shared.shortcut);
    write_listing_of_changes(&mut shared.store, &[listed_shortcut("S3", "R", "other", "T3")]);
    let other = ListingRoot::Shortcut(bound(&mut shared.store, "S3").local_item_id);
    let requested = |store: &mut TreeStore| [ListingRoot::Drive, outer, other].map(|root| store.item_store().reader().is_full_listing_requested(root).unwrap());

    write_listing_of_changes(&mut shared.store, &[listed_shortcut("S2", "R", "inner", "B")]);
    assert_eq!(requested(&mut shared.store), [false, false, false], "the shortcut lists what is in the folder");
    shared.store.item_store().begin_full_listing(outer).unwrap();
    write_listing_of_changes(&mut shared.store, &[listed_gone("S2")]);
    assert_eq!(requested(&mut shared.store), [false, true, false], "the listing under way began while the shortcut was there");
    shared.store.item_store().begin_full_listing(other).unwrap();
    assert_eq!(requested(&mut shared.store), [false, true, false], "of another root");
    shared.store.item_store().begin_full_listing(outer).unwrap();
    assert_eq!(requested(&mut shared.store), [false, false, false], "what was asked for began");
}
