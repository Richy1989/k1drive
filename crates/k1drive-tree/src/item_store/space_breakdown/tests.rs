use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use super::*;
use crate::item_store::tests::listed_drive::{in_other_drive, listed_directory, listed_file, listed_shortcut, other_reference, store_with_listed_root, write_listing_of_changes};
use crate::item_store::tests::{made, make_directory, make_file};
use crate::item_store::tests::shared_folder::{shared_folder_id, write_full_listing};
use crate::item_store::tests::shown_items::{show, show_listed_directory};
use crate::model::{ContentPresence, ItemPlace};
use crate::sync_plan::ItemVersions;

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
    let items = store.item_store();
    let usages = items.reader().read_directory_usages(0, BLOCK).unwrap();
    items.reader().read_space_breakdown(&usages, directory, question).unwrap()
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
fn what_is_in_a_shared_folder_counts_on_this_device_alone() {
    let mut store = store_with_a_tree();
    write_listing_of_changes(&mut store, &[listed_shortcut("S", "A", "shared", "T")]);
    show(&mut store, "S");
    let folder = shared_folder_id(&mut store, "T");
    let page = [
        in_other_drive(listed_directory("T", "OWNER-ROOT", "Shared", "e-T")),
        in_other_drive(listed_file("O1", "T", "here", (5000, "O1"), "e-O1")),
        in_other_drive(listed_directory("OD", "T", "albums", "e-OD")),
        in_other_drive(listed_file("O2", "OD", "here too", (100, "O2"), "e-O2")),
        in_other_drive(listed_file("O3", "OD", "there", (70_000, "O3"), "e-O3")),
    ];
    write_full_listing(&mut store, folder, &page, "shared-link");
    let [here, albums, here_too, _] = ["O1", "OD", "O2", "O3"].map(|id| {
        let listed = store.item_store().find_bound_item(&other_reference(id)).unwrap().unwrap();
        store.item_store().commit_show_item(&ItemVersions::of(&listed), false).unwrap();
        listed.local_item_id
    });
    download(&mut store, here);
    download(&mut store, here_too);

    let found = breakdown(&mut store, ROOT, 4, 0.0);
    assert_eq!(found.usage, usage(6010, 5 * BLOCK, 3, 3), "the account's three files in the cloud, as before");
    assert_eq!(entry(&found, "a").usage, usage(6000, 5 * BLOCK, 2, 3), "the directory the shortcut is in");
    assert_eq!(entry(&found, "shared").usage, usage(0, 3 * BLOCK, 0, 2));
    assert_eq!(entry(&found, "albums").usage, usage(0, BLOCK, 0, 1));
    assert_eq!(entry(&found, "here").usage, usage(0, 2 * BLOCK, 0, 1));
    assert_eq!(entry(&breakdown(&mut store, albums, 1, 0.0), "there").usage, usage(0, 0, 0, 0), "asked of a directory inside it too");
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

#[test]
fn what_is_too_small_is_so_in_the_cloud_and_on_this_device_both() {
    let smallest = SmallestEntry::of(usage(1000, 100, 9, 9), 0.0101);
    assert!(smallest.is_reached_by(usage(11, 0, 1, 0)) && !smallest.is_reached_by(usage(10, 0, 1, 0)), "the share is rounded up");
    assert!(smallest.is_reached_by(usage(0, 2, 0, 1)) && !smallest.is_reached_by(usage(0, 1, 0, 1)));
    assert!(!SmallestEntry::of(usage(0, 0, 0, 0), 0.0).is_reached_by(usage(0, 0, 1, 1)), "what takes nothing is never seen");
}

/// The connection that reads the space counts the directories once for a state of the store, and
/// anew after any commit of the writer. That a question took the kept sums is seen by sums no
/// store has.
#[test]
fn the_sums_are_kept_until_the_store_changes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("tree.sqlite");
    let mut writer = TreeStore::open(&path).unwrap();
    let inner = make_directory(&mut writer, ROOT, "d");
    make_file(&mut writer, inner, "a");
    let mut reading = TreeStore::open_read_only(&path).unwrap();
    let question = SpaceQuestion { levels: 4, smallest_share: 0.0, block_size: BLOCK };
    let files_in = |reading: &mut TreeStore, path: &str, block_size: u64| reading.read_space_breakdown(Path::new(path), SpaceQuestion { block_size, ..question }).unwrap().map(|found| found.usage.device_files);

    assert_eq!(files_in(&mut reading, "", BLOCK), Some(1));
    reading.directory_usages.as_mut().expect("kept").add_below(inner, usage(0, 0, 0, 41));
    assert_eq!(files_in(&mut reading, "d", BLOCK), Some(42), "nothing changed: the kept sums");
    assert_eq!(files_in(&mut reading, "no such name", BLOCK), None);
    assert_eq!(files_in(&mut reading, "d", BLOCK), Some(42), "and kept past a name that is not there");
    make_file(&mut writer, inner, "b");
    assert_eq!(files_in(&mut reading, "d", BLOCK), Some(2), "the writer committed");
    reading.directory_usages.as_mut().expect("kept").add_below(inner, usage(0, 0, 0, 40));
    assert_eq!(files_in(&mut reading, "d", 512), Some(2), "another block");
}

