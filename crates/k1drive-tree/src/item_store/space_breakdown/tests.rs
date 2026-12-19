use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use super::*;
use crate::item_store::tests::listed_drive::{listed_file, store_with_listed_root, write_listing_of_changes};
use crate::item_store::tests::{made, make_file};
use crate::item_store::tests::shown_items::{show, show_listed_directory};
use crate::model::{ContentPresence, ItemPlace};
use crate::TreeStore;

const ROOT: LocalItemId = LocalItemId::ROOT;
const BLOCK: u64 = 4096;

/// A listing names the file `id` of `size` bytes in `parent` under `name`, and the folder
/// shows it, not downloaded.
fn show_file(store: &mut TreeStore, id: &str, parent: &str, name: &str, size: u64) -> LocalItemId {
    write_listing_of_changes(store, &[listed_file(id, parent, name, (size, id), &format!("e-{id}"))]);
    show(store, id)
}

fn download(store: &mut TreeStore, file: LocalItemId) {
    store.item_store().set_content_presence(file, ContentPresence::OnDisk).unwrap();
}

fn breakdown(store: &mut TreeStore, directory: LocalItemId, levels: u32, smallest_share: f64) -> SpaceBreakdown {
    let question = SpaceQuestion { levels, smallest_share, block_size: BLOCK };
    store.item_store().reader().read_space_breakdown(directory, question).unwrap()
}

/// The entry named `name`.
fn entry<'a>(breakdown: &'a SpaceBreakdown, name: &str) -> &'a SpaceEntry {
    breakdown.entries.iter().find(|entry| entry.name == name).unwrap_or_else(|| panic!("no entry {name} in {breakdown:#?}"))
}

fn usage(cloud_bytes: u64, device_bytes: u64, cloud_files: u64, device_files: u64) -> SpaceUsage {
    SpaceUsage { cloud_bytes, device_bytes, cloud_files, device_files }
}

/// `a/b/c/deep` of 1000 bytes, `a/f1` of 5000 downloaded, and `g` of 10 at the root.
fn store_with_a_tree() -> TreeStore {
    let mut store = store_with_listed_root();
    show_listed_directory(&mut store, "A", "R", "a");
    show_listed_directory(&mut store, "B", "A", "b");
    show_listed_directory(&mut store, "C", "B", "c");
    show_file(&mut store, "D", "C", "deep", 1000);
    let f1 = show_file(&mut store, "F1", "A", "f1", 5000);
    download(&mut store, f1);
    show_file(&mut store, "G", "R", "g", 10);
    store
}

#[test]
fn a_directory_counts_what_is_below_it_at_any_depth_in_the_cloud_and_on_this_device() {
    let mut store = store_with_a_tree();
    let found = breakdown(&mut store, ROOT, 4, 0.0);
    assert_eq!(found.usage, usage(6010, 2 * BLOCK, 3, 1), "5000 bytes on disk take two blocks");
    assert_eq!(entry(&found, "a").usage, usage(6000, 2 * BLOCK, 2, 1));
    assert_eq!(entry(&found, "b").usage, usage(1000, 0, 1, 0));
    assert_eq!(entry(&found, "deep").usage, usage(1000, 0, 1, 0));
    assert_eq!(entry(&found, "g").usage, usage(10, 0, 1, 0));
    for (at, entry) in found.entries.iter().enumerate() {
        assert!(entry.parent.is_none_or(|parent| parent < at), "{entry:?} comes after the entry it is in");
    }
    let a = found.entries.iter().position(|entry| entry.name == "a");
    assert_eq!(entry(&found, "b").parent, a);
    assert_eq!(entry(&found, "a").parent, None);

    let (a, f1) = (entry_id(&mut store, "A"), entry_id(&mut store, "F1"));
    assert_eq!(breakdown(&mut store, a, 4, 0.0).usage, usage(6000, 2 * BLOCK, 2, 1));
    assert_eq!(breakdown(&mut store, f1, 4, 0.0), SpaceBreakdown::default(), "a file has nothing below it");
}

