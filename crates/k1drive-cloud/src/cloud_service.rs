//! The cloud services built into the program ([`CloudService`]) and what each needs of a
//! sign-in ([`SignInRule`]) (`docs/design/cloud-services.md` §3.3, §7). Beside
//! [`CloudError`](crate::CloudError), so that the sentences of every client can be keyed by both
//! (`docs/design/google-drive.md` §7.7); which implementation of `CloudDrive` an account's
//! drive is stays `k1drived`'s dispatch.
//!
//! **State owned:** none: an enum and its constants.
//!
//! **Tested without the rest:**
// test: each_service_is_written_and_read_in_its_own_word
// test: each_service_says_what_its_sign_in_needs

use serde::{Deserialize, Serialize};

/// A cloud service the program can sync with: what `config.toml`'s `service` and
/// `Account.Service` name. A closed set: every place a new service must answer is a `match`
/// the compiler names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CloudService {
    /// Microsoft OneDrive, through Microsoft Graph. An account whose `service` is absent is
    /// one.
    #[default]
    #[serde(rename = "onedrive")]
    OneDrive,
    /// Google Drive's My Drive, through the Drive API v3.
    #[serde(rename = "google-drive")]
    GoogleDrive,
    /// The files at a person's Nextcloud server, over WebDAV.
    #[serde(rename = "nextcloud")]
    Nextcloud,
}

impl CloudService {
    /// Every service built in.
    pub const ALL: [CloudService; 3] = [CloudService::OneDrive, CloudService::GoogleDrive, CloudService::Nextcloud];

    /// Its word in `config.toml`, on the bus and on the command line.
    pub fn as_str(self) -> &'static str {
        match self {
            CloudService::OneDrive => "onedrive",
            CloudService::GoogleDrive => "google-drive",
            CloudService::Nextcloud => "nextcloud",
        }
    }

    /// Its name, as a person reads it: "OneDrive", "Google Drive", "Nextcloud".
    pub fn name(self) -> &'static str {
        match self {
            CloudService::OneDrive => "OneDrive",
            CloudService::GoogleDrive => "Google Drive",
            CloudService::Nextcloud => "Nextcloud",
        }
    }

    /// The company whose accounts sign in to it, as in "a Microsoft account": "Microsoft",
    /// "Google". Nextcloud is no company's: its accounts are named by it.
    pub fn company(self) -> &'static str {
        match self {
            CloudService::OneDrive => "Microsoft",
            CloudService::GoogleDrive => "Google",
            CloudService::Nextcloud => "Nextcloud",
        }
    }

    /// The service a word names; `None` for one no service of this version is called.
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|service| service.as_str() == word)
    }

    /// What a sign-in to it needs.
    pub fn sign_in_rule(self) -> SignInRule {
        match self {
            CloudService::OneDrive => SignInRule { registration: Registration::BuiltInOrOwn, client_secret: Use::NotUsed, tenant: Use::Used, device_code: Use::Used },
            CloudService::GoogleDrive => SignInRule { registration: Registration::OwnOnly, client_secret: Use::Used, tenant: Use::NotUsed, device_code: Use::NotUsed },
            CloudService::Nextcloud => SignInRule { registration: Registration::NotUsed, client_secret: Use::NotUsed, tenant: Use::NotUsed, device_code: Use::NotUsed },
        }
    }

    /// Whether an account signs in at a server the person names, which gives it a password of
    /// its own that stays the same until it is revoked: the service has no app registration, no
    /// scopes and no tokens that expire.
    pub fn signs_in_with_password(self) -> bool {
        self.sign_in_rule().registration == Registration::NotUsed
    }
}

/// What a service needs of an account's app registration, and which ways of signing in it
/// offers (`docs/design/cloud-services.md` §3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignInRule {
    pub registration: Registration,
    /// Whether the app registration has a secret, kept in the secret store.
    pub client_secret: Use,
    /// Whether the sign-in address names a tenant.
    pub tenant: Use,
    /// Whether a sign-in with a device code, entered on any device, is offered.
    pub device_code: Use,
}

/// Whose app registration an account of a service signs in with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registration {
    /// The program's own, or the person's own.
    BuiltInOrOwn,
    /// Only the person's own.
    OwnOnly,
    /// None: the service has no app registrations.
    NotUsed,
}

/// Whether a part of a sign-in is the service's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    Used,
    NotUsed,
}

#[cfg(test)]
mod tests;
