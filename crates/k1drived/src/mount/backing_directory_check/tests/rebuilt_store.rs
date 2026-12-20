//! A store that was lost and made again: the rows are made from the disk, a marked entry
//! bound to the id of its mark, an unmarked one new.

use std::collections::BTreeSet;

use k1drive_tree::{ContentPresence, ContentVersion, ItemKind};

use super::{changed_here, content, folder, found, reference, DiskFinding, Folder, MTIME};

/// A backing directory as a daemon left it, and no row but the root's.
fn tree_with_no_rows() -> Folder {
    let f = folder();
    f.make_directory("docs");
    f.mark_directory("docs", "D");
    f.write("docs/a.txt", b"aaa");
    f.mark_copy("docs/a.txt", "A");
    f.make_directory("docs/sub");
    f.mark_directory("docs/sub", "S");
    f.write("docs/sub/b.txt", b"bbbb");
    f.mark_copy("docs/sub/b.txt", "B");
    f.make_directory("mine");
    f.write("mine/own.txt", b"own");
    f.write("top.txt", b"top");
    f
}

#[test]
fn every_marked_entry_is_bound_to_the_id_of_its_mark_and_an_unmarked_one_is_new() {
    let mut f = tree_with_no_rows();
    let findings = f.check();
    assert_eq!(found(&findings), [(DiskFinding::Made, 3), (DiskFinding::MarkedWithoutRow, 4)]);
    assert_eq!(findings.unresolved(), []);
    for (path, id) in [("docs", "D"), ("docs/a.txt", "A"), ("docs/sub", "S"), ("docs/sub/b.txt", "B")] {
        assert_eq!(f.row(path).unwrap().cloud_item, Some(reference("d1", id)), "{path}");
        assert_eq!(f.mark_of(path).as_deref(), Some(id), "{path}: the mark stays");
    }
    for path in ["mine", "mine/own.txt", "top.txt"] {
        assert_eq!(f.row(path).unwrap().cloud_item, None, "{path}");
    }
    // A whole copy is taken with the content its content tag mark tells, with no hash: the plan
    // compares it with what a listing brings. Nothing is agreed on yet.
    let a = f.row("docs/a.txt").unwrap();
    assert_eq!(content(&a), Some(ContentVersion::Hashed { size: 3, mtime: MTIME, mtime_nsec: 0, hash: None, content_tag: Some("c-A".into()) }));
    assert_eq!((a.content_presence, a.synced_place.clone(), a.synced_content.clone(), a.cloud.clone()), (ContentPresence::OnDisk, None, None, None));
    assert_eq!(content(&f.row("top.txt").unwrap()), changed_here(3, 1));
    f.assert_settled();
}

/// A file that carries the id alone holds the person's bytes.
#[test]
fn a_file_marked_with_an_id_alone_is_bound_with_its_bytes_as_content_changed_here() {
    let mut f = folder();
    f.write("saved.txt", b"saved by rename");
    xattr::set(f.disk("saved.txt"), k1drive_fs::placeholder::XATTR_ITEM_ID, b"A").unwrap();
    let findings = f.check();
    assert_eq!((found(&findings), findings.unresolved()), (vec![(DiskFinding::MarkedWithoutRow, 1)], &[][..]));
    let row = f.row("saved.txt").unwrap();
    assert_eq!((row.cloud_item.clone(), content(&row), row.content_presence), (Some(reference("d1", "A")), changed_here(15, 1), ContentPresence::OnDisk));
    f.assert_settled();
}

#[test]
fn a_marked_entry_no_row_has_is_bound_in_the_drive_of_the_nearest_directory_of_cloud_above_it() {
    let mut f = folder();
    f.directory_of_drive("shared", "d2", "S");
    f.make_directory("shared/inner");
    f.write("shared/inner/x.bin", b"x");
    f.mark_copy("shared/inner/x.bin", "X");
    f.write("y.bin", b"y");
    f.mark_copy("y.bin", "Y");
    assert_eq!(found(&f.check()), [(DiskFinding::NothingChanged, 1), (DiskFinding::Made, 1), (DiskFinding::MarkedWithoutRow, 2)]);
    assert_eq!(f.row("shared/inner/x.bin").unwrap().cloud_item, Some(reference("d2", "X")));
    assert_eq!(f.row("y.bin").unwrap().cloud_item, Some(reference("d1", "Y")));
}

