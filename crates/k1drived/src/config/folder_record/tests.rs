//! The account's own record of its folder: written, read and removed.

use std::path::PathBuf;

use super::{read, write};
use crate::config::RootConfig;

/// A folder is recorded as it is given, written again only when it differs, and its record
/// goes with it.
#[test]
fn a_folder_is_recorded_and_its_record_goes_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("folder.toml");
    let root = RootConfig { path: PathBuf::from("/home/u/OneDrive"), id: "ROOT".into(), source: "onedrive".into(), baloo_excluded: true };
    write(&file, Some(&root)).unwrap();
    assert_eq!(read(&file), Ok(Some(root.clone())));

    let moved = RootConfig { path: PathBuf::from("/home/u/Elsewhere"), ..root };
    write(&file, Some(&moved)).unwrap();
    assert_eq!(read(&file), Ok(Some(moved)));

    write(&file, None).unwrap();
    assert!(!file.exists());
    write(&file, None).unwrap();
    assert_eq!(read(&file), Ok(None));

    std::fs::write(&file, "not = [a record").unwrap();
    assert!(read(&file).is_err(), "what cannot be read is not known, which is not no folder");
    write(&file, None).unwrap();
    assert_eq!(read(&file), Ok(None), "and is replaced by what is recorded");
}
