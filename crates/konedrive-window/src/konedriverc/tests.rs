use super::*;

fn file(text: &str) -> (tempfile::TempDir, Konedriverc) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("konedriverc");
    std::fs::write(&path, text).unwrap();
    (dir, Konedriverc::at(path))
}

#[test]
fn values_of_the_general_group_are_read() {
    let (_dir, config) = file("[Other]\nCurrentAccount=no\n\n[General]\nCurrentAccount=0123456789ab\nShowInPlaces=false\nOdd=\\sa\\nb\\\\\n");
    assert_eq!(config.get(CURRENT_ACCOUNT).as_deref(), Some("0123456789ab"));
    assert!(!config.bool(SHOW_IN_PLACES, true));
    assert!(config.bool(TRAY_ICON_PER_ACCOUNT, true));
    assert_eq!(config.get("Odd").as_deref(), Some(" a\nb\\"));
}

#[test]
fn a_value_is_written_in_its_place_and_the_rest_stays() {
    let (_dir, config) = file("[General]\nShowInPlaces=true\n\n[Other]\nKey=1\n");
    config.set_bool(SHOW_IN_PLACES, false).unwrap();
    config.set(CURRENT_ACCOUNT, "abc").unwrap();
    let text = std::fs::read_to_string(&config.path).unwrap();
    assert_eq!(text, "[General]\nShowInPlaces=false\nCurrentAccount=abc\n\n[Other]\nKey=1\n");
}

#[test]
fn a_value_is_taken_out_and_the_rest_stays() {
    let (_dir, config) = file("[General]\nCheckForNewVersions=false\nShowInPlaces=true\n\n[Other]\nCheckForNewVersions=1\n");
    config.remove(CHECK_FOR_NEW_VERSIONS).unwrap();
    let text = std::fs::read_to_string(&config.path).unwrap();
    assert_eq!(text, "[General]\nShowInPlaces=true\n\n[Other]\nCheckForNewVersions=1\n");

    let dir = tempfile::tempdir().unwrap();
    let missing = Konedriverc::at(dir.path().join("konedriverc"));
    missing.remove(CHECK_FOR_NEW_VERSIONS).unwrap();
    assert!(!dir.path().join("konedriverc").exists(), "nothing to take out writes nothing");
}

#[test]
fn a_file_that_is_not_there_is_made() {
    let dir = tempfile::tempdir().unwrap();
    let config = Konedriverc::at(dir.path().join("sub/konedriverc"));
    assert_eq!(config.get(CURRENT_ACCOUNT), None);
    config.set(NOTIFIED_RELEASE, " 0.3.0 ").unwrap();
    assert_eq!(std::fs::read_to_string(dir.path().join("sub/konedriverc")).unwrap(), "[General]\nNotifiedRelease=\\s0.3.0\\s\n");
    assert_eq!(config.get(NOTIFIED_RELEASE).as_deref(), Some(" 0.3.0 "));
}

#[test]
fn a_file_that_cannot_be_read_is_not_written_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("konedriverc");
    let theirs = b"[General]\nShowInPlaces=true\n\n[Other]\nName=\xff\n".to_vec();
    std::fs::write(&path, &theirs).unwrap();
    let config = Konedriverc::at(path.clone());
    assert!(config.set(CURRENT_ACCOUNT, "abc").is_err());
    assert_eq!(std::fs::read(&path).unwrap(), theirs);
}
