//! Whether the drive the account's token reaches is the folder's (`docs/design/accounts.md`
//! §6.1): the decision of a cycle's first step, as a function of what the cloud, the store and
//! `config.toml` said.
//!
//! **State owned:** none.
//!
//! **Tested without the rest**, a test per case:
// test: the_folders_drive_is_listed
// test: a_folder_with_no_drive_yet_takes_the_one_the_token_reaches
// test: a_drive_is_the_same_however_its_id_is_spelled
// test: another_drive_than_the_stores_is_another_accounts
// test: another_drive_than_config_tomls_is_another_accounts_when_the_store_has_none
// test: the_stores_drive_comes_before_config_tomls
// test: a_drive_another_account_has_is_taken_while_config_toml_recorded_none
// test: a_drive_another_account_has_is_not_asked_once_config_toml_recorded_one
// test: another_drive_comes_before_a_drive_taken

use crate::config::DriveId;

/// What the drive the account's token reaches is to the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DriveCheck {
    /// The folder's drive, or the first one it is given: it is listed.
    SameDrive,
    /// Not the folder's drive: the token is another account's now. The folder's drive.
    OtherAccount { folder_drive: String },
    /// `config.toml` recorded no drive for the account, and another account has this one:
    /// that account's label.
    DriveTaken { label: String },
}

/// What `live`, the drive the token reaches (`GET /me/drive`), is to the folder. The
/// folder's drive is `store_drive`, the store's own, or, when the store has none,
/// `config_drive`, what `config.toml` recorded for the account when the sync started.
/// `taken_by` is the label of the other account that has `live` in `config.toml`, if one has
/// (`Config::find_account_with_drive`). Pure. The first that holds:
///
/// - the folder has a drive and it is not `live`: [`DriveCheck::OtherAccount`]. Compared as
///   drive ids: one drive is the same however its id is spelled;
/// - `config.toml` recorded no drive for the account, and another account has `live`:
///   [`DriveCheck::DriveTaken`]. A drive is one account, and it is not listed a second time
///   into this folder. Once `config.toml` records the account's drive, the check is made
///   where it was recorded (`ConfigStore::record_drive`, the sign-in's guard);
/// - otherwise [`DriveCheck::SameDrive`].
pub(crate) fn decide_drive_check(live: &str, store_drive: Option<&str>, config_drive: Option<&str>, taken_by: Option<&str>) -> DriveCheck {
    if let Some(folder_drive) = store_drive.or(config_drive).filter(|folder_drive| DriveId::new(*folder_drive) != DriveId::new(live)) {
        return DriveCheck::OtherAccount { folder_drive: folder_drive.to_owned() };
    }
    match taken_by.filter(|_| config_drive.is_none()) {
        Some(label) => DriveCheck::DriveTaken { label: label.to_owned() },
        None => DriveCheck::SameDrive,
    }
}

#[cfg(test)]
mod tests;