#[test]
fn only_the_levels_asked_are_entries_and_the_last_one_holds_what_is_below_it() {
    let mut store = store_with_a_tree();
    let found = breakdown(&mut store, ROOT, 2, 0.0);
    let mut names: Vec<&str> = found.entries.iter().map(|entry| entry.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["a", "b", "f1", "g"]);
    assert_eq!(entry(&found, "b").usage, usage(1000, 0, 1, 0), "what is below b is in it");
    assert_eq!(found.usage, usage(6010, 2 * BLOCK, 3, 1));
}

#[test]
fn a_file_not_uploaded_counts_on_this_device_alone_and_one_not_downloaded_in_the_cloud_alone() {
    let mut store = store_with_a_tree();
    let a = entry_id(&mut store, "A");
    make_file(&mut store, a, "new");
    let found = breakdown(&mut store, ROOT, 4, 0.0);
    assert_eq!(entry(&found, "a").usage, usage(6000, 2 * BLOCK, 2, 2));
    assert_eq!(entry(&found, "deep").usage, usage(1000, 0, 1, 0));
    // Empty, it takes no space to be seen in: below the first level it is among the smaller items.
    assert!(found.entries.iter().all(|entry| entry.name != "new"));
    assert_eq!(entry(&breakdown(&mut store, a, 4, 0.0), "new").usage, usage(0, 0, 0, 1), "on the first level");
}

#[test]
fn below_the_first_level_what_is_too_small_on_both_sides_is_one_entry_of_its_directory() {
    let mut store = store_with_listed_root();
    show_listed_directory(&mut store, "A", "R", "a");
    show_file(&mut store, "BIG", "A", "big", 1000);
    show_listed_directory(&mut store, "S", "A", "small directory");
    show_file(&mut store, "S1", "S", "in it", 2);
    for number in 0..4 {
        show_file(&mut store, &format!("T{number}"), "A", &format!("tiny {number}"), 1);
    }
    show_file(&mut store, "G", "R", "g", 1);

    let found = breakdown(&mut store, ROOT, 4, 0.01);
    let mut names: Vec<&str> = found.entries.iter().map(|entry| entry.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["", "a", "big", "g"], "the first level is whole, small or not");
    let smaller = entry(&found, "");
    assert_eq!(smaller.kind, SpaceEntryKind::SmallerItems { items: 5 }, "four files and a directory with what is in it");
    assert_eq!(smaller.usage, usage(6, 0, 5, 0));
    assert_eq!(smaller.parent, found.entries.iter().position(|entry| entry.name == "a"));
    assert_eq!(found.usage, usage(1007, 0, 7, 0));
}

#[test]
fn a_name_that_is_not_utf8_is_told_as_text_and_the_rest_is_counted() {
    let mut store = store_with_a_tree();
    let a = entry_id(&mut store, "A");
    let name = OsStr::from_bytes(b"caf\xe9.txt");
    store.item_store().apply(&made(ItemPlace { parent_local_item_id: a, name: name.to_owned() }, ItemKind::File)).unwrap();

    assert_eq!(entry(&breakdown(&mut store, a, 4, 0.0), "caf\u{fffd}.txt").usage, usage(0, 0, 0, 1));
    assert_eq!(breakdown(&mut store, ROOT, 4, 0.0).usage, usage(6010, 2 * BLOCK, 3, 2), "the file is counted with the rest");
}

#[test]
fn an_item_big_on_this_device_alone_is_kept() {
    let mut store = store_with_listed_root();
    show_listed_directory(&mut store, "A", "R", "a");
    show_file(&mut store, "HUGE", "A", "huge", 100_000);
    let kept = show_file(&mut store, "K", "A", "kept here", 10);
    download(&mut store, kept);

    let found = breakdown(&mut store, ROOT, 4, 0.05);
    assert_eq!(entry(&found, "kept here").usage, usage(10, BLOCK, 1, 1), "all of what is on this device");
    assert!(found.entries.iter().all(|entry| !matches!(entry.kind, SpaceEntryKind::SmallerItems { .. })), "{found:#?}");
}

/// The local item id of the item of the cloud `id`.
fn entry_id(store: &mut TreeStore, id: &str) -> LocalItemId {
    crate::item_store::tests::shown_items::bound(store, id).local_item_id
}
