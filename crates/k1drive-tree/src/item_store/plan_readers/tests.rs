//! The plan's readers over the read-only view: each against the store's reader of the same
//! name, over rows built by the store's own operations, and against what those rows were
//! built to answer.

use std::collections::BTreeSet;

use super::*;
use crate::item_store::tests::listed_drive::{listed_file, not_placed, store_with_listed_root, write_listing_of_changes};
use crate::item_store::tests::shown_items::{bound, show_listed_directory, show_listed_file};
use crate::item_store::tests::{make_file, place};
use crate::model::{ContentPresence, ContentVersion, LocalVersionChange};
use crate::sync_plan::ItemVersions;
use crate::{StepCommitOutcome, TreeStore};

const ROOT: LocalItemId = LocalItemId::ROOT;

fn ids(items: &[Item]) -> Vec<LocalItemId> {
    items.iter().map(|item| item.local_item_id).collect()
}

fn sorted(mut items: Vec<LocalItemId>) -> Vec<LocalItemId> {
    items.sort();
    items
}

fn apply(store: &mut TreeStore, change: LocalVersionChange) {
    store.item_store().apply(&change).unwrap();
}

/// A directory `a` with the file `f` and the directory `sub` {`g`}, all shown; `p` pinned
/// and not on disk in the root; `gone` and the directory `d` {`in-d`} removed here, and
/// one removal sent; `moved` renamed by the cloud; `hidden` shown where the folder cannot
/// show it any more; `new` made by the cloud and never shown; `own` made here.
struct Rows {
    store: TreeStore,
    a: LocalItemId,
    sub: LocalItemId,
    f: LocalItemId,
    g: LocalItemId,
    p: LocalItemId,
    d: LocalItemId,
    in_d: LocalItemId,
    moved: LocalItemId,
    hidden: LocalItemId,
    new: LocalItemId,
}

fn rows() -> Rows {
    let mut store = store_with_listed_root();
    let a = show_listed_directory(&mut store, "A", "R", "a");
    let f = show_listed_file(&mut store, "F", "A", "f", "h-f");
    let sub = show_listed_directory(&mut store, "S", "A", "sub");
    let g = show_listed_file(&mut store, "G", "S", "g", "h-g");
    let p = show_listed_file(&mut store, "P", "R", "p", "h-p");
    let gone = show_listed_file(&mut store, "X", "R", "gone", "h-x");
    let sent = show_listed_file(&mut store, "Y", "R", "sent", "h-y");
    let d = show_listed_directory(&mut store, "D", "R", "d");
    let in_d = show_listed_file(&mut store, "I", "D", "in-d", "h-i");
    let moved = show_listed_file(&mut store, "M", "R", "moved", "h-m");
    let hidden = show_listed_file(&mut store, "H", "R", "hidden", "h-h");
    make_file(&mut store, a, "own");
    store.set_pin(&crate::item_store::tests::listed_drive::reference("P"), true).unwrap();
    for item in [gone, sent, in_d, d] {
        apply(&mut store, LocalVersionChange::Removed { item });
    }
    let planned_from = ItemVersions::of(&store.item_store().find_item(sent).unwrap().unwrap());
    assert_eq!(store.item_store().commit_send_file_removal(&planned_from).unwrap(), StepCommitOutcome::Written);
    write_listing_of_changes(&mut store, &[listed_file("M", "R", "Moved-There", (3, "h-m"), "e-M2"), not_placed(listed_file("H", "R", "hidden", (3, "h-h"), "e-H2")), listed_file("N", "A", "F", (3, "h-n"), "e-N")]);
    let new = bound(&mut store, "N").local_item_id;
    Rows { store, a, sub, f, g, p, d, in_d, moved, hidden, new }
}

