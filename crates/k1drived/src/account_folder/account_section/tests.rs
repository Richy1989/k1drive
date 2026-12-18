use super::*;
use crate::account_folder::testing::make_account_section;

/// A section over a `config.toml` in a directory of the test's own.
fn make_section() -> (tempfile::TempDir, AccountSection) {
    let dir = tempfile::tempdir().unwrap();
    let section = make_account_section(&dir.path().join("config.toml"));
    (dir, section)
}

fn make_root(dir: &tempfile::TempDir) -> SyncRoot {
    SyncRoot { path: dir.path().join("OneDrive"), root_id: "root-id".into() }
}

/// The account's own record says what `config.toml` does: written with a folder, and gone
/// before a folder is. One that cannot go leaves `config.toml` as it was.
#[test]
fn save_root_writes_the_record_after_config_toml_and_removes_it_before() {
    let (dir, section) = make_section();
    let root = section.make_root_config(&make_root(&dir), true);
    section.save_root(Some(&root)).unwrap();
    assert_eq!(section.read_root(), Some(root.clone()));
    assert_eq!(crate::config::folder_record::read(section.folder_record_path()).unwrap(), Some(root.clone()));

    // A record that cannot be removed: a directory with something in it where the file is.
    let record = section.folder_record_path().to_owned();
    std::fs::remove_file(&record).unwrap();
    std::fs::create_dir_all(record.join("held")).unwrap();
    assert!(matches!(section.save_root(None), Err(SyncError::Config(_))));
    assert_eq!(section.read_root(), Some(root), "config.toml still records the folder");

    std::fs::remove_dir_all(&record).unwrap();
    section.save_root(None).unwrap();
    assert_eq!(section.read_root(), None);
    assert!(!record.exists());
}

/// A word put in `config.toml` by hand while the daemon runs is read by `read_root_now`.
#[test]
fn read_root_now_sees_a_hand_edit() {
    let (dir, section) = make_section();
    section.save_root(Some(&section.make_root_config(&make_root(&dir), false))).unwrap();
    let file = dir.path().join("config.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("source = \"onedrive\""), "{text}");
    std::fs::write(&file, text.replace("source = \"onedrive\"", "source = \"OneDrive\"")).unwrap();
    let now = section.read_root_now().expect("the file is read").expect("a folder is recorded");
    assert_eq!(now.source, "OneDrive");
    assert_eq!(section.find_unread_source(&now).as_deref(), Some("OneDrive"));
}

/// Only the service's own word is read: any other, by case or by service, is named.
#[test]
fn find_unread_source_names_a_word_that_is_not_the_services() {
    let (dir, section) = make_section();
    let root = section.make_root_config(&make_root(&dir), false);
    assert_eq!(root.source, "onedrive");
    assert_eq!(section.find_unread_source(&root), None);
    for word in ["OneDrive", "google-drive"] {
        let written = RootConfig { source: word.into(), ..root.clone() };
        assert_eq!(section.find_unread_source(&written).as_deref(), Some(word));
    }
}
