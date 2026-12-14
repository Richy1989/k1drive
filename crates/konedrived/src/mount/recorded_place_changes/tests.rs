use std::path::Path;

use konedrive_tree::{ItemPlace, LocalItemId, LocalVersionChange, PlaceChangeRowWrite};

use super::*;
use crate::folder::disk::{make_aside_entry_name, ASIDE_ENTRY_PREFIX};
use crate::mount::item_fixture::ItemFixture;
use crate::mount::place_changes::DirectoryMarks;

fn list_records(fixture: &ItemFixture) -> Vec<PlaceChangeRecord> {
    fixture.write_rows(|store| store.item_store().list_place_change_records()).into_iter().map(|(_, record)| record).collect()
}

fn list_aside_entries(fixture: &ItemFixture) -> Vec<String> {
    let names = std::fs::read_dir(fixture.folder()).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned());
    names.filter(|name| name.starts_with(ASIDE_ENTRY_PREFIX)).collect()
}

fn take_downs(fixture: &ItemFixture) -> Vec<TakeDownCause> {
    crate::panic::lock(&fixture.take_downs).clone()
}

fn place(name: &str) -> ItemPlace {
    ItemPlace { parent_local_item_id: LocalItemId::ROOT, name: name.into() }
}

/// The file of `item` moved from `a.txt` to `b.txt` on record, its rows not written: what
/// `commit` answers then, on the write-operation thread.
fn move_and_commit(fixture: &ItemFixture, item: LocalItemId, commit: impl FnOnce(&mut TreeStore, PlaceChangeRecordId) -> Result<RowsCommit<()>, TreeError> + Send + 'static) -> Result<(), CommitRefusal> {
    let owner = Arc::clone(&fixture.recorded_place_changes);
    fixture.run_on_write_operation_thread(move || {
        let recorded = owner.record(PlaceChangeRecord::MoveEntry { item, from: place("a.txt"), to: place("b.txt") }).expect("the record is written");
        let (moved, ()) = recorded.change_disk(|change| change.move_entry(Path::new("a.txt"), Path::new("b.txt"), &DirectoryMarks::new()).map(|undo| ((), undo))).expect("the file is moved");
        moved.commit(commit)
    })
}

#[test]
fn a_change_whose_rows_are_written_takes_its_record_and_removes_what_was_set_aside() {
    let fixture = ItemFixture::new();
    let item = fixture.make_own_file("a.txt", b"a").local_item_id;
    let owner = Arc::clone(&fixture.recorded_place_changes);
    let written = fixture.run_on_write_operation_thread(move || {
        let recorded = owner.record(PlaceChangeRecord::SetAside { item, place: place("a.txt"), aside_name: make_aside_entry_name(item) }).expect("the record is written");
        let (set_aside, ()) = recorded.change_disk(|change| change.set_aside(Path::new("a.txt"), item).map(|undo| ((), undo))).expect("the file is set aside");
        set_aside.commit(move |store, record| store.item_store().settle_place_change_record(record, &PlaceChangeRowWrite::LocalVersion(LocalVersionChange::Removed { item })).map(RowsCommit::Written))
    });
    assert_eq!(written.expect("the rows are written"), item);
    assert_eq!(list_records(&fixture), [], "the record went with the rows");
    assert_eq!(list_aside_entries(&fixture), Vec::<String>::new(), "what was set aside is removed for good");
    assert!(fixture.find_item_at("a.txt").is_none());
    assert_eq!(fixture.read_disk_file("a.txt"), None);
}

#[test]
fn a_change_the_disk_refuses_leaves_no_record() {
    let fixture = ItemFixture::new();
    let item = fixture.make_own_file("a.txt", b"a").local_item_id;
    fixture.write_disk_file("b.txt", b"what no row says");
    let owner = Arc::clone(&fixture.recorded_place_changes);
    let refusals = fixture.run_on_write_operation_thread(move || {
        let record = PlaceChangeRecord::MoveEntry { item, from: place("a.txt"), to: place("b.txt") };
        let held = owner.record(record.clone()).unwrap().change_disk(|change| change.move_entry(Path::new("a.txt"), Path::new("b.txt"), &DirectoryMarks::new()).map(|undo| ((), undo)));
        // The place change ended: another begins.
        let refused = owner.record(record).unwrap().change_disk(|_| Err::<((), PlaceUndo), _>(PlaceRefusal::Disk { errno: libc::ENOSPC, path: "b.txt".into() }));
        (held.err(), refused.err())
    });
    assert_eq!(refusals, (Some(PlaceRefusal::PlaceHeld { path: "b.txt".into() }), Some(PlaceRefusal::Disk { errno: libc::ENOSPC, path: "b.txt".into() })));
    assert_eq!(list_records(&fixture), []);
    assert_eq!(take_downs(&fixture), []);
    assert_eq!(fixture.read_disk_file("a.txt").as_deref(), Some(&b"a"[..]));
    assert_eq!(fixture.read_disk_file("b.txt").as_deref(), Some(&b"what no row says"[..]), "nothing is replaced");
}

