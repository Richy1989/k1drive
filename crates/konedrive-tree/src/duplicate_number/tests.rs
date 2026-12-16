use std::ffi::{OsStr, OsString};

use super::{find_free_number, keep_number, show_with_number};

fn shown(name: &str, extension: Option<&str>, number: u32) -> OsString {
    show_with_number(OsStr::new(name), extension, number)
}

#[test]
fn a_number_stands_before_the_last_dot_and_before_a_web_links_extension() {
    assert_eq!(shown("Report.docx", None, 2), "Report (2).docx");
    assert_eq!(shown("archive.tar.gz", None, 3), "archive.tar (3).gz");
    assert_eq!(shown(".bashrc", None, 2), ".bashrc (2)");
    assert_eq!(shown("Makefile", None, 2), "Makefile (2)");
    assert_eq!(shown("Budget.gsheet.html", Some(".gsheet.html"), 2), "Budget (2).gsheet.html");
    assert_eq!(shown("v1.2.gdoc.html", Some(".gdoc.html"), 2), "v1 (2).2.gdoc.html");
    // An extension the name does not end with is no extension of it.
    assert_eq!(shown("Notes.txt", Some(".gdoc.html"), 2), "Notes (2).txt");
}

#[test]
fn a_name_too_long_for_its_number_is_cut_between_two_letters() {
    let long = format!("{}.txt", "я".repeat(126));
    let numbered = shown(&long, None, 2);
    assert!(numbered.len() <= 255, "{} bytes", numbered.len());
    assert!(numbered.to_str().is_some(), "cut between two letters");
    assert!(numbered.to_str().unwrap().ends_with(" (2).txt"));
}

#[test]
fn a_row_keeps_its_number_while_the_clouds_name_stays_and_loses_it_when_it_changes() {
    let report = OsStr::new("Report.docx");
    assert_eq!(keep_number(Some(OsStr::new("Report (2).docx")), Some(2), report, None), Some(2));
    assert_eq!(keep_number(Some(OsStr::new("Report (2).docx")), Some(2), OsStr::new("Final.docx"), None), None);
    // A name the cloud gives that looks numbered is the cloud's own name, and no number.
    assert_eq!(keep_number(Some(OsStr::new("Report (2).docx")), None, report, None), None);
    assert_eq!(keep_number(None, Some(2), report, None), None);
    let budget = OsStr::new("Budget.gsheet.html");
    assert_eq!(keep_number(Some(OsStr::new("Budget (2).gsheet.html")), Some(2), budget, Some(".gsheet.html")), Some(2));
}

#[test]
fn the_number_given_is_the_first_whose_name_is_free() {
    let taken = ["Report (2).docx", "Report (3).docx"];
    assert_eq!(find_free_number(OsStr::new("Report.docx"), None, |name| taken.iter().any(|taken| OsStr::new(taken) == name)), Some(4));
    assert_eq!(find_free_number(OsStr::new("Report.docx"), None, |_| false), Some(2));
    assert_eq!(find_free_number(OsStr::new("Report.docx"), None, |_| true), None);
}
