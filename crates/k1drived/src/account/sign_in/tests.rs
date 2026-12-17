use k1drive_onedrive::sign_in::{READ_WRITE_SCOPES, SCOPES};
use k1drive_google_drive::sign_in::{READ_ONLY_SCOPE as GOOGLE_READ_ONLY, READ_WRITE_SCOPE as GOOGLE_READ_WRITE};

use super::*;

/// Read-only chosen: the sign-in asks for the service's read-only scope (`Files.Read`,
/// `drive.readonly`), and the entry says read-only.
#[test]
fn a_new_account_chosen_read_only_asks_to_read_and_is_recorded_read_only() {
    assert_eq!(new_account_access(CloudService::OneDrive, Mode::ReadOnly), NewAccountAccess { scope: SCOPES, mode: Mode::ReadOnly });
    assert_eq!(new_account_access(CloudService::GoogleDrive, Mode::ReadOnly), NewAccountAccess { scope: GOOGLE_READ_ONLY, mode: Mode::ReadOnly });
}

/// Two-way sync chosen: the sign-in asks for the service's scope that writes
/// (`Files.ReadWrite`, `drive`), and the entry says read-write.
#[test]
fn a_new_account_chosen_read_write_asks_to_write_and_is_recorded_read_write() {
    assert_eq!(new_account_access(CloudService::OneDrive, Mode::ReadWrite), NewAccountAccess { scope: READ_WRITE_SCOPES, mode: Mode::ReadWrite });
    assert_eq!(new_account_access(CloudService::GoogleDrive, Mode::ReadWrite), NewAccountAccess { scope: GOOGLE_READ_WRITE, mode: Mode::ReadWrite });
}

/// The entry a sign-in makes carries the mode it was given.
#[test]
fn a_new_account_is_written_with_the_mode_chosen() {
    let mut config = Config::default();
    let drive = DriveId::new("D2").unwrap();
    let new = claim_new(&mut config, &drive, None, &NewAccountRegistration::onedrive(AppRegistration::BuiltIn), Mode::ReadWrite, &[]).unwrap();
    assert_eq!(new.mode, Mode::ReadWrite);
    assert_eq!(config.account(&new.id).map(|account| account.mode), Some(Mode::ReadWrite));
}