#[test]
fn each_plan_reader_answers_what_the_item_stores_reader_of_the_same_name_answers() {
    let Rows { mut store, a, sub, f, g, p, d, in_d, moved, hidden, new } = rows();
    let folded = FoldedName::of("f".as_ref(), crate::folded_name::ONEDRIVES);
    let items = store.item_store();
    let reader = items.reader();

    // What the rows were built to answer, not two answers that are empty alike.
    assert_eq!(ids(&reader.list_changed_in_cloud(None, 10).unwrap()), [moved, new]);
    assert_eq!(ids(&reader.list_changed_in_cloud(Some(moved), 10).unwrap()), [new]);
    assert_eq!(ids(&reader.list_changed_in_cloud(None, 1).unwrap()), [moved]);
    assert_eq!(ids(&reader.list_pinned_files_to_download(None, 10).unwrap()), [p]);
    assert_eq!(ids(&reader.list_pinned_files_to_download(Some(p), 10).unwrap()), []);
    assert_eq!(ids(&reader.list_shown_items_that_cannot_be_shown(None, 10).unwrap()), [hidden]);
    assert_eq!(ids(&reader.list_shown_items_that_cannot_be_shown(Some(hidden), 10).unwrap()), []);
    assert_eq!(ids(&reader.list_children_in_cloud(a).unwrap()), [new, f, sub], "by name in OneDrive: F, f, sub");
    assert_eq!(sorted(ids(&reader.list_below_in_cloud(a).unwrap())), sorted(vec![f, sub, g, new]));
    assert_eq!(ids(&reader.list_below_in_cloud(d).unwrap()), [in_d]);
    assert_eq!(ids(&reader.list_children_in_cloud_with_folded_name(a, &folded).unwrap()), [f, new], "one name as OneDrive compares names");
    assert_eq!(reader.confirmation_count().unwrap(), 1, "the one removal OneDrive confirmed");

    // And each is the store's reader of the same name.
    for (after, limit) in [(None, 10), (None, 1), (Some(moved), 10), (Some(p), 10), (Some(hidden), 10)] {
        assert_eq!(reader.list_changed_in_cloud(after, limit).unwrap(), items.list_changed_in_cloud(after, limit).unwrap());
        assert_eq!(reader.list_pinned_files_to_download(after, limit).unwrap(), items.list_pinned_files_to_download(after, limit).unwrap());
        assert_eq!(reader.list_shown_items_that_cannot_be_shown(after, limit).unwrap(), items.list_shown_items_that_cannot_be_shown(after, limit).unwrap());
    }
    for directory in [ROOT, a, sub, d, f] {
        assert_eq!(reader.list_children_in_cloud(directory).unwrap(), items.list_children_in_cloud(directory).unwrap());
        assert_eq!(reader.list_below_in_cloud(directory).unwrap(), items.list_below_in_cloud(directory).unwrap());
        assert_eq!(reader.list_children_in_cloud_with_folded_name(directory, &folded).unwrap(), items.list_children_in_cloud_with_folded_name(directory, &folded).unwrap());
    }
    assert_eq!(reader.confirmation_count().unwrap(), items.confirmation_count().unwrap());
}

/// What a plan is told is open for writing is read off the rows it is given: a row keeps
/// the content from before its first writer until the last writer closed, and a file with
/// a writer is among the unsent items, whatever the cloud did to it meanwhile.
#[test]
fn the_items_whose_writer_has_not_closed_are_those_with_a_content_before_the_write() {
    let mut store = store_with_listed_root();
    let open = show_listed_file(&mut store, "A", "R", "open", "h-a");
    let open_and_changed = show_listed_file(&mut store, "B", "R", "open-and-changed", "h-b");
    let closed_unchanged = show_listed_file(&mut store, "C", "R", "closed-unchanged", "h-c");
    let closed_changed = show_listed_file(&mut store, "E", "R", "closed-changed", "h-e");
    let made_open = store.item_store().apply_made_open_for_writing(&place(ROOT, "made-open"), &ContentVersion::ChangedHere { size: 0, mtime: 300, mtime_nsec: 0, change_count: 1 }, false, None, None).unwrap();
    for item in [open, open_and_changed, closed_unchanged, closed_changed] {
        store.item_store().set_content_presence(item, ContentPresence::OnDisk).unwrap();
        apply(&mut store, LocalVersionChange::OpenedForWriting { item });
    }
    apply(&mut store, LocalVersionChange::ClosedUnchanged { item: closed_unchanged });
    apply(&mut store, LocalVersionChange::ClosedChanged { item: closed_changed, size: 9, mtime: 300, mtime_nsec: 1 });
    write_listing_of_changes(&mut store, &[listed_file("B", "R", "open-and-changed", (5, "h-b2"), "e-B2")]);

    let items = store.item_store();
    let reader = items.reader();
    let open_for_writing = |rows: Vec<Item>| ids(&rows.into_iter().filter(|row| row.content_before_write.is_some()).collect::<Vec<_>>());
    let unsent = reader.list_unsent(None, 10).unwrap();
    assert_eq!(sorted(ids(&unsent)), sorted(vec![open, open_and_changed, closed_changed, made_open]), "a file with a writer is unsent; one closed unchanged is not");
    assert_eq!(sorted(open_for_writing(unsent)), sorted(vec![open, open_and_changed, made_open]));
    assert_eq!(open_for_writing(reader.list_changed_in_cloud(None, 10).unwrap()), [open_and_changed], "also as OneDrive changed it");
    assert_eq!(reader.find_item(closed_unchanged).unwrap().unwrap().content_before_write, None);
}

