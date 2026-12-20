//! Rename: the two decisions' cases, and each rename over the fixture.

use k1drive_tree::{ContentVersion, FileSyncState};

use super::*;
use crate::mount::item_fixture::{cloud_id_of, ItemFixture};
use crate::mount::item_write_operations::tests::{bind, list_names_told_taken, make_row, operations_with_activity, take_off_disk, OperationPoint, OperationsFixture};
use crate::mount::item_write_operations::{HolderOwner, MadeKind, NotShownReason};
use crate::mount::mount_take_down::TakeDownCause;

/// The rename of `moved`, which is on disk, into a directory the folder shows, to a name
/// nothing has.
fn case(moved: Item) -> RenameCase {
    RenameCase {
        moved: Some(moved),
        moved_path: Some("a/x".into()),
        new_directory: Some(make_row(3, ItemKind::Directory)),
        new_directory_path: Some("b".into()),
        new_directory_marks: vec![None],
        displaced: None,
        holder_not_shown: None,
        has_the_name_in_cloud: false,
        is_displaced_empty: true,
        is_into_itself: false,
        mode: RenameMode::Replace,
        is_new_name_hidden: false,
        is_new_name_ignored: false,
    }
}

#[test]
fn each_case_of_a_rename_is_decided() {
    let (file, directory) = (make_row(5, ItemKind::File), make_row(6, ItemKind::Directory));
    let (other_file, other_directory) = (make_row(7, ItemKind::File), make_row(8, ItemKind::Directory));
    for moved in [&file, &directory] {
        let item = moved.local_item_id;
        assert_eq!(decide_rename(&case(moved.clone())), Ok(RenameDecision::Move { item, is_name_ignored: false }));
        assert_eq!(decide_rename(&RenameCase { is_new_name_ignored: true, ..case(moved.clone()) }), Ok(RenameDecision::Move { item, is_name_ignored: true }));
        assert_eq!(decide_rename(&RenameCase { mode: RenameMode::NoReplace, ..case(moved.clone()) }), Ok(RenameDecision::Move { item, is_name_ignored: false }), "nothing is there to keep");
        assert_eq!(decide_rename(&RenameCase { mode: RenameMode::Exchange, displaced: Some(other_file.clone()), ..case(moved.clone()) }), Err(Errno::EINVAL), "an exchange");
        assert_eq!(decide_rename(&RenameCase { new_directory: None, ..case(moved.clone()) }), Err(Errno::ENOENT));
        assert_eq!(decide_rename(&RenameCase { is_new_name_hidden: true, ..case(moved.clone()) }), Err(Errno::EPERM));
        assert_eq!(decide_rename(&RenameCase { displaced: Some(moved.clone()), ..case(moved.clone()) }), Ok(RenameDecision::Nothing), "the same place");
        assert_eq!(decide_rename(&RenameCase { displaced: Some(moved.clone()), mode: RenameMode::NoReplace, ..case(moved.clone()) }), Ok(RenameDecision::Nothing));
        // An item of the cloud is moved as one that is not: also into a directory that is
        // left here, not refused `EXDEV`.
        assert_eq!(decide_rename(&RenameCase { is_new_name_ignored: true, ..case(bind(moved.clone())) }), Ok(RenameDecision::Move { item, is_name_ignored: true }));
    }
    assert_eq!(decide_rename(&RenameCase { moved: None, moved_path: None, ..case(file.clone()) }), Err(Errno::ENOENT), "nothing at the old place");
    // The order: the new directory, the new name, then what moves.
    assert_eq!(decide_rename(&RenameCase { moved: None, is_new_name_hidden: true, ..case(file.clone()) }), Err(Errno::EPERM));
    assert_eq!(decide_rename(&RenameCase { moved: None, new_directory: None, is_new_name_hidden: true, ..case(file.clone()) }), Err(Errno::ENOENT));
    // A directory into itself or below.
    assert_eq!(decide_rename(&RenameCase { is_into_itself: true, ..case(directory.clone()) }), Err(Errno::EINVAL));
    assert_eq!(decide_rename(&RenameCase { is_into_itself: true, displaced: Some(other_directory.clone()), ..case(directory.clone()) }), Err(Errno::EINVAL));
    // Over an entry.
    let over = |moved: &Item, displaced: &Item| RenameCase { displaced: Some(displaced.clone()), ..case(moved.clone()) };
    assert_eq!(decide_rename(&over(&file, &other_file)), Ok(RenameDecision::SaveOver { replacing: file.local_item_id, replaced: other_file.local_item_id }));
    assert_eq!(decide_rename(&over(&file, &take_off_disk(bind(other_file.clone())))), Ok(RenameDecision::SaveOver { replacing: file.local_item_id, replaced: other_file.local_item_id }), "over a file that is not on disk");
    assert_eq!(decide_rename(&over(&directory, &other_directory)), Ok(RenameDecision::SaveOver { replacing: directory.local_item_id, replaced: other_directory.local_item_id }));
    assert_eq!(decide_rename(&RenameCase { is_displaced_empty: false, ..over(&directory, &other_directory) }), Err(Errno::ENOTEMPTY));
    assert_eq!(decide_rename(&over(&file, &other_directory)), Err(Errno::EISDIR));
    assert_eq!(decide_rename(&over(&directory, &other_file)), Err(Errno::ENOTDIR));
    // No file replaces a web link: its content is written by no program.
    let web_link = Item { cloud_web_link_extension: Some(".gsheet.html".into()), ..bind(other_file.clone()) };
    assert_eq!(decide_rename(&over(&file, &web_link)), Err(Errno::EPERM));
    assert_eq!(decide_rename(&over(&directory, &web_link)), Err(Errno::ENOTDIR));
    assert_eq!(decide_rename(&case(web_link.clone())), Ok(RenameDecision::Move { item: web_link.local_item_id, is_name_ignored: false }), "a web link itself moves");
    for (moved, displaced) in [(&file, &other_file), (&file, &other_directory), (&directory, &other_file), (&directory, &other_directory)] {
        assert_eq!(decide_rename(&RenameCase { mode: RenameMode::NoReplace, ..over(moved, displaced) }), Err(Errno::EEXIST), "the mode keeps what is there");
    }
    // A new name the cloud holds with an item the folder cannot show: in every mode, nothing shown being there to replace.
    let not_shown = |name_match| Some(HolderNotShown { item: LocalItemId::new(9), reason: NotShownReason::ShownAsWebLink, name_match, owner: HolderOwner::Account });
    for moved in [&file, &directory] {
        let item = moved.local_item_id;
        for mode in [RenameMode::Replace, RenameMode::NoReplace] {
            assert_eq!(decide_rename(&RenameCase { holder_not_shown: not_shown(NameMatch::Same), mode, ..case(moved.clone()) }), Err(Errno::EEXIST), "{mode:?}");
            assert_eq!(decide_rename(&RenameCase { holder_not_shown: not_shown(NameMatch::Folded), mode, ..case(moved.clone()) }), Err(Errno::EEXIST), "{mode:?}: as OneDrive compares names");
        }
        // An ignored name is never sent: only the very name is taken from it.
        assert_eq!(decide_rename(&RenameCase { holder_not_shown: not_shown(NameMatch::Folded), is_new_name_ignored: true, ..case(moved.clone()) }), Ok(RenameDecision::Move { item, is_name_ignored: true }));
        assert_eq!(decide_rename(&RenameCase { holder_not_shown: not_shown(NameMatch::Same), is_new_name_ignored: true, ..case(moved.clone()) }), Err(Errno::EEXIST));
        // The cloud has the moved item there under a name of this fold already: it judged the two apart, but for the very name.
        assert_eq!(decide_rename(&RenameCase { holder_not_shown: not_shown(NameMatch::Folded), has_the_name_in_cloud: true, ..case(bind(moved.clone())) }), Ok(RenameDecision::Move { item, is_name_ignored: false }));
        assert_eq!(decide_rename(&RenameCase { holder_not_shown: not_shown(NameMatch::Same), has_the_name_in_cloud: true, ..case(bind(moved.clone())) }), Err(Errno::EEXIST));
        // The same place is nothing to do; over an entry, the holder says first.
        assert_eq!(decide_rename(&RenameCase { holder_not_shown: not_shown(NameMatch::Folded), displaced: Some(moved.clone()), ..case(moved.clone()) }), Ok(RenameDecision::Nothing));
        assert_eq!(decide_rename(&RenameCase { holder_not_shown: not_shown(NameMatch::Folded), ..over(moved, if moved.kind == ItemKind::File { &other_file } else { &other_directory }) }), Err(Errno::EEXIST));
    }
    assert_eq!(decide_rename(&RenameCase { holder_not_shown: not_shown(NameMatch::Same), is_into_itself: true, ..case(directory.clone()) }), Err(Errno::EINVAL), "into itself first");
}

