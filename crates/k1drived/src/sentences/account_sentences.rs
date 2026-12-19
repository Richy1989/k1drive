//! What is said of an account's trouble (`crate::account::account_trouble`) and of why it
//! runs read-only against `config.toml` (`ModeNote`, `WritesRefusal`), in `LastError`, in the
//! browser and in the upload queue's note.

use std::fmt;

use crate::account::account_trouble::{AccountTrouble, AppRegistrationFailure, GrantFailure, Refused, SignInFailure};
use crate::account::grant_request::GrantRequest;
use crate::account::state::{ModeNote, WritesRefusal};
use crate::account::{drive_not_known, drive_of};
use crate::cloud_service::{CloudService, ForService};

/// What the browser's sign-in said that is not the user's own: the tail of a sentence that
/// says the account stays read-only.
const STAYS_READ_ONLY: &str = "the account stays read-only.";

impl ForService for SignInFailure {
    fn say(&self, f: &mut fmt::Formatter<'_>, service: CloudService) -> fmt::Result {
        let company = service.company();
        match self {
            SignInFailure::Cancelled => Ok(()),
            SignInFailure::CannotListen { detail } => write!(f, "cannot listen on localhost: {detail}"),
            SignInFailure::BrowserTimedOut => match service {
                CloudService::OneDrive => write!(
                    f,
                    "Timed out waiting for the browser. If Microsoft showed an error page, check the app registration: \
                     its client ID, its tenant and the redirect URI http://localhost."
                ),
                CloudService::GoogleDrive => write!(
                    f,
                    "Timed out waiting for the browser. If Google showed an error page, check the app registration: \
                     its client ID and secret, an OAuth client of type Desktop app made under this Google account."
                ),
                CloudService::Nextcloud => write!(f, "Timed out waiting for the sign-in to be approved on the Nextcloud server's page."),
            },
            SignInFailure::Browser { detail } => write!(f, "{detail}"),
            SignInFailure::AccessDenied => write!(f, "Access was denied in the browser."),
            SignInFailure::ServiceRefused { error, description } => write!(f, "{company} reported an error: {error}: {description}"),
            SignInFailure::CodeNotExchanged { detail } => write!(f, "Sign-in failed: {detail}"),
            SignInFailure::NoRefreshToken => write!(f, "{company} did not return a refresh token."),
            SignInFailure::Unidentified { detail } => write!(f, "Could not check which account this is ({detail}); try again."),
            SignInFailure::DeviceCodeNotIssued { detail } => write!(f, "{company} gave no sign-in code: {detail}"),
            SignInFailure::ServerNotAsked { detail } => write!(f, "Could not sign in to Nextcloud: {detail}"),
            SignInFailure::DeviceCodeDeclined => write!(f, "The sign-in was declined."),
            SignInFailure::DeviceCodeExpired => write!(f, "The code expired before the sign-in was finished."),
        }
    }
}

impl ForService for Refused {
    fn say(&self, f: &mut fmt::Formatter<'_>, service: CloudService) -> fmt::Result {
        let company = service.company();
        match self {
            Refused::Failed(failure) => failure.say(f, service),
            Refused::AlreadyConnected { label, .. } => write!(f, "This {company} account is already connected as '{label}'."),
            Refused::NotToldApart => write!(f, "Could not check which account this is; try again."),
            Refused::Removed => write!(f, "This account was removed."),
            Refused::OtherAccount { who } => write!(
                f,
                "This account is {who}. You signed in as a different {company} account; to connect that one, add a new account."
            ),
            Refused::NotStored { detail } | Refused::NotSaved { detail } | Refused::NotMade { detail } => write!(f, "{detail}"),
            Refused::NotOnBus { detail } => write!(f, "cannot put the account on the bus: {detail}"),
        }
    }
}

/// What a refused consent to reach all files says, refused in the browser, on the device, or by
/// a token without it, and what a sign-in that timed out adds: an organization's administrator
/// may have to approve K1Drive first, and the sign-in page then says so and goes no further.
const ALL_FILES_NOT_GIVEN: &str = "did not give K1Drive access to files shared with you and your organization's libraries.";
const ADMIN_APPROVAL: &str = "If it said \"Need admin approval\", your organization's administrator must approve K1Drive first.";

