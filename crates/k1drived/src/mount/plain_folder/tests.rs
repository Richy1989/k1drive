use std::fs;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::{give_back_folder, list_directories};
use crate::mount::backing_directory::remove_write_bits;

/// What a file manager is told to read again: the folder first, then every directory in it,
/// and no file.
#[test]
fn the_directories_of_a_folder_begin_with_the_folder_and_hold_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("folder");
    fs::create_dir_all(folder.join("a/b")).unwrap();
    fs::write(folder.join("a/f.txt"), b"f").unwrap();
    let found = list_directories(&folder);
    assert_eq!(found[0], folder);
    let mut rest: Vec<_> = found[1..].to_vec();
    rest.sort();
    assert_eq!(rest, [folder.join("a"), folder.join("a/b")]);
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// A folder without its write bits, given back for good, has them again; one whose entries
/// cannot be reached is not given back, and says so.
#[test]
fn a_folder_given_back_has_its_write_bits_unless_one_cannot_be_set() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("folder");
    fs::create_dir_all(folder.join("docs")).unwrap();
    fs::write(folder.join("docs/a.txt"), b"a").unwrap();
    remove_write_bits(&folder);
    assert!(give_back_folder(&folder));
    assert_eq!((mode(&folder), mode(&folder.join("docs")), mode(&folder.join("docs/a.txt"))), (0o755, 0o755, 0o644));

    assert!(give_back_folder(&dir.path().join("gone")), "nothing is there to give back");
    // SAFETY: no arguments, no failure. Root reaches a directory whatever its mode.
    if unsafe { libc::geteuid() } != 0 {
        let closed = dir.path().join("closed");
        fs::create_dir_all(closed.join("folder")).unwrap();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
        assert!(!give_back_folder(&closed.join("folder")), "an entry that cannot be reached");
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).unwrap();
    }
}