#[test]
fn each_case_of_what_a_rename_does_on_disk_is_decided() {
    let (file, directory) = (make_row(5, ItemKind::File), make_row(6, ItemKind::Directory));
    let (other_file, other_directory) = (make_row(7, ItemKind::File), make_row(8, ItemKind::Directory));
    let moving = RenameDecision::Move { item: file.local_item_id, is_name_ignored: false };
    let not_on_disk = |case: RenameCase| RenameCase { moved_path: None, ..case };
    assert_eq!(decide_rename_disk_change(&case(file.clone()), RenameDecision::Nothing), RenameDiskChange::Nothing);
    assert_eq!(decide_rename_disk_change(&case(file.clone()), moving), RenameDiskChange::MoveEntry { from: "a/x".into() });
    assert_eq!(decide_rename_disk_change(&not_on_disk(case(file.clone())), moving), RenameDiskChange::Nothing, "nothing of it is on disk");
    let saving = |replaced: &Item| RenameDecision::SaveOver { replacing: file.local_item_id, replaced: replaced.local_item_id };
    let over = |moved: &Item, displaced: Item| RenameCase { displaced: Some(displaced), ..case(moved.clone()) };
    // Whatever the displaced one has on disk, the place change looks: it sets aside what is there.
    for displaced in [other_file.clone(), take_off_disk(other_file.clone())] {
        assert_eq!(decide_rename_disk_change(&over(&file, displaced), saving(&other_file)), RenameDiskChange::MoveEntryOver { from: "a/x".into(), replaced: other_file.local_item_id });
    }
    assert_eq!(decide_rename_disk_change(&not_on_disk(over(&file, other_file.clone())), saving(&other_file)), RenameDiskChange::SetAside { replaced: other_file.local_item_id });
    assert_eq!(decide_rename_disk_change(&not_on_disk(over(&file, take_off_disk(other_file.clone()))), saving(&other_file)), RenameDiskChange::Nothing, "neither is on disk");
    // A displaced directory may be on disk whatever its row says.
    assert_eq!(decide_rename_disk_change(&not_on_disk(over(&directory, other_directory.clone())), saving(&other_directory)), RenameDiskChange::SetAside { replaced: other_directory.local_item_id });
}