/// The writer's own connection is not told of its commits: nothing is kept there.
#[test]
fn a_store_that_writes_on_the_same_connection_is_counted_at_each_question() {
    let mut store = TreeStore::in_memory().unwrap();
    let question = SpaceQuestion { levels: 4, smallest_share: 0.0, block_size: BLOCK };
    for (files, name) in [(1, "a"), (2, "b")] {
        make_file(&mut store, ROOT, name);
        assert_eq!(store.read_space_breakdown(Path::new(""), question).unwrap().unwrap().usage.device_files, files);
        assert!(store.directory_usages.is_none());
    }
}

/// The space is read on a connection of its own: while a job holds the other reads' connection
/// the space is answered, and while one holds the space's the other reads are. Closing the store
/// waits for both.
#[test]
fn the_reading_of_the_space_and_the_other_reads_do_not_wait_for_each_other() {
    /// A job that holds its connection until it is let go, saying when it has begun.
    fn hold() -> (impl FnOnce(&mut TreeStore) -> Result<(), TreeError> + Send, tokio::sync::oneshot::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (begun, has_begun) = tokio::sync::oneshot::channel();
        let (let_go, held) = std::sync::mpsc::channel::<()>();
        let job = move |_: &mut TreeStore| {
            let _ = begun.send(());
            let _ = held.recv_timeout(std::time::Duration::from_secs(20));
            Ok(())
        };
        (job, has_begun, let_go)
    }

    let directory = tempfile::tempdir().unwrap();
    let store = Store::new(TreeStore::open(&directory.path().join("tree.sqlite")).unwrap());
    let question = SpaceQuestion { levels: 4, smallest_share: 0.0, block_size: BLOCK };
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let wait = std::time::Duration::from_secs(10);
    runtime.block_on(async {
        store.call(|tree| Ok(make_file(tree, ROOT, "a"))).await.unwrap();

        let (job, has_begun, let_go) = hold();
        let holder = store.clone();
        let holding = tokio::spawn(async move { holder.call_reading_connection(job).await });
        has_begun.await.unwrap();
        let found = tokio::time::timeout(wait, store.read_space_breakdown(PathBuf::new(), question)).await.expect("the space is read meanwhile");
        assert_eq!(found.unwrap().unwrap().usage, usage(0, 0, 0, 1));
        let_go.send(()).unwrap();
        holding.await.unwrap().unwrap();

        let (job, has_begun, let_go) = hold();
        let holder = store.clone();
        let holding = tokio::spawn(async move { holder.call_space_reading_connection(job).await });
        has_begun.await.unwrap();
        let found = tokio::time::timeout(wait, store.read_items(|reader| reader.list_children(ROOT))).await.expect("the rows are read meanwhile");
        assert_eq!(found.unwrap().len(), 1);
        let mut closing = Box::pin(store.close());
        assert!(tokio::time::timeout(std::time::Duration::from_millis(100), &mut closing).await.is_err(), "the space's connection is open");
        let_go.send(()).unwrap();
        holding.await.unwrap().unwrap();
        tokio::time::timeout(wait, closing).await.expect("the store closes once both are done");
    });
}

/// The local item id of the item of the cloud `id`.
fn entry_id(store: &mut TreeStore, id: &str) -> LocalItemId {
    crate::item_store::tests::shown_items::bound(store, id).local_item_id
}
