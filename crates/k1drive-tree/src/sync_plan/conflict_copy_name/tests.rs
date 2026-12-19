use std::ffi::OsStr;

use crate::folded_name::FoldedName;
use super::*;

fn name_of(name: &str, attempt: u32) -> String {
    make_conflict_copy_name(OsStr::new(name), None, "pc", attempt).into_string().unwrap()
}

#[test]
fn the_computers_name_goes_before_the_extension_and_a_later_attempt_adds_its_number() {
    assert_eq!(name_of("Report.docx", 1), "Report-pc.docx");
    assert_eq!(name_of("Report.docx", 2), "Report-pc-2.docx");
    assert_eq!(name_of("archive.tar.gz", 1), "archive.tar-pc.gz");
    assert_eq!(name_of(".bashrc", 1), ".bashrc-pc", "a leading dot begins no extension");
    assert_eq!(name_of("notes", 3), "notes-pc-3");
}

/// A web link's extension is the folder's, and stays whole: the cloud is sent the name without
/// it, so that the conflict copy's name is the item's there too.
#[test]
fn the_computers_name_goes_before_all_of_a_web_links_extension() {
    let name_of = |name: &str, attempt| make_conflict_copy_name(OsStr::new(name), Some(".onenote.html"), "pc", attempt);
    assert_eq!(name_of("Notes.onenote.html", 1), "Notes-pc.onenote.html");
    assert_eq!(name_of("Notes.onenote.html", 2), "Notes-pc-2.onenote.html");
    assert_eq!(name_of("Notes.txt", 1), "Notes-pc.txt", "a web link named here without its extension");
}

#[test]
fn a_name_too_long_for_a_directory_entry_is_cut_before_what_is_added_between_two_letters() {
    let long = format!("{}.txt", "é".repeat(126));
    let copy = name_of(&long, 2);
    assert_eq!(copy, format!("{}-pc-2.txt", "é".repeat(123)));
    assert!(copy.len() <= k1drive_fs::directory_entry_name::NAME_MAX);
}

#[test]
fn a_part_after_the_last_dot_that_leaves_no_room_is_cut_too() {
    assert_eq!(name_of(&format!("a.{}", "b".repeat(253)), 1), format!("a.{}-pc", "b".repeat(250)));
    let notebook = format!("a.{}.onenote.html", "b".repeat(240));
    let copy = make_conflict_copy_name(OsStr::new(&notebook), Some(".onenote.html"), "pc", 1);
    assert_eq!(copy.to_str().unwrap(), format!("a.{}-pc.onenote.html", "b".repeat(237)));
}

#[test]
fn a_name_that_is_not_utf8_gets_a_conflict_copys_name_too() {
    use std::os::unix::ffi::OsStrExt;
    let copy = make_conflict_copy_name(OsStr::from_bytes(b"a\xff.txt"), None, "pc", 1);
    assert_eq!(copy.as_bytes(), b"a\xff-pc.txt");
}

#[test]
fn the_first_name_that_is_not_taken_as_cloud_compares_names_is_the_free_one() {
    let onedrives = crate::folded_name::ONEDRIVES;
    let taken = [FoldedName::of(OsStr::new("a-pc.txt"), onedrives), FoldedName::of(OsStr::new("a-pc-2.txt"), onedrives)];
    let free = find_free_conflict_copy_name(OsStr::new("A.txt"), None, "PC", |name| taken.contains(&FoldedName::of(name, onedrives)));
    assert_eq!(free, Some("A-PC-3.txt".into()));
    assert_eq!(find_free_conflict_copy_name(OsStr::new("A.txt"), None, "PC", |_| false), Some("A-PC.txt".into()));
    assert_eq!(find_free_conflict_copy_name(OsStr::new("A.txt"), None, "PC", |_| true), None, "after {CONFLICT_COPY_NAME_TRIES} names");
}
