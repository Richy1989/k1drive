use super::*;

fn other_account(folder_drive: &str) -> DriveCheck {
    DriveCheck::OtherAccount { folder_drive: folder_drive.to_owned() }
}

#[test]
fn the_folders_drive_is_listed() {
    assert_eq!(decide_drive_check("d1", Some("d1"), Some("d1"), None), DriveCheck::SameDrive);
    assert_eq!(decide_drive_check("d1", Some("d1"), None, None), DriveCheck::SameDrive);
    assert_eq!(decide_drive_check("d1", None, Some("d1"), None), DriveCheck::SameDrive);
}

#[test]
fn a_folder_with_no_drive_yet_takes_the_one_the_token_reaches() {
    assert_eq!(decide_drive_check("d1", None, None, None), DriveCheck::SameDrive);
}

/// The store and `config.toml` keep a personal drive's id in lower case; OneDrive may
/// answer it in upper case. An opaque id is kept as it is spelled.
#[test]
fn a_drive_is_the_same_however_its_id_is_spelled() {
    assert_eq!(decide_drive_check("D1AB", Some("d1ab"), Some("d1ab"), None), DriveCheck::SameDrive);
    assert_eq!(decide_drive_check("b!Xy", Some("b!xy"), None, None), other_account("b!xy"));
}

#[test]
fn another_drive_than_the_stores_is_another_accounts() {
    assert_eq!(decide_drive_check("d9", Some("d1"), Some("d1"), None), other_account("d1"));
    assert_eq!(decide_drive_check("d9", Some("d1"), None, None), other_account("d1"));
}

#[test]
fn another_drive_than_config_tomls_is_another_accounts_when_the_store_has_none() {
    assert_eq!(decide_drive_check("d9", None, Some("d1"), None), other_account("d1"));
}

/// A store rebuilt empty has forgotten its drive and falls back on `config.toml`'s; a store
/// that has one is the folder's drive.
#[test]
fn the_stores_drive_comes_before_config_tomls() {
    assert_eq!(decide_drive_check("d2", Some("d2"), Some("d1"), None), DriveCheck::SameDrive);
    assert_eq!(decide_drive_check("d1", Some("d2"), Some("d1"), None), other_account("d2"));
}

#[test]
fn a_drive_another_account_has_is_taken_while_config_toml_recorded_none() {
    let taken = DriveCheck::DriveTaken { label: "Other".into() };
    assert_eq!(decide_drive_check("d1", None, None, Some("Other")), taken);
    assert_eq!(decide_drive_check("d1", Some("d1"), None, Some("Other")), taken);
}

#[test]
fn a_drive_another_account_has_is_not_asked_once_config_toml_recorded_one() {
    assert_eq!(decide_drive_check("d1", None, Some("d1"), Some("Other")), DriveCheck::SameDrive);
}

#[test]
fn another_drive_comes_before_a_drive_taken() {
    assert_eq!(decide_drive_check("d9", Some("d1"), None, Some("Other")), other_account("d1"));
}