/// What is found is the rows the reader of pinned files lists, whatever its limit: a pin on
/// a directory finds every file below it that is only to be downloaded, a file whose
/// content landed is found no more, and neither is one made here or one never shown.
#[test]
fn all_the_pinned_files_to_download_are_found_with_the_size_of_their_contents() {
    let Rows { mut store, f, g, p, .. } = rows();
    let find = |store: &mut TreeStore| store.item_store().reader().find_all_pinned_files_to_download().unwrap();
    let files = |items: &[LocalItemId], bytes: u64| PinnedFilesToDownload { items: std::sync::Arc::new(items.iter().copied().collect()), bytes };
    assert_eq!(find(&mut store), files(&[p], 3), "`p` alone is pinned");

    store.set_pin(&crate::item_store::tests::listed_drive::reference("A"), true).unwrap();
    assert_eq!(find(&mut store), files(&[f, g, p], 9), "with `f` and `g` below `a`; not `own`, not `new`");
    assert_eq!(store.item_store().reader().list_pinned_files_to_download(None, 1).unwrap().len(), 1, "the list is bounded, this is not");

    write_listing_of_changes(&mut store, &[listed_file("G", "S", "g", (7, "h-g2"), "e-G2")]);
    assert_eq!(find(&mut store), files(&[f, p], 6), "`g` changed in OneDrive: its change is taken first");
    store.item_store().set_content_presence(f, ContentPresence::OnDisk).unwrap();
    assert_eq!(find(&mut store), files(&[p], 3));
    store.set_pin(&crate::item_store::tests::listed_drive::reference("P"), false).unwrap();
    assert_eq!(find(&mut store), PinnedFilesToDownload::default());
}

/// What the plan's reading closes the set by, in Rust (`item_row::is_differing`), says of
/// every row what the store's two indexes of what differs say: unsent, or changed by
/// the cloud. The rows hold both kinds, one of each side, and rows that differ in neither.
#[test]
fn a_row_differs_in_rust_where_an_index_of_what_differs_holds_it() {
    let Rows { mut store, a, f, moved, new, .. } = rows();
    let items = store.item_store();
    let reader = items.reader();
    let every = items.list_items().unwrap();
    let differing: BTreeSet<LocalItemId> = every.iter().filter(|row| item_row::is_differing(row)).map(|row| row.local_item_id).collect();
    let unsent_rows = every.iter().filter(|row| row.unsent_since.is_some()).map(|row| row.local_item_id);
    let changed = ids(&reader.list_changed_in_cloud(None, 100).unwrap());
    assert_eq!(differing, unsent_rows.chain(changed).collect::<BTreeSet<_>>());
    assert!(differing.contains(&moved) && differing.contains(&new), "OneDrive's side: {differing:?}");
    assert!(!differing.contains(&a) && !differing.contains(&f), "{differing:?}");
    assert!(ids(&reader.list_unsent(None, 100).unwrap()).iter().all(|item| differing.contains(item)), "the unsent of the index, which leaves out what is left here");
}
