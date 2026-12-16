use konedrive_onedrive::sign_in::{READ_WRITE_SCOPES, SCOPES};
use konedrive_google_drive::sign_in::{READ_ONLY_SCOPE as GOOGLE_READ_ONLY, READ_WRITE_SCOPE as GOOGLE_READ_WRITE};

use super::*;
use crate::config::Tenant;

const OLD: &str = "11111111-2222-3333-4444-555555555555";

/// A top-level client ID not moved yet stays with the accounts that signed in with it, and
/// leaves the file; the new account keeps the registration it signed in with.
#[test]
fn a_new_account_leaves_the_top_level_client_id_to_the_accounts_before_it() {
    let before = AccountConfig::new(AccountId::new("3f9a1c0e5b7d"), "Personal");
    let mut config = Config { old_client_id: Some(OLD.into()), accounts: vec![before], ..Config::default() };
    let drive = DriveId::new("D2").unwrap();

    let new = claim_new(&mut config, &drive, Some("ann@contoso.com"), &NewAccountRegistration::onedrive(AppRegistration::KOneDrive), Mode::ReadOnly, &[]).unwrap();

    assert_eq!(config.old_client_id, None);
    let old = AppRegistration::Own { client_id: OLD.into(), tenant: Tenant::Common };
    assert_eq!(config.app_registration(&AccountId::new("3f9a1c0e5b7d")), old);
    assert_eq!(config.app_registration(&new.id), AppRegistration::KOneDrive);
}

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
    let new = claim_new(&mut config, &drive, None, &NewAccountRegistration::onedrive(AppRegistration::KOneDrive), Mode::ReadWrite, &[]).unwrap();
    assert_eq!(new.mode, Mode::ReadWrite);
    assert_eq!(config.account(&new.id).map(|account| account.mode), Some(Mode::ReadWrite));
}