/// Two shortcuts' directories into one drive: what is in each that no row has is bound in that
/// drive, as an item of the folder shown there, and each directory is marked with its folder. A
/// store lost afterwards has both folders again from the marks, with what is in them. Each check says
/// which file systems it bound something in: the second of the kept store that of the one folder that
/// has a new file.
#[test]
fn what_is_in_a_shortcuts_directory_is_of_its_shared_folder_also_after_a_lost_store() {
    let mut kept = folder();
    for (path, id, target) in [("shared", "S", "T"), ("other", "S2", "U")] {
        let shortcut = kept.cloud_directory(path, id);
        kept.make_shortcut(shortcut, "d2", target);
        kept.make_directory(format!("{path}/inner"));
        kept.mark_directory(format!("{path}/inner"), &format!("{target}-I"));
    }
    kept.write("shared/x.bin", b"x");
    kept.mark_copy("shared/x.bin", "X");
    assert_shows_shared_folders(&mut kept, &["T", "U"]);
    kept.write("other/y.bin", b"y");
    kept.mark_copy("other/y.bin", "Y");
    assert_shows_shared_folders(&mut kept, &["U"]);
    assert_eq!([kept.shared_folder_mark_of("shared"), kept.shared_folder_mark_of("other"), kept.shared_folder_mark_of("shared/inner")], [Some("d2/T".to_owned()), Some("d2/U".to_owned()), None]);

    let mut lost = folder();
    for (path, id, target) in [("shared", "S", "T"), ("other", "S2", "U")] {
        lost.make_directory(path);
        lost.mark_directory(path, id);
        lost.mark_shared_folder(path, &format!("d2/{target}"));
        lost.make_directory(format!("{path}/inner"));
        lost.mark_directory(format!("{path}/inner"), &format!("{target}-I"));
    }
    lost.write("shared/x.bin", b"x");
    lost.mark_copy("shared/x.bin", "X");
    assert_shows_shared_folders(&mut lost, &["ROOT", "T", "U"]);
}

/// After a check of `f`, `shared` is the shortcut `S` with the folder `T` of `d2` and `other` `S2`
/// with `U`, each with what is in it; and it bound entries by their marks in the file systems of the
/// folders `bound_in`.
fn assert_shows_shared_folders(f: &mut Folder, bound_in: &[&str]) {
    let findings = f.check();
    assert_eq!(findings.unresolved(), []);
    let file_systems = f.store.item_store().reader().read_cloud_file_systems().unwrap();
    let folders: BTreeSet<_> = findings.bound_by_mark_in().iter().map(|id| file_systems.find(*id).unwrap().folder.item_id.as_str().to_owned()).collect();
    assert_eq!(folders, bound_in.iter().map(|folder| (*folder).to_owned()).collect());
    for (path, drive, id, folder) in [("shared", "d1", "S", "ROOT"), ("shared/inner", "d2", "T-I", "T"), ("shared/x.bin", "d2", "X", "T"), ("other", "d1", "S2", "ROOT"), ("other/inner", "d2", "U-I", "U")] {
        let row = f.row(path).unwrap();
        assert_eq!(row.cloud_item, Some(reference(drive, id)), "{path}");
        assert_eq!(file_systems.find(row.cloud_file_system).unwrap().folder, reference(drive, folder), "{path}");
    }
}

/// A folder a daemon left: `docs` (D) with the clean copy `z.txt` (A), and `zdir` (Z) with
/// the clean copy `in.txt` (I).
fn folder_before_the_rebuild() -> Folder {
    let mut f = folder();
    f.cloud_directory("docs", "D");
    f.copy("docs/z.txt", b"aaa", "A");
    f.cloud_directory("zdir", "Z");
    f.copy("zdir/in.txt", b"iii", "I");
    f
}

/// The store is rebuilt, the check runs, and a listing says what the cloud has: what the
/// check found, with the plan asked that nothing is moved or removed in the cloud.
fn check_after_rebuild(f: &mut Folder) -> Vec<(DiskFinding, usize)> {
    let cloud = f.rebuild_store();
    let findings = f.check();
    assert_eq!(findings.unresolved(), []);
    f.write_listing(&cloud);
    f.assert_plan_sends_no_removal_or_move("after a rebuilt store");
    found(&findings)
}

