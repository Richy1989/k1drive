use std::ffi::OsStr;
use std::sync::{Arc, Mutex};

use crate::item_store::tests::listed_drive::store_with_listed_root;
use crate::item_store::tests::shown_items::{assert_counts_below_hold, show_listed_directory, show_listed_file};
use crate::item_store::tests::{make_directory, make_file, place};
use crate::model::{ContentPresence, ItemPlace, LocalItemId, LocalVersionChange};
use crate::{Store, TreeStore};

const ROOT: LocalItemId = LocalItemId::ROOT;

/// What the row of `directory` counts below it: the online-only files, the unsent items.
fn counts(store: &mut TreeStore, directory: LocalItemId) -> (u64, u64) {
    let counts = store.item_store().reader().find_counts_below(directory).unwrap();
    (counts.online_only_files, counts.unsent_items)
}

#[test]
fn each_directory_counts_what_is_below_it_at_any_depth() {
    let mut store = store_with_listed_root();
    let a = show_listed_directory(&mut store, "A", "R", "a");
    let b = show_listed_directory(&mut store, "B", "A", "b");
    let file = show_listed_file(&mut store, "F1", "B", "f1", "h1");
    show_listed_file(&mut store, "F2", "A", "f2", "h2");
    make_file(&mut store, b, "new");
    let made = make_directory(&mut store, ROOT, "made");

    assert_eq!(counts(&mut store, b), (1, 1));
    assert_eq!(counts(&mut store, a), (2, 1));
    assert_eq!(counts(&mut store, ROOT), (2, 2), "a directory made here is unsent itself");
    assert_eq!(counts(&mut store, made), (0, 0));
    assert_eq!(counts(&mut store, file), (0, 0), "a file has nothing below it");
    assert_counts_below_hold(&mut store);
}

#[test]
fn a_file_counts_below_once_cloud_has_it_and_until_it_goes() {
    let mut store = store_with_listed_root();
    let a = show_listed_directory(&mut store, "A", "R", "a");
    let b = show_listed_directory(&mut store, "B", "R", "b");
    let files = |store: &mut TreeStore| [a, b, ROOT].map(|directory| store.item_store().reader().find_counts_below(directory).unwrap().files);
    assert_eq!(files(&mut store), [0, 0, 0], "an empty directory has none");

    make_file(&mut store, a, "new");
    assert_eq!(files(&mut store), [0, 0, 0], "a file OneDrive has not yet");
    let file = show_listed_file(&mut store, "F", "A", "f", "h1");
    assert_eq!(files(&mut store), [1, 0, 1]);
    store.item_store().set_content_presence(file, ContentPresence::OnDisk).unwrap();
    assert_eq!(files(&mut store), [1, 0, 1], "on disk or not");

    store.item_store().apply(&LocalVersionChange::Moved { item: file, place: place(b, "f"), is_name_ignored: false }).unwrap();
    assert_eq!(files(&mut store), [0, 1, 1], "moved");
    store.item_store().apply(&LocalVersionChange::Removed { item: file }).unwrap();
    assert_eq!(files(&mut store), [0, 0, 0], "removed: the folder does not show it");
    assert_counts_below_hold(&mut store);
}

#[test]
fn a_file_downloaded_freed_up_or_removed_changes_the_count_of_every_directory_above_it() {
    let mut store = store_with_listed_root();
    let a = show_listed_directory(&mut store, "A", "R", "a");
    let b = show_listed_directory(&mut store, "B", "A", "b");
    let file = show_listed_file(&mut store, "F", "B", "f", "h1");
    let above = |store: &mut TreeStore| [b, a, ROOT].map(|directory| counts(store, directory));

    store.item_store().set_content_presence(file, ContentPresence::OnDisk).unwrap();
    assert_eq!(above(&mut store), [(0, 0); 3], "downloaded");
    store.item_store().set_content_presence(file, ContentPresence::NotOnDisk).unwrap();
    assert_eq!(above(&mut store), [(1, 0); 3], "freed up");

    // A removal here is a change not sent, of an item the folder does not show any more.
    store.item_store().apply(&LocalVersionChange::Removed { item: file }).unwrap();
    assert_eq!(above(&mut store), [(0, 0); 3], "removed");
    assert_counts_below_hold(&mut store);
}