/// What a consent to reach all files that did not go through says last: the account is as it
/// was.
const SYNCS_AS_BEFORE: &str = "Nothing changed: the account syncs as before.";

/// Why a sign-in that asked a wider grant did not go through, for `request`: a switch to
/// read-write says that the account stays read-only, a consent to reach all files that the
/// account syncs as before, and what Microsoft's "Need admin approval" means.
fn say_grant_failure(f: &mut fmt::Formatter<'_>, request: GrantRequest, failure: &GrantFailure, service: CloudService) -> fmt::Result {
    let (company, name) = (service.company(), service.name());
    let (tail, what) = match request {
        GrantRequest::Writes => (STAYS_READ_ONLY, "the switch to read-write"),
        GrantRequest::AllFiles => ("nothing changed: the account syncs as before.", "the access to all files"),
    };
    match (request, failure) {
        (GrantRequest::AllFiles, GrantFailure::Failed(SignInFailure::AccessDenied | SignInFailure::DeviceCodeDeclined) | GrantFailure::NotGranted { .. }) => {
            write!(f, "{company} {ALL_FILES_NOT_GIVEN} {ADMIN_APPROVAL} {SYNCS_AS_BEFORE}")
        }
        (GrantRequest::AllFiles, GrantFailure::Failed(SignInFailure::BrowserTimedOut | SignInFailure::DeviceCodeExpired)) => {
            write!(f, "Timed out waiting for the sign-in. {ADMIN_APPROVAL} {SYNCS_AS_BEFORE}")
        }
        (_, GrantFailure::Failed(failure)) => failure.say(f, service),
        (_, GrantFailure::NotGranted { granted }) => write!(
            f,
            "{company} did not allow K1Drive to change files in {name} (the sign-in granted {granted:?}); {tail}"
        ),
        (_, GrantFailure::NoRefreshToken) => write!(f, "{company} did not return a refresh token; {tail}"),
        (_, GrantFailure::Unidentified { detail }) => write!(f, "Could not check which account this is ({detail}); {tail}"),
        (_, GrantFailure::Removed) => write!(f, "This account was removed."),
        (_, GrantFailure::DriveNotKnown) => write!(f, "{}; {tail}", drive_not_known(service)),
        (_, GrantFailure::OtherAccount { who }) => {
            write!(f, "This account is {who}, and the browser signed in as a different {company} account; {tail}")
        }
        (_, GrantFailure::ConfigUnreadable) => write!(f, "config.toml cannot be read now, so {what} was not saved; {tail}"),
        (_, GrantFailure::NotStored { detail }) => write!(f, "{detail}; {tail}"),
        (_, GrantFailure::NotSaved { detail }) => write!(f, "{detail}"),
    }
}

/// What every change of app registration that did not go through says last, but the one that
/// reached another cloud, which says why in its own words.
const NOT_CHANGED: &str = "The app registration was not changed.";

/// `said`, as one sentence or more, followed by [`NOT_CHANGED`].
fn not_changed(f: &mut fmt::Formatter<'_>, said: &dyn fmt::Display) -> fmt::Result {
    let said = said.to_string();
    let stop = if said.ends_with('.') { "" } else { "." };
    write!(f, "{said}{stop} {NOT_CHANGED}")
}

impl ForService for AppRegistrationFailure {
    fn say(&self, f: &mut fmt::Formatter<'_>, service: CloudService) -> fmt::Result {
        let name = service.name();
        match self {
            AppRegistrationFailure::Failed(failure) => not_changed(f, &failure.said(service)),
            AppRegistrationFailure::Removed => write!(f, "This account was removed."),
            AppRegistrationFailure::DriveNotKnown => not_changed(f, &format!("config.toml records no {} for this account", drive_of(service))),
            AppRegistrationFailure::OtherCloud { who } => {
                write!(f, "The browser signed in to a different {name} than {who}, so the app registration was not changed. ")?;
                match service {
                    CloudService::OneDrive => write!(f, "Another organization or another Microsoft account is a different OneDrive")?,
                    CloudService::GoogleDrive => write!(f, "Another Google account is a different Google Drive")?,
                    CloudService::Nextcloud => write!(f, "Another user or another server is a different Nextcloud drive")?,
                }
                write!(f, ": add it as one more, or remove this one and add that one.")
            }
            AppRegistrationFailure::ConfigUnreadable => not_changed(f, &"config.toml cannot be read now"),
            AppRegistrationFailure::NotStored { detail } | AppRegistrationFailure::NotSaved { detail } => not_changed(f, detail),
        }
    }
}

