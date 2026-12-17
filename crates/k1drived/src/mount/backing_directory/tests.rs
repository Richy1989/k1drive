use std::fs;
use std::path::Path;

use super::{remove_write_bits, BackingDirectory};

/// A directory on disk with nothing in it, opened as a mount's backing directory is.
pub(super) fn empty_backing_directory() -> (tempfile::TempDir, BackingDirectory) {
    let dir = tempfile::tempdir().unwrap();
    let backing_directory = BackingDirectory::open(dir.path()).unwrap();
    (dir, backing_directory)
}

#[test]
fn the_backing_directorys_filesystem_says_how_much_space_it_has() {
    let (_dir, backing_directory) = empty_backing_directory();
    assert!(backing_directory.measure_space().unwrap().f_bsize > 0);
}

/// The write bits of the directory were removed when the daemon last ended; with the mount over it, it is the daemon's.
#[test]
fn a_directory_without_write_bits_is_opened_and_has_them_restored() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("docs")).unwrap();
    remove_write_bits(dir.path());
    let backing_directory = BackingDirectory::open(dir.path()).unwrap();
    backing_directory.restore_write_bits();
    backing_directory.make_file(Path::new("docs/a.txt")).unwrap();
}
