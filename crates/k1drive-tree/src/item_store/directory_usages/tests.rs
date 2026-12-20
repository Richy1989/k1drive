use super::*;
use crate::item_store::tests::shared_folder::SharedFolder;
use crate::item_store::tests::shown_items::show_listed_file;
use crate::item_store::tests::{make_directory, make_file};
use crate::TreeStore;

fn files(cloud_bytes: u64, cloud_files: u64) -> SpaceUsage {
    SpaceUsage { cloud_bytes, cloud_files, ..SpaceUsage::default() }
}

#[test]
fn a_directory_has_what_is_below_it_at_any_depth_and_an_empty_one_nothing() {
    let [root, a, b, c, empty] = [1, 2, 3, 4, 5].map(LocalItemId::new);
    let own = HashMap::from([(root, files(1, 1)), (b, files(10, 2)), (c, files(100, 3))]);
    let parents = HashMap::from([(a, root), (b, a), (c, b), (empty, root)]);
    let below = sum_up(&own, &parents);
    assert_eq!(below.get(&root), Some(&files(111, 6)));
    assert_eq!(below.get(&a), Some(&files(110, 5)), "a has no file of its own");
    assert_eq!(below.get(&b), Some(&files(110, 5)));
    assert_eq!(below.get(&c), Some(&files(100, 3)));
    assert_eq!(below.get(&empty), None);
}

#[test]
fn a_shortcut_and_every_directory_below_it_are_shared_and_the_one_it_is_in_is_not() {
    let mut shared = SharedFolder::listed();
    let directory = shared.show_directory("D", "T", "d");
    shared.show_file("F", "D", "f");
    shared.show_file("G", "T", "g");
    show_listed_file(&mut shared.store, "O", "R", "own", "h-o");
    let shortcut = shared.shortcut;
    let usages = shared.store.item_store().reader().read_directory_usages(7, 4096).unwrap();
    assert_eq!([LocalItemId::ROOT, shortcut, directory].map(|directory| usages.find(directory)), [files(3, 1), files(0, 0), files(0, 0)], "the owner's space is not the account's");
}

#[test]
fn the_usages_are_of_one_state_of_the_store_and_one_block_size() {
    let mut store = TreeStore::in_memory().unwrap();
    let directory = make_directory(&mut store, LocalItemId::ROOT, "d");
    make_file(&mut store, directory, "f");
    let usages = store.item_store().reader().read_directory_usages(7, 4096).unwrap();
    assert_eq!(usages.find(directory).device_files, 1);
    assert_eq!(usages.find(LocalItemId::ROOT), usages.find(directory));
    assert_eq!(usages.find(LocalItemId::new(999)), SpaceUsage::default());
    assert!(usages.is_counted_in(7, 4096));
    assert!(!usages.is_counted_in(8, 4096) && !usages.is_counted_in(7, 512));
}
