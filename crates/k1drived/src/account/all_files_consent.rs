//! Where an account's consent to reach all files stands (`docs/design/account-drives.md` §4.3):
//! the files shared with the person and their organization's libraries, beside the account's own.
//!
//! **State owned:** none: the account's state holds the case, worked out with the mode
//! (`AccountService::update_with_mode`) from the account's kind, its mode and its grant.
//!
//! **Tested without the rest:** the one rule, a test per case:
// test: the_consent_stands_by_the_service_the_kind_the_mode_and_the_grant

use k1drive_cloud::AccountKind;
use k1drive_oauth::access_scopes::AccessScopes;

use crate::config::Mode;

/// Where the account's consent to reach all files stands: `Account.AllFilesConsent`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AllFilesConsent {
    /// The account reaches every file it can open with the scopes it has: a Google Drive
    /// account, a personal Microsoft account.
    NotNeeded,
    /// An organization's account whose grant does not have it for the mode it runs in.
    NotGiven,
    /// An organization's account whose grant has it for the mode it runs in: every refresh asks
    /// for it.
    Given,
    /// A Microsoft account whose kind has not been read yet: it is read at every start and
    /// sign-in.
    #[default]
    NotKnown,
}

impl AllFilesConsent {
    /// The word the bus says: `not-needed`, `not-given`, `given`, empty while not known.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotNeeded => "not-needed",
            Self::NotGiven => "not-given",
            Self::Given => "given",
            Self::NotKnown => "",
        }
    }
}

/// Where the consent of an account of the service of `scopes` stands, by the account's `kind`
/// (`None` while not read), the `mode` it runs in and what its last token was `granted`. Pure:
/// the one rule of it. Given is the mode's own permission, which every refresh then asks: a
/// read-write account granted `Files.Read.All` alone has not given it, nor a read-only one
/// granted `Files.ReadWrite.All` alone.
pub(crate) fn decide_all_files_consent(scopes: &AccessScopes, kind: Option<AccountKind>, mode: Mode, granted: &str) -> AllFilesConsent {
    let Some(all_files) = &scopes.all_files else { return AllFilesConsent::NotNeeded };
    match kind {
        None => AllFilesConsent::NotKnown,
        Some(AccountKind::Personal) => AllFilesConsent::NotNeeded,
        Some(AccountKind::Organization) if (all_files.is_granted)(granted, mode == Mode::ReadWrite) => AllFilesConsent::Given,
        Some(AccountKind::Organization) => AllFilesConsent::NotGiven,
    }
}

#[cfg(test)]
mod tests;
