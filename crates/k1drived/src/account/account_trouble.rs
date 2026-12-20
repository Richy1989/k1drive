//! What went wrong for an account, as cases with their data: a sign-in in the browser
//! ([`SignInFailure`]), a sign-in refused for the account ([`Refused`]), a switch to
//! read-write or for the consent to reach all files ([`GrantFailure`]), a change of app registration
//! ([`AppRegistrationFailure`]), and what the account's `LastError` says
//! ([`AccountTrouble`]). Their sentences are `crate::sentences`'s.

use crate::account::grant_request::GrantRequest;
use crate::account::secret::SecretError;
use crate::config::{AccountId, ConfigError};

/// Why a sign-in in the browser or with a device code gave no tokens, or why the tokens it
/// gave are no sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInFailure {
    /// The user cancelled the wait: nothing is said.
    Cancelled,
    /// The loopback listener the browser answers on could not be bound.
    CannotListen { detail: String },
    /// The browser did not answer in time.
    BrowserTimedOut,
    /// The browser's answer could not be taken.
    Browser { detail: String },
    /// Access was denied in the browser.
    AccessDenied,
    /// The service answered the browser with an error.
    ServiceRefused { error: String, description: String },
    /// The code could not be exchanged for tokens.
    CodeNotExchanged { detail: String },
    /// The token response carries no refresh token.
    NoRefreshToken,
    /// The service did not say which drive the token is for: why.
    Unidentified { detail: String },
    /// Microsoft gave no device code: why.
    DeviceCodeNotIssued { detail: String },
    /// The person's own server began no sign-in, or ended it: why.
    ServerNotAsked { detail: String },
    /// The person declined the sign-in with the device code.
    DeviceCodeDeclined,
    /// The device code expired before the sign-in was finished.
    DeviceCodeExpired,
}

/// Why a sign-in whose tokens came is refused for the account it was for, or for a new
/// account (`docs/design/accounts.md` §6.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The browser gave no sign-in.
    Failed(SignInFailure),
    /// Another account has the drive: that account.
    AlreadyConnected { id: AccountId, label: String },
    /// Another account may be this drive, and cannot be told apart from it yet.
    NotToldApart,
    /// The account was removed meanwhile.
    Removed,
    /// The account is `who`, and the browser signed in as another account of the service.
    OtherAccount { who: String },
    /// The secret store did not take the refresh token.
    NotStored { detail: String },
    /// `config.toml` could not be read or written.
    NotSaved { detail: String },
    /// A new account could not be made.
    NotMade { detail: String },
    /// A new account could not be put on the bus.
    NotOnBus { detail: String },
}

impl From<ConfigError> for Refused {
    fn from(error: ConfigError) -> Self {
        Refused::NotSaved { detail: error.to_string() }
    }
}

/// Why a sign-in that asks a wider grant (`crate::account::grant_request::GrantRequest`) did
/// not go through: the account is as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrantFailure {
    /// The browser gave no sign-in.
    Failed(SignInFailure),
    /// The sign-in does not grant what was asked: what it granted.
    NotGranted { granted: String },
    NoRefreshToken,
    /// Which account the token is for could not be checked: why.
    Unidentified { detail: String },
    /// The account was removed meanwhile.
    Removed,
    /// `config.toml` records no drive for the account, and the service does not say which it is.
    DriveNotKnown,
    /// The account is `who`, and the browser signed in as another account of the service.
    OtherAccount { who: String },
    /// `config.toml` cannot be read now.
    ConfigUnreadable,
    /// The secret store did not take the refresh token.
    NotStored { detail: String },
    /// `config.toml` could not be written.
    NotSaved { detail: String },
}

impl From<ConfigError> for GrantFailure {
    fn from(error: ConfigError) -> Self {
        GrantFailure::NotSaved { detail: error.to_string() }
    }
}

/// Why a change of app registration did not go through: the account keeps the registration
/// it had, and is as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppRegistrationFailure {
    /// The browser gave no sign-in, or one whose drive could not be asked for.
    Failed(SignInFailure),
    /// The account was removed meanwhile.
    Removed,
    /// `config.toml` records no drive for the account.
    DriveNotKnown,
    /// The browser signed in to another cloud than the account's, `who`'s.
    OtherCloud { who: String },
    /// `config.toml` cannot be read now.
    ConfigUnreadable,
    /// The secret store did not take the refresh token.
    NotStored { detail: String },
    /// `config.toml` could not be written.
    NotSaved { detail: String },
}

impl From<ConfigError> for AppRegistrationFailure {
    fn from(error: ConfigError) -> Self {
        AppRegistrationFailure::NotSaved { detail: error.to_string() }
    }
}

impl From<SecretError> for AppRegistrationFailure {
    fn from(error: SecretError) -> Self {
        AppRegistrationFailure::NotStored { detail: error.to_string() }
    }
}

/// What last went wrong for the account: what its `LastError` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountTrouble {
    /// A sign-in that did not go through.
    SignIn(Refused),
    /// A switch to read-write, or a consent to reach all files, that did not go through.
    Grant { request: GrantRequest, failure: GrantFailure },
    /// A change of app registration that did not go through.
    AppRegistration(AppRegistrationFailure),
    /// The account's name or its drive could not be read: why.
    ProfileNotRead { detail: String },
    /// The stored sign-in is gone.
    StoredSignInLost,
    /// What the token's refresh or the secret store said, as it said it.
    Token { detail: String },
}