#[test]
fn a_moved_directory_takes_what_it_counts_from_the_directories_above_its_old_place_to_those_above_its_new_one() {
    let mut store = store_with_listed_root();
    let a = show_listed_directory(&mut store, "A", "R", "a");
    let b = show_listed_directory(&mut store, "B", "A", "b");
    let c = show_listed_directory(&mut store, "C", "R", "c");
    show_listed_file(&mut store, "F", "B", "f", "h1");
    make_file(&mut store, b, "new");
    assert_eq!([a, c, ROOT].map(|directory| counts(&mut store, directory)), [(1, 1), (0, 0), (1, 1)]);

    store.item_store().apply(&LocalVersionChange::Moved { item: b, place: place(c, "b"), is_name_ignored: false }).unwrap();
    assert_eq!(counts(&mut store, b), (1, 1), "what is in it stays where it is in it");
    assert_eq!(counts(&mut store, a), (0, 0));
    assert_eq!(counts(&mut store, c), (1, 2), "the move is a change not sent of the directory itself");
    assert_eq!(counts(&mut store, ROOT), (1, 2));
    assert_counts_below_hold(&mut store);
}

#[test]
fn what_is_left_here_counts_as_unsent_nowhere() {
    let ignores_tmp_and_cache = |name: &OsStr| name == "cache" || name.to_string_lossy().ends_with(".tmp");
    let mut store = TreeStore::in_memory().unwrap();
    let cache = make_directory(&mut store, ROOT, "cache");
    make_file(&mut store, cache, "below");
    make_file(&mut store, ROOT, "x.tmp");
    assert_eq!(counts(&mut store, ROOT), (0, 3));

    store.item_store().rewrite_ignored_names(&ignores_tmp_and_cache).unwrap();
    assert_eq!([ROOT, cache].map(|directory| counts(&mut store, directory)), [(0, 0), (0, 0)]);
    store.item_store().rewrite_ignored_names(&|_| false).unwrap();
    assert_eq!([ROOT, cache].map(|directory| counts(&mut store, directory)), [(0, 3), (0, 1)], "no longer ignored, each is unsent again");
    assert_counts_below_hold(&mut store);
}

#[test]
fn the_directories_whose_count_turned_to_or_from_0_are_told_after_the_job_with_their_place() {
    let mut tree = store_with_listed_root();
    let a = show_listed_directory(&mut tree, "A", "R", "a");
    let b = show_listed_directory(&mut tree, "B", "A", "b");
    let file = show_listed_file(&mut tree, "F", "B", "f", "h1");
    let store = Store::new(tree);
    let told: Arc<Mutex<Vec<(LocalItemId, ItemPlace)>>> = Arc::default();
    let watcher_told = Arc::clone(&told);
    store.call_blocking(move |tree| tree.watch_counts_below(Box::new(move |turned| watcher_told.lock().unwrap().extend(turned)))).unwrap();
    // The report follows the answer of a job: the answer of the next job comes after it.
    let take_told = || {
        store.call_blocking(|_| Ok(())).unwrap();
        let mut told = std::mem::take(&mut *told.lock().unwrap());
        told.sort_by_key(|(directory, _)| *directory);
        told
    };

    store.call_blocking(move |tree| Ok(make_file(tree, b, "one"))).unwrap();
    assert_eq!(take_told(), [(a, place(ROOT, "a")), (b, place(a, "b"))], "nothing was unsent below either; the root has no place");
    store.call_blocking(move |tree| Ok(make_file(tree, b, "two"))).unwrap();
    assert_eq!(take_told(), [], "a count that does not turn to or from 0");
    store.call_blocking(move |tree| tree.item_store().set_content_presence(file, ContentPresence::OnDisk)).unwrap();
    assert_eq!(take_told(), [(a, place(ROOT, "a")), (b, place(a, "b"))], "the last online-only file below them is downloaded");
    assert!(store.call_blocking(move |tree| tree.item_store().apply(&LocalVersionChange::Removed { item: a })).is_err(), "refused: the directory is not empty");
    assert_eq!(take_told(), [], "a job that changed nothing");
}