impl ForService for AccountTrouble {
    fn say(&self, f: &mut fmt::Formatter<'_>, service: CloudService) -> fmt::Result {
        match self {
            AccountTrouble::SignIn(refused) => refused.say(f, service),
            AccountTrouble::Grant { request, failure } => say_grant_failure(f, *request, failure, service),
            AccountTrouble::AppRegistration(failure) => failure.say(f, service),
            AccountTrouble::ProfileNotRead { detail } => write!(f, "Could not load account info: {detail}"),
            AccountTrouble::StoredSignInLost => write!(f, "The stored sign-in was lost. Sign in again."),
            AccountTrouble::Token { detail } => write!(f, "{detail}"),
        }
    }
}

/// `LastError` of an account that runs read-only against what `config.toml` says.
impl ForService for ModeNote {
    fn say(&self, f: &mut fmt::Formatter<'_>, service: CloudService) -> fmt::Result {
        match self {
            ModeNote::WiderGrant(granted) => match service {
                CloudService::OneDrive => write!(
                    f,
                    "Microsoft answered a request for read-only access with a token that can also change files ({granted}); \
                     K1Drive uses it to read only. The consent stays with Microsoft until it is revoked at \
                     https://account.live.com/consent/Manage"
                ),
                // Google keeps a grant whole at a refresh (limitations log F311).
                CloudService::GoogleDrive => write!(
                    f,
                    "Google keeps this account's permission to change files ({granted}) after the switch to read-only; \
                     K1Drive uses it to read only. The access stays with Google until it is removed at \
                     https://myaccount.google.com/connections"
                ),
                // Never said: a password is taken to allow what is asked for (`TokenManager::of_password`).
                CloudService::Nextcloud => write!(f, "this account's password can also change files ({granted}); K1Drive uses it to read only"),
            },
            ModeNote::WritesRefused(refusal) => refusal.say(f, service),
        }
    }
}

/// Why the account may not write, as `LastError` says it ([`ModeNote::WritesRefused`]).
impl ForService for WritesRefusal {
    fn say(&self, f: &mut fmt::Formatter<'_>, service: CloudService) -> fmt::Result {
        let (name, drive) = (service.name(), drive_of(service));
        match self {
            WritesRefusal::ConfigUnreadable => write!(f, "config.toml cannot be read now, so this account runs read-only until it can"),
            WritesRefusal::NoDriveRecorded => write!(
                f,
                "config.toml sets this account to read-write, but records no {drive} for it; it runs read-only until \
                 a sign-in records one"
            ),
            WritesRefusal::DriveMismatch { live, recorded } => write!(
                f,
                "this account's sign-in reaches the {drive} {live}, but config.toml records drive {recorded} for it; \
                 it runs read-only until the two agree"
            ),
            WritesRefusal::SignInToWrite => write!(
                f,
                "Changes made here are not uploaded: this account's sign-in does not allow K1Drive to change files in \
                 {name}. Switch it to read-write again to sign in with that permission."
            ),
            WritesRefusal::DriveNotSeen => write!(
                f,
                "config.toml sets this account to read-write, but which {name} its sign-in reaches has not been checked \
                 yet; it runs read-only until it is"
            ),
        }
    }
}

/// Why the account of `service` may not write, as the upload queue's note says it after
/// "nothing is uploaded: ".
pub(crate) fn say_writes_refusal(refusal: &WritesRefusal, service: CloudService) -> String {
    match refusal {
        WritesRefusal::ConfigUnreadable => "config.toml cannot be read".to_owned(),
        WritesRefusal::NoDriveRecorded => "config.toml records no drive for the account".to_owned(),
        WritesRefusal::DriveNotSeen => format!("which {} the account's sign-in reaches has not been seen yet", drive_of(service)),
        WritesRefusal::DriveMismatch { live, recorded } => {
            format!("the account's token was last seen to reach drive {live:?}, not drive {recorded:?}, which config.toml records")
        }
        WritesRefusal::SignInToWrite => "the account's sign-in does not allow changes".to_owned(),
    }
}

#[cfg(test)]
mod tests;
