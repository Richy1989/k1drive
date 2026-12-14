use std::os::unix::ffi::OsStrExt;

use super::*;

fn check(name: &str) -> Result<(), DirectoryEntryNameProblem> {
    check_directory_entry_name(OsStr::new(name))
}

#[test]
fn each_problem_is_named() {
    assert_eq!(check(""), Err(DirectoryEntryNameProblem::Empty));
    assert_eq!(check("."), Err(DirectoryEntryNameProblem::DotOrDotDot));
    assert_eq!(check(".."), Err(DirectoryEntryNameProblem::DotOrDotDot));
    assert_eq!(check("a/b"), Err(DirectoryEntryNameProblem::Slash));
    assert_eq!(check("/x"), Err(DirectoryEntryNameProblem::Slash));
    assert_eq!(check("a\0b"), Err(DirectoryEntryNameProblem::Nul));
    assert_eq!(check(&"a".repeat(256)), Err(DirectoryEntryNameProblem::TooLong));
}

#[test]
fn a_name_like_a_dot_or_a_path_that_is_none_is_a_name() {
    for name in ["...", ".hidden", "a\\b", " ", "a.", ".konedrive-swap-7"] {
        assert_eq!(check(name), Ok(()), "{name:?}");
    }
    assert_eq!(check_directory_entry_name(OsStr::from_bytes(b"a\xff")), Ok(()), "not UTF-8");
}

#[test]
fn the_255_byte_name_is_the_exact_boundary_in_bytes_not_characters() {
    assert_eq!(check(&"a".repeat(255)), Ok(()), "255 bytes is Linux's limit, inclusive");
    assert_eq!(check(&"я".repeat(127)), Ok(()), "127 Cyrillic letters are 254 bytes");
    assert_eq!(check(&"я".repeat(128)), Err(DirectoryEntryNameProblem::TooLong), "128 are 256 bytes");
}

#[test]
fn a_long_name_with_a_slash_is_a_path_before_it_is_too_long() {
    assert_eq!(check(&format!("{}/b", "a".repeat(300))), Err(DirectoryEntryNameProblem::Slash));
    assert_eq!(check(&format!("{}\0", "a".repeat(300))), Err(DirectoryEntryNameProblem::Nul));
}