/// An entry set aside for a move over it, which the move failed and which could not be put
/// back: the disk is not what the rows say.
#[test]
fn a_change_refused_with_an_entry_not_put_back_keeps_its_record_and_asks_for_the_take_down() {
    let fixture = ItemFixture::new();
    let displaced = fixture.make_own_file("doc.txt", b"the user's file").local_item_id;
    let moved = fixture.make_own_file("doc.new", b"saved").local_item_id;
    let owner = Arc::clone(&fixture.recorded_place_changes);
    let refused = fixture.run_on_write_operation_thread(move || {
        let record = PlaceChangeRecord::MoveEntryOver { item: moved, from: place("doc.new"), to: place("doc.txt"), replaced: displaced, aside_name: make_aside_entry_name(displaced) };
        owner.record(record).unwrap().change_disk(|_| Err::<((), PlaceUndo), _>(PlaceRefusal::NotPutBack { errno: libc::ENOSPC, path: "doc.txt".into() })).err()
    });
    assert_eq!(refused, Some(PlaceRefusal::NotPutBack { errno: libc::ENOSPC, path: "doc.txt".into() }));
    assert!(matches!(list_records(&fixture)[..], [PlaceChangeRecord::MoveEntryOver { replaced, .. }] if replaced == displaced), "the record stands for the check at start");
    assert_eq!(take_downs(&fixture), [TakeDownCause::UndoFailed { path: "doc.txt".into() }]);
    assert!(!fixture.access_mode_switch.is_read_write(), "the folder takes no further change");
}

#[test]
fn a_commit_that_finds_the_rows_changed_or_fails_takes_the_disk_back_and_the_record() {
    let fixture = ItemFixture::new();
    let item = fixture.make_own_file("a.txt", b"a").local_item_id;

    let rows_changed = move_and_commit(&fixture, item, |_, _| Ok(RowsCommit::RowsChanged));
    assert!(matches!(rows_changed, Err(CommitRefusal::RowsChanged)), "{rows_changed:?}");
    let failed = move_and_commit(&fixture, item, |_, _| Err(TreeError::Io(std::io::Error::other("the store's disk is full"))));
    assert!(matches!(failed, Err(CommitRefusal::Store(TreeError::Io(_)))), "{failed:?}");

    assert_eq!(list_records(&fixture), []);
    assert_eq!(take_downs(&fixture), []);
    assert_eq!(fixture.read_disk_file("a.txt").as_deref(), Some(&b"a"[..]), "the file is back under its name");
    assert_eq!(fixture.read_disk_file("b.txt"), None);
    fixture.assert_rows_and_disk_agree();
}

#[test]
fn an_undo_that_fails_keeps_the_record_and_asks_for_the_take_down() {
    let fixture = ItemFixture::new();
    let item = fixture.make_own_file("a.txt", b"a").local_item_id;
    // The rows changed, and the name the file is to go back to is taken on disk by then.
    let in_the_way = fixture.disk_path("a.txt");
    let committed = move_and_commit(&fixture, item, move |_, _| {
        std::fs::write(&in_the_way, b"in the way").unwrap();
        Ok(RowsCommit::RowsChanged)
    });
    let Err(CommitRefusal::UndoFailed(failure)) = committed else { panic!("the undo fails: {committed:?}") };
    assert_eq!((failure.path, failure.error.raw_os_error()), (PathBuf::from("b.txt"), Some(libc::EEXIST)));
    assert!(matches!(list_records(&fixture)[..], [PlaceChangeRecord::MoveEntry { .. }]), "the record stands for the check at start");
    assert_eq!(take_downs(&fixture), [TakeDownCause::UndoFailed { path: "b.txt".into() }]);
    assert!(!fixture.access_mode_switch.is_read_write(), "the folder takes no further change");
}

#[test]
fn a_change_with_no_record_writes_none_and_commits_without_one() {
    let fixture = ItemFixture::new();
    let owner = Arc::clone(&fixture.recorded_place_changes);
    let given = fixture.run_on_write_operation_thread(move || {
        let recorded = owner.record_if_any(None).unwrap();
        let (nothing, ()) = recorded.change_disk(|_| Ok(((), PlaceUndo::Nothing))).unwrap();
        nothing.commit(|_, record| Ok(RowsCommit::Written(record)))
    });
    assert_eq!(given.unwrap(), None);
    assert_eq!(list_records(&fixture), []);
}

#[test]
fn a_record_written_after_a_read_is_written_only_when_the_read_asks_for_it() {
    let fixture = ItemFixture::new();
    let owner = Arc::clone(&fixture.recorded_place_changes);
    let item = fixture.make_own_file("a.txt", b"a").local_item_id;
    let (none, read, records_while_recorded) = fixture.run_on_write_operation_thread(move || {
        let none = owner.record_after(|_| Ok(Err::<(PlaceChangeRecord, ()), _>("nothing to change"))).unwrap();
        let none = none.map(|(recorded, ())| recorded.forget()).err();
        let some = owner.record_after(move |store| Ok(Ok::<_, ()>((PlaceChangeRecord::MoveEntry { item, from: place("a.txt"), to: place("b.txt") }, store.item_store().reader().find_item(item)?.is_some())))).unwrap();
        let (recorded, read) = some.expect("the read asks for a record");
        let records = owner.store.call_blocking(|store| store.item_store().list_place_change_records()).unwrap().len();
        recorded.forget();
        (none, read, records)
    });
    assert_eq!(none, Some("nothing to change"));
    assert!(read, "what the read answered comes back");
    assert_eq!(records_while_recorded, 1);
    assert_eq!(list_records(&fixture), []);
}