#[test]
fn an_item_renamed_to_a_free_name_is_moved_on_disk_and_then_in_its_row() {
    let operations = OperationsFixture::new();
    let file = operations.fixture.make_own_file("old.txt", b"mine").local_item_id;
    let docs = operations.fixture.show_cloud_directory("docs").local_item_id;
    let (folder, store) = (operations.fixture.folder(), operations.fixture.store.clone());
    operations.run_at(OperationPoint::DiskChanged, move || {
        assert!(!folder.join("old.txt").exists() && folder.join("docs/new.txt").is_file(), "the disk first");
        let (row, records) = store.call_blocking(move |store| Ok((store.item_store().reader().find_path(file)?, store.item_store().list_place_change_records()?))).unwrap();
        assert_eq!(row, Some("old.txt".into()), "the row second");
        let (from, to) = (ItemPlace { parent_local_item_id: LocalItemId::ROOT, name: "old.txt".into() }, ItemPlace { parent_local_item_id: docs, name: "new.txt".into() });
        assert_eq!(records.into_iter().map(|(_, record)| record).collect::<Vec<_>>(), [PlaceChangeRecord::MoveEntry { item: file, from, to }]);
    });
    assert_eq!(operations.rename("old.txt", "docs/new.txt"), Ok(()));
    operations.clear_hook();
    assert_eq!(operations.id("docs/new.txt"), file, "the item is the same");
    assert_eq!(operations.fixture.read_disk_file("docs/new.txt").as_deref(), Some(&b"mine"[..]));
    assert!(!operations.fixture.disk_path("old.txt").exists());
    // The directory above the new place was made, and marked as the directory of the cloud it is.
    assert_eq!(operations.fixture.read_disk_marks("docs").cloud_item_id, Some(cloud_id_of("docs")));
    assert_eq!(operations.list_records(), []);
    // An item of the cloud moved here is a move to send; a new name the rules ignore is flagged.
    let copy = operations.fixture.show_cloud_file("doc.txt", b"the copy").local_item_id;
    operations.fixture.land_copy(copy, b"the copy");
    assert_eq!(operations.rename("doc.txt", "docs/doc.tmp"), Ok(()));
    let moved = operations.fixture.find_item(copy).unwrap();
    assert!(moved.is_name_ignored && moved.unsent_since.is_some() && moved.file_sync_state() == Some(FileSyncState::Synced));
    assert_eq!(operations.rename_as("docs/doc.tmp", "back.txt", RenameMode::NoReplace), Ok(()));
    assert!(!operations.fixture.find_item(copy).unwrap().is_name_ignored);
    // The same name again is nothing to do.
    assert_eq!(operations.rename("back.txt", "back.txt"), Ok(()));
    assert_eq!(operations.list_records(), []);
    operations.fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_directory_renamed_takes_what_is_in_it_with_one_row_written() {
    let operations = OperationsFixture::new();
    let directory = operations.fixture.make_own_directory("old").local_item_id;
    let inside = operations.fixture.make_own_file("old/inside.txt", b"inside");
    operations.fixture.make_own_directory("old/deeper");
    let deeper = operations.fixture.make_own_file("old/deeper/file.txt", b"deeper");
    assert_eq!(operations.rename("old", "new"), Ok(()));
    assert_eq!(operations.id("new"), directory);
    // The rows below it are as they were: they name their directory by its id.
    assert_eq!(operations.fixture.find_item(inside.local_item_id), Some(inside));
    assert_eq!(operations.fixture.find_item(deeper.local_item_id), Some(deeper));
    assert_eq!(operations.fixture.read_disk_file("new/deeper/file.txt").as_deref(), Some(&b"deeper"[..]));
    assert!(!operations.fixture.disk_path("old").exists());
    assert_eq!(operations.list_records(), []);
    operations.fixture.assert_rows_and_disk_agree();
    // A directory of the cloud with no directory on disk moves in its row alone.
    let remote = operations.fixture.show_cloud_directory("remote").local_item_id;
    operations.fixture.show_cloud_file("remote/file.txt", b"in OneDrive");
    assert_eq!(operations.rename("remote", "new/remote"), Ok(()));
    assert_eq!(operations.id("new/remote"), remote);
    assert!(operations.fixture.find_item_at("new/remote/file.txt").is_some() && !operations.fixture.disk_path("new/remote").exists());
    assert_eq!(operations.list_records(), []);
    operations.fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_file_saved_over_another_takes_its_binding_and_the_other_row_goes() {
    let operations = OperationsFixture::new();
    let original = operations.fixture.show_cloud_file("doc.txt", b"as it was").local_item_id;
    operations.fixture.land_copy(original, b"as it was");
    let saved = operations.fixture.make_own_file("doc.new", b"saved here").local_item_id;
    // With the disk changed and the row not written: the original is set aside under its
    // item's name, and the saved file has its place.
    let folder = operations.fixture.folder();
    operations.run_at(OperationPoint::DiskChanged, move || {
        assert_eq!(std::fs::read(folder.join(format!(".k1drive-aside-{original}"))).unwrap(), b"as it was");
        assert_eq!(std::fs::read(folder.join("doc.txt")).unwrap(), b"saved here");
    });
    assert_eq!(operations.rename("doc.new", "doc.txt"), Ok(()));
    let row = operations.fixture.find_item_at("doc.txt").unwrap();
    assert_eq!(row.local_item_id, saved, "the item the kernel holds is the saved file's");
    assert_eq!(row.cloud_item, Some(ItemFixture::cloud_reference_of("doc.txt")), "with the binding of the file it was saved over");
    assert_eq!((row.synced_content.clone(), row.file_sync_state()), (Some(ItemFixture::cloud_content_of(b"as it was")), Some(FileSyncState::ModifiedHere)));
    assert_eq!(row.cloud.as_ref().unwrap().content, Some(ItemFixture::cloud_content_of(b"as it was")), "OneDrive sees one item whose content changed");
    assert!(matches!(row.local.as_ref().unwrap().content, Some(ContentVersion::ChangedHere { size: 10, .. })), "the content is the saved one: {row:?}");
    assert_eq!(operations.fixture.find_item(original), None, "the other row went");
    assert_eq!(operations.fixture.read_disk_file("doc.txt").as_deref(), Some(&b"saved here"[..]));
    assert_eq!(operations.fixture.read_disk_marks("doc.txt").cloud_item_id, Some(cloud_id_of("doc.txt")), "marked as the copy of that item");
    assert_eq!((operations.list_aside_entries(), operations.list_records()), (vec![], vec![]), "what was displaced is removed for good after the row");
    operations.fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_file_renamed_over_a_file_that_is_not_on_disk_moves_with_nothing_set_aside() {
    let operations = OperationsFixture::new();
    // The displaced file is not on disk, and neither is the directory it is in.
    operations.fixture.show_cloud_directory("docs");
    let remote = operations.fixture.show_cloud_file("docs/remote.txt", b"in OneDrive").local_item_id;
    let saved = operations.fixture.make_own_file("saved.txt", b"saved here").local_item_id;
    let folder = operations.fixture.folder();
    operations.run_at(OperationPoint::DiskChanged, move || assert!(!std::fs::read_dir(&folder).unwrap().any(|entry| entry.unwrap().file_name().to_string_lossy().starts_with(".k1drive-aside-")), "nothing was there to set aside"));
    assert_eq!(operations.rename("saved.txt", "docs/remote.txt"), Ok(()));
    let row = operations.fixture.find_item_at("docs/remote.txt").unwrap();
    assert_eq!((row.local_item_id, row.cloud_item.clone()), (saved, Some(ItemFixture::cloud_reference_of("docs/remote.txt"))));
    assert_eq!(operations.fixture.find_item(remote), None);
    assert_eq!(operations.fixture.read_disk_file("docs/remote.txt").as_deref(), Some(&b"saved here"[..]));
    assert_eq!(operations.fixture.read_disk_marks("docs").cloud_item_id, Some(cloud_id_of("docs")), "the directory above was made, marked");
    assert_eq!(operations.fixture.read_disk_marks("docs/remote.txt").cloud_item_id, Some(cloud_id_of("docs/remote.txt")));
    assert_eq!(operations.list_records(), []);
    operations.fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_file_not_on_disk_is_renamed_with_no_disk_change() {
    let operations = OperationsFixture::new();
    let remote = operations.fixture.show_cloud_file("remote.txt", b"in OneDrive").local_item_id;
    let reached = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = std::sync::Arc::clone(&reached);
    operations.run_at(OperationPoint::RecordWritten, move || seen.store(true, std::sync::atomic::Ordering::SeqCst));
    assert_eq!(operations.rename("remote.txt", "renamed.txt"), Ok(()));
    assert_eq!(operations.id("renamed.txt"), remote);
    // Over another file that is not on disk: the rows alone again.
    let other = operations.fixture.show_cloud_file("other.txt", b"also in OneDrive").local_item_id;
    assert_eq!(operations.rename("renamed.txt", "other.txt"), Ok(()));
    assert!(!reached.load(std::sync::atomic::Ordering::SeqCst), "no name changed on disk: no record");
    assert_eq!(operations.id("other.txt"), remote);
    // Both are items of the cloud: each keeps its binding, and the displaced one is a removal to send.
    assert!(operations.fixture.find_item(other).is_some_and(|row| row.local.is_none() && row.cloud_item.is_some()));
    assert!(std::fs::read_dir(operations.fixture.folder()).unwrap().next().is_none(), "nothing is on disk");
    operations.fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_file_not_on_disk_renamed_over_a_file_on_disk_sets_that_one_aside() {
    let operations = OperationsFixture::new();
    let remote = operations.fixture.show_cloud_file("remote.txt", b"in OneDrive").local_item_id;
    let mine = operations.fixture.make_own_file("mine.txt", b"mine").local_item_id;
    let (folder, store) = (operations.fixture.folder(), operations.fixture.store.clone());
    operations.run_at(OperationPoint::DiskChanged, move || {
        assert_eq!(std::fs::read(folder.join(format!(".k1drive-aside-{mine}"))).unwrap(), b"mine");
        let records = store.call_blocking(|store| store.item_store().list_place_change_records()).unwrap();
        assert!(matches!(&records[..], [(_, PlaceChangeRecord::SetAside { item, .. })] if *item == mine), "{records:?}");
    });
    assert_eq!(operations.rename("remote.txt", "mine.txt"), Ok(()));
    assert_eq!(operations.id("mine.txt"), remote);
    assert_eq!(operations.fixture.find_item(mine), None);
    assert!(!operations.fixture.disk_path("mine.txt").exists(), "the file there now is not on disk");
    assert_eq!((operations.list_aside_entries(), operations.list_records()), (vec![], vec![]));
    operations.fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_directory_is_not_renamed_into_what_is_below_it() {
    let operations = OperationsFixture::new();
    operations.fixture.make_own_directory("top");
    operations.fixture.make_own_directory("top/below");
    assert_eq!(operations.rename("top", "top/inside"), Err(Errno::EINVAL));
    assert_eq!(operations.rename("top", "top/below/inside"), Err(Errno::EINVAL));
    // A name that only begins like it is another directory.
    operations.fixture.make_own_directory("top-other");
    assert_eq!(operations.rename("top", "top-other/inside"), Ok(()));
    assert!(operations.fixture.disk_path("top-other/inside/below").is_dir());
    assert_eq!(operations.list_records(), []);
}

#[test]
fn a_directory_over_a_directory_that_is_not_empty_is_refused() {
    let operations = OperationsFixture::new();
    let moved = operations.fixture.make_own_directory("moved").local_item_id;
    operations.fixture.make_own_directory("full");
    operations.fixture.make_own_file("full/inside.txt", b"inside");
    assert_eq!(operations.rename("moved", "full"), Err(Errno::ENOTEMPTY));
    assert!(operations.fixture.disk_path("moved").is_dir() && operations.fixture.disk_path("full/inside.txt").is_file());
    // Over an empty one it goes, and the empty one's row with it.
    let empty = operations.fixture.make_own_directory("empty").local_item_id;
    assert_eq!(operations.rename("moved", "empty"), Ok(()));
    assert_eq!((operations.id("empty"), operations.fixture.find_item(empty)), (moved, None));
    assert!(operations.fixture.disk_path("empty").is_dir() && !operations.fixture.disk_path("moved").exists());
    assert_eq!((operations.list_aside_entries(), operations.list_records()), (vec![], vec![]));
    // One the rows say is empty and the disk does not: the place is held.
    operations.fixture.make_own_directory("held");
    operations.fixture.write_disk_file("held/leftover.txt", b"what no row says");
    assert_eq!(operations.rename("empty", "held"), Err(Errno::EEXIST));
    assert_eq!(operations.fixture.read_disk_file("held/leftover.txt").as_deref(), Some(&b"what no row says"[..]));
    assert_eq!(operations.id("empty"), moved);
    assert_eq!(operations.list_records(), []);
}

#[test]
fn an_item_of_cloud_moved_into_a_directory_that_is_left_here_is_taken() {
    let operations = OperationsFixture::new();
    operations.make("cache", MadeKind::Directory).unwrap();
    let copy = operations.fixture.show_cloud_file("doc.txt", b"the copy").local_item_id;
    operations.fixture.land_copy(copy, b"the copy");
    assert_eq!(operations.rename("doc.txt", "cache/doc.txt"), Ok(()));
    let row = operations.fixture.find_item(copy).unwrap();
    assert_eq!(operations.id("cache/doc.txt"), copy);
    assert_eq!(row.cloud_item, Some(ItemFixture::cloud_reference_of("doc.txt")), "it stays an item of OneDrive");
    assert!(row.unsent_since.is_some(), "whose move is the plan's to judge");
    assert!(!operations.fixture.read_rows(move |reader| reader.is_ignored(copy)), "an item OneDrive has is never left here");
    assert_eq!(operations.fixture.read_disk_file("cache/doc.txt").as_deref(), Some(&b"the copy"[..]));
    operations.fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_rename_to_a_name_cloud_holds_with_an_item_not_shown_is_refused_and_told_once() {
    let (operations, activity) = operations_with_activity();
    let fixture = &operations.fixture;
    fixture.show_cloud_directory("Documents");
    let notebook = fixture.show_cloud_notebook("Documents/IT").local_item_id;
    fixture.make_own_directory("Documents/IT-soname-krasnov");
    fixture.make_own_file("notes.txt", b"mine");

    assert_eq!(operations.rename("Documents/IT-soname-krasnov", "Documents/IT"), Err(Errno::EEXIST));
    assert_eq!(operations.rename_as("Documents/IT-soname-krasnov", "Documents/it", RenameMode::NoReplace), Err(Errno::EEXIST), "as OneDrive compares names");
    assert_eq!(operations.rename("notes.txt", "Documents/IT"), Err(Errno::EEXIST), "a move from another directory");
    assert!(fixture.find_item_at("Documents/IT-soname-krasnov").is_some_and(|row| row.local.is_some()), "where it was");
    assert!(fixture.find_item_at("notes.txt").is_some());
    assert_eq!(operations.list_records(), [], "nothing was begun on disk");
    let told = fixture.folder().join("Documents/IT").display().to_string();
    assert_eq!(list_names_told_taken(&activity), [(told, "onenote".to_owned())], "told once, of the first name asked");

    // Another name is free.
    assert_eq!(operations.rename("Documents/IT-soname-krasnov", "Documents/IT work"), Ok(()));
    // The notebook itself is renamed as any file, to its own name in OneDrive too: it holds that name itself.
    for name in ["Documents/Plans.onenote.html", "Documents/IT"] {
        let from = fixture.find_item(notebook).and_then(|row| row.local).and_then(|local| local.place).unwrap().name;
        assert_eq!(operations.rename(&format!("Documents/{}", from.to_str().unwrap()), name), Ok(()), "{name}");
    }
    assert_eq!(list_names_told_taken(&activity).len(), 1);
    fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_rename_to_a_place_the_disk_holds_though_no_row_says_so_is_refused_and_replaces_nothing() {
    let operations = OperationsFixture::new();
    let file = operations.fixture.make_own_file("file.txt", b"file").local_item_id;
    operations.fixture.write_disk_file("leftover.txt", b"what no row says");
    assert_eq!(operations.rename("file.txt", "leftover.txt"), Err(Errno::EEXIST));
    assert_eq!(operations.fixture.read_disk_file("leftover.txt").as_deref(), Some(&b"what no row says"[..]));
    assert_eq!(operations.fixture.read_disk_file("file.txt").as_deref(), Some(&b"file"[..]));
    assert_eq!(operations.id("file.txt"), file);
    assert_eq!((operations.list_records(), operations.take_downs()), (vec![], vec![]), "the record of a change the disk refused is taken");
    operations.fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_row_refused_after_the_disk_renames_back_and_restores_what_was_displaced() {
    // To a free name: a row takes the place meanwhile.
    let operations = OperationsFixture::new();
    let file = operations.fixture.make_own_file("file.txt", b"file").local_item_id;
    operations.fixture.show_cloud_directory("docs");
    operations.take_place_at(OperationPoint::DiskChanged, "docs", "new.txt");
    assert_eq!(operations.rename("file.txt", "docs/new.txt"), Err(Errno::EEXIST));
    assert_eq!(operations.fixture.read_disk_file("file.txt").as_deref(), Some(&b"file"[..]), "moved back");
    assert!(!operations.fixture.disk_path("docs").exists(), "and the directory that was made above the new place is gone");
    assert_eq!(operations.fixture.find_item_at("file.txt").map(|row| row.local_item_id), Some(file));
    assert_eq!((operations.list_aside_entries(), operations.list_records(), operations.take_downs()), (vec![], vec![], vec![]));

    // Over an entry: the displaced directory gets something in it meanwhile, by its rows.
    let operations = OperationsFixture::new();
    let moved = operations.fixture.make_own_directory("moved").local_item_id;
    let displaced = operations.fixture.show_cloud_directory("displaced").local_item_id;
    operations.fixture.make_directory_on_disk(displaced);
    let store = operations.fixture.store.clone();
    operations.run_at(OperationPoint::DiskChanged, move || {
        let place = ItemPlace { parent_local_item_id: displaced, name: "came-meanwhile".into() };
        store.call_blocking(move |store| store.item_store().apply(&LocalVersionChange::Made { kind: ItemKind::Directory, place, content: None, is_name_ignored: false, replaced: None })).unwrap();
    });
    assert_eq!(operations.rename("moved", "displaced"), Err(Errno::ENOTEMPTY));
    assert!(operations.fixture.disk_path("moved").is_dir() && operations.fixture.disk_path("displaced").is_dir());
    assert_eq!(operations.fixture.read_disk_marks("displaced").cloud_item_id, Some(cloud_id_of("displaced")), "what was displaced is back under its name, as it was");
    assert_eq!(operations.fixture.read_disk_marks("moved").cloud_item_id, None);
    assert_eq!((operations.id("moved"), operations.id("displaced")), (moved, displaced));
    assert_eq!((operations.list_aside_entries(), operations.list_records(), operations.take_downs()), (vec![], vec![], vec![]));
}

#[test]
fn a_move_that_cannot_be_taken_back_asks_for_the_take_down_and_keeps_its_record() {
    let operations = OperationsFixture::new();
    let file = operations.fixture.make_own_file("file.txt", b"file").local_item_id;
    // The row is refused, and by then something is at the old name on disk: the entry
    // cannot move back, and nothing is replaced by trying.
    let (store, in_the_way) = (operations.fixture.store.clone(), operations.fixture.disk_path("file.txt"));
    operations.run_at(OperationPoint::DiskChanged, move || {
        let place = ItemPlace { parent_local_item_id: LocalItemId::ROOT, name: "new.txt".into() };
        store.call_blocking(move |store| store.item_store().apply(&LocalVersionChange::Made { kind: ItemKind::Directory, place, content: None, is_name_ignored: false, replaced: None })).unwrap();
        std::fs::write(&in_the_way, b"in the way").unwrap();
    });
    assert_eq!(operations.rename("file.txt", "new.txt"), Err(Errno::EIO));
    assert_eq!(operations.take_downs(), [TakeDownCause::UndoFailed { path: "new.txt".into() }]);
    assert!(!operations.fixture.access_mode_switch.is_read_write());
    assert!(matches!(operations.list_records()[..], [PlaceChangeRecord::MoveEntry { item, .. }] if item == file), "the record stands for the check at start");
    assert_eq!(operations.fixture.read_disk_file("file.txt").as_deref(), Some(&b"in the way"[..]));
    assert_eq!(operations.fixture.read_disk_file("new.txt").as_deref(), Some(&b"file"[..]));
}

#[test]
fn a_directory_with_a_file_open_for_writing_in_it_is_renamed_and_the_close_is_written() {
    let operations = OperationsFixture::new();
    operations.fixture.show_cloud_directory("old");
    let copy = operations.fixture.show_cloud_file("old/doc.txt", b"the copy").local_item_id;
    operations.fixture.land_copy(copy, b"the copy");
    let opened = operations.run(move |operations| operations.open_to_write(copy)).unwrap();
    assert_eq!(operations.rename("old", "new"), Ok(()));
    assert_eq!(operations.id("new/doc.txt"), copy);
    operations.write_through(opened.fh, b"changed in the renamed directory");
    operations.close(opened.fh);
    assert_eq!(operations.fixture.read_disk_file("new/doc.txt").as_deref(), Some(&b"changed in the renamed directory"[..]));
    let row = operations.fixture.find_item(copy).unwrap();
    assert_eq!((row.local.as_ref().unwrap().content.as_ref().unwrap().size(), row.content_before_write.clone(), row.file_sync_state()), (32, None, Some(FileSyncState::ModifiedHere)));
    assert_eq!(operations.list_records(), []);
    operations.fixture.assert_rows_and_disk_agree();
}
