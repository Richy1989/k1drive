//! A gone account's folder path, resolved as far as it is there.

use std::path::PathBuf;

use super::resolved;

/// A path resolves through what is there, links and `..` included, and the rest of it, not
/// there, is kept as written with its `..` taken: the same folder compares the same however it
/// is spelled.
#[test]
fn a_path_resolves_as_far_as_it_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(base.join("real/Old")).unwrap();
    std::os::unix::fs::symlink(base.join("real"), base.join("alias")).unwrap();
    assert_eq!(resolved(&base.join("alias/Old")), base.join("real/Old"));
    assert_eq!(resolved(&base.join("alias/Old/missing")), base.join("real/Old/missing"));
    assert_eq!(resolved(&base.join("alias/../real/Old/missing/../more")), base.join("real/Old/more"));
    assert_eq!(resolved(&PathBuf::from("/")), PathBuf::from("/"));
}