/// `cp -a docs/z.txt docs/a.txt`, and the store rebuilt before the next start.
/// The copy sorts first, was bound, and the plan sent a move of the item to the copy's name.
#[test]
fn an_id_a_file_and_its_copy_carry_binds_neither_and_both_are_new_without_their_marks() {
    let mut f = folder_before_the_rebuild();
    f.copy_with_marks("docs/z.txt", "docs/a.txt");
    assert_eq!(check_after_rebuild(&mut f), [(DiskFinding::Made, 2), (DiskFinding::MarkedWithoutRow, 3)]);
    for copy in ["docs/a.txt", "docs/z.txt"] {
        assert_eq!((f.row(copy).unwrap().cloud_item, f.mark_of(copy), f.copy_marks_of(copy)), (None, None, (false, None)), "{copy}");
    }
    assert_eq!(f.row("zdir/in.txt").unwrap().cloud_item, Some(reference("d1", "I")), "an id one entry carries binds it");
    f.assert_settled();
    // Rebuilt again: the marks are gone, and nothing is bound by them.
    assert_eq!(check_after_rebuild(&mut f), [(DiskFinding::Made, 2), (DiskFinding::MarkedWithoutRow, 3)]);
}

/// `ln docs/z.txt docs/a.txt` with the rows intact, and the store rebuilt
/// later. The file has one set of marks for both names: they are left as they are, and
/// while both names carry the id it binds neither, at this start and at every later one.
#[test]
fn an_id_two_names_of_one_file_carry_binds_neither_and_the_marks_of_the_file_are_left() {
    let mut f = folder_before_the_rebuild();
    f.link("docs/z.txt", "docs/a.txt");
    assert_eq!(found(&f.check()), [(DiskFinding::NothingChanged, 4), (DiskFinding::Made, 1)]);
    for _ in 0..2 {
        assert_eq!(check_after_rebuild(&mut f), [(DiskFinding::Made, 2), (DiskFinding::MarkedWithoutRow, 3)]);
        for name in ["docs/a.txt", "docs/z.txt"] {
            assert_eq!((f.row(name).unwrap().cloud_item, f.mark_of(name).as_deref()), (None, Some("A")), "{name}");
        }
        f.assert_settled();
    }
}

/// `cp -a zdir adir`, rebuilt store. The whole directory of the cloud was
/// renamed to the copy's name.
#[test]
fn an_id_a_directory_and_its_copy_carry_binds_neither_nor_what_is_in_them() {
    let mut f = folder_before_the_rebuild();
    f.make_directory("adir");
    f.mark_directory("adir", "Z");
    f.copy_with_marks("zdir/in.txt", "adir/in.txt");
    assert_eq!(check_after_rebuild(&mut f), [(DiskFinding::Made, 4), (DiskFinding::MarkedWithoutRow, 2)]);
    for copy in ["adir", "zdir", "adir/in.txt", "zdir/in.txt"] {
        assert_eq!((f.row(copy).unwrap().cloud_item, f.mark_of(copy)), (None, None), "{copy}");
    }
    f.assert_settled();
}

/// An entry bound by its mark alone has nothing agreed on: where the cloud has the item is
/// the listing's to say and the plan's to compare.
#[test]
fn a_row_bound_by_a_mark_is_bound_with_nothing_agreed_on() {
    let mut f = folder_before_the_rebuild();
    f.rename("docs/z.txt", "moved.txt");
    f.rebuild_store();
    assert_eq!(found(&f.check()), [(DiskFinding::MarkedWithoutRow, 4)]);
    let row = f.row("moved.txt").unwrap();
    assert_eq!((row.cloud_item.clone(), row.synced_place.clone(), row.synced_content.clone(), row.cloud.clone()), (Some(reference("d1", "A")), None, None, None));
}

/// The id is one a row has that the folder does not show: no row is bound to it again.
#[test]
fn an_entry_marked_with_an_id_a_row_the_folder_does_not_show_has_is_new() {
    let mut f = folder();
    let listed = f.store.item_store().make_cloud_item(&reference("d1", "A"), ItemKind::File, k1drive_tree::CloudFileSystemId::OWN).unwrap();
    f.write("a.txt", b"aaa");
    f.mark_copy("a.txt", "A");
    let before = f.item(listed);
    assert_eq!(found(&f.check()), [(DiskFinding::Made, 1)]);
    assert_eq!((f.row("a.txt").unwrap().cloud_item, f.mark_of("a.txt")), (None, None));
    assert_eq!(f.item(listed), before);
}
