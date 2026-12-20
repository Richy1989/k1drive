use k1drive_dbus::{Refusal, RefusalValues};
use zbus::message::{Header, Message};
use zbus::names::ErrorName;

use crate::account::{AccountError, ModeError};
use crate::daemon::manager::ManagerError;
use crate::account_folder::file_calls::file_revisions::RestoreRefusal;
use crate::account_folder::SyncError;

/// How a call is refused: under a D-Bus error *name* ([`Refusal`]) a client can branch
/// on, with the sentence beside it as the message, and the values a client words its own
/// sentence from ([`RefusalValues`]: the path the refusal is about, why) after it when there
/// are any. "The file was modified locally" and "the file is not downloaded" are what a
/// named error is for: the user can do something about each, and not the same thing.
///
/// Every interface refuses through this one type, each error of the daemon through its own
/// `From`: the folder's and `Files` under the daemon's own names, `SetMode` and
/// `TokenExport` under theirs (`docs/design/desktop.md` §2.4), and an argument that is not
/// one (a label, a client ID, a tenant, a mode, an ignore pattern) under the bus's own
/// `InvalidArgs`.
#[derive(Debug)]
pub(crate) enum Fault {
    /// Anything zbus itself reports, passed through unchanged; it goes out under
    /// [`Refusal::Internal`].
    ZBus(zbus::Error),
    /// A refusal, its message, and its values.
    Refused(Refusal, String, RefusalValues),
}

impl Fault {
    /// A refusal with its message alone.
    pub(crate) fn refused(refusal: Refusal, message: impl Into<String>) -> Self {
        Fault::Refused(refusal, message.into(), RefusalValues::default())
    }
}

impl zbus::DBusError for Fault {
    fn create_reply(&self, call: &Header<'_>) -> zbus::Result<Message> {
        let name = self.name();
        match self {
            Fault::ZBus(error) => {
                let said = match error {
                    zbus::Error::MethodError(_, said, _) => said.clone(),
                    _ => None,
                };
                Message::error(call, name)?.build(&said.unwrap_or_else(|| error.to_string()))
            }
            // The message alone when there is no value: `gdbus` reads it only from a body of
            // one string (`docs/design/desktop.md` §2.4).
            Fault::Refused(_, message, values) if values.is_empty() => Message::error(call, name)?.build(message),
            Fault::Refused(_, message, values) => Message::error(call, name)?.build(&(message, values)),
        }
    }

    fn name(&self) -> ErrorName<'_> {
        let refusal = match self {
            Fault::ZBus(_) => &Refusal::Internal,
            Fault::Refused(refusal, _, _) => refusal,
        };
        match refusal.known_name() {
            Some(name) => ErrorName::from_static_str_unchecked(name),
            // No code here makes a refusal this build does not know; one that is no name at
            // all goes out as having none of its own.
            None => ErrorName::try_from(refusal.name())
                .unwrap_or_else(|_| ErrorName::from_static_str_unchecked(Refusal::Failed.known_name().unwrap_or_default())),
        }
    }

    fn description(&self) -> Option<&str> {
        match self {
            Fault::ZBus(error) => error.description(),
            Fault::Refused(_, message, _) => Some(message),
        }
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", zbus::DBusError::name(self), zbus::DBusError::description(self).unwrap_or("no description"))
    }
}

impl std::error::Error for Fault {}

impl From<zbus::Error> for Fault {
    fn from(error: zbus::Error) -> Self {
        Fault::ZBus(error)
    }
}

pub(crate) type Result<T> = std::result::Result<T, Fault>;

/// How the folder refuses. Every refusal keeps its own name; only the ones with nothing a
/// caller could act on differently go out as `Failed`: the call fails loudly rather than
/// report a success the daemon cannot back up.
impl From<SyncError> for Fault {
    fn from(error: SyncError) -> Self {
        let message = error.to_string();
        let values = values_of(&error);
        let refusal = match error {
            SyncError::Overlaps(_) => Refusal::Overlaps,
            SyncError::NotEmpty => Refusal::NotEmpty,
            SyncError::ForeignFolder => Refusal::ForeignFolder,
            SyncError::Unsupported { .. } => Refusal::Unsupported,
            SyncError::InUse => Refusal::InUse,
            SyncError::NoRoot => Refusal::NoRoot,
            SyncError::NotManaged => Refusal::NotManaged,
            SyncError::NotHydrated => Refusal::NotHydrated,
            SyncError::OutsideRoot(_) => Refusal::OutsideRoot,
            SyncError::AlreadyRegistered => Refusal::AlreadyRegistered,
            SyncError::NotSignedIn => Refusal::NotSignedIn,
            SyncError::NoConflict(_) => Refusal::NoConflict,
            SyncError::NotAllowed(_) => Refusal::NotAllowed,
            SyncError::NotUploaded(_) | SyncError::NotInCloud(_) => Refusal::NotUploaded,
            SyncError::Unreachable(_) => Refusal::Unreachable,
            // The bus's own name for it, as the label, the app registration and the mode go out.
            SyncError::InvalidArgs(_) => Refusal::InvalidArgs,
            SyncError::FolderDown(_) | SyncError::NotUp(_) => Refusal::NotUp,
            SyncError::ItemChanged(_) => Refusal::ItemChanged,
            SyncError::Throttled(_) => Refusal::Throttled,
            SyncError::RestoreRefused(refused) => match refused {
                RestoreRefusal::Stopping => Refusal::NotUp,
                RestoreRefusal::SignedOut => Refusal::NotSignedIn,
                RestoreRefusal::ReadOnly => Refusal::ModeNotGranted,
                RestoreRefusal::Paused => Refusal::Paused,
                RestoreRefusal::Throttled { .. } => Refusal::Throttled,
                RestoreRefusal::OpenForWriting => Refusal::InUse,
                RestoreRefusal::SharedFolderReadOnly => Refusal::NotAllowed,
                RestoreRefusal::ModifiedHere => Refusal::ModifiedLocally,
            },
            SyncError::Config(_)
            | SyncError::Store(_)
            | SyncError::HeldBack(_)
            | SyncError::Removing
            | SyncError::Stopping
            | SyncError::Io(_) => Refusal::Failed,
        };
        Fault::Refused(refusal, message, values)
    }
}

/// What a refusal of the folder carries besides its name and message, for a client to word
/// its sentence from: the path it is about, or why, in the daemon's words without the path
/// in front. The rest carry nothing: their message is all a client shows of them.
fn values_of(error: &SyncError) -> RefusalValues {
    match error {
        SyncError::NotAllowed(path) => RefusalValues { path: Some(path.display().to_string()), why: None },
        SyncError::NotUploaded(path) | SyncError::NotInCloud(path) | SyncError::OutsideRoot(path) => {
            RefusalValues { path: Some(path.clone()), why: None }
        }
        SyncError::Unsupported { why, .. } | SyncError::FolderDown(why) => RefusalValues { path: None, why: Some(why.clone()) },
        SyncError::NotEmpty
        | SyncError::ForeignFolder
        | SyncError::InUse
        | SyncError::NoRoot
        | SyncError::NotManaged
        | SyncError::NotHydrated
        | SyncError::Overlaps(_)
        | SyncError::AlreadyRegistered
        | SyncError::NotSignedIn
        | SyncError::NoConflict(_)
        | SyncError::ItemChanged(_)
        | SyncError::RestoreRefused(_)
        | SyncError::Unreachable(_)
        | SyncError::InvalidArgs(_)
        | SyncError::Config(_)
        | SyncError::Store(_)
        | SyncError::NotUp(_)
        | SyncError::HeldBack(_)
        | SyncError::Throttled(_)
        | SyncError::Removing
        | SyncError::Stopping
        | SyncError::Io(_) => RefusalValues::default(),
    }
}

/// The named refusals of `SetMode` and `TokenExport` (`docs/design/desktop.md` §2.4); a mode
/// that is not one is refused under the bus's own `InvalidArgs`, as `SetLabel` refuses a
/// label.
impl From<ModeError> for Fault {
    fn from(error: ModeError) -> Self {
        match error {
            // `TokenExport.ReadWrite` only: the account's drive is not in `write_test_drive_ids`.
            ModeError::WritesNotAllowed(why) => Fault::refused(Refusal::WritesNotAllowed, why),
            // The account's token does not carry `Files.ReadWrite`.
            ModeError::ModeNotGranted(why) => Fault::refused(Refusal::ModeNotGranted, why),
            ModeError::NotSignedIn(why) => Fault::refused(Refusal::NotSignedIn, why),
            ModeError::InvalidMode(why) => Fault::refused(Refusal::InvalidArgs, why),
            ModeError::Failed(why) => Fault::refused(Refusal::Failed, why),
        }
    }
}

/// What `TokenExport.ReadWrite` refuses: [`ModeError`]'s names, but a mode that is not one —
/// which nothing there raises — under `Failed`, not the bus's `InvalidArgs`.
#[cfg(feature = "dev-tools")]
pub fn export_fault(error: ModeError) -> Fault {
    match error {
        ModeError::InvalidMode(why) => Fault::refused(Refusal::Failed, why),
        other => other.into(),
    }
}

/// How `Accounts` refuses: under the folder's names for what an account's folder refused
/// (`NoRoot`, …) and `NoAccount`, and under the bus's own `InvalidArgs` and `Failed` for a
/// label, an app registration or `config.toml`.
impl From<ManagerError> for Fault {
    fn from(error: ManagerError) -> Self {
        match error {
            ManagerError::InvalidArgs(why) => Fault::refused(Refusal::InvalidArgs, why),
            ManagerError::Failed(why) => Fault::refused(Refusal::BusFailed, why),
            ManagerError::NoAccount(path) => Fault::refused(Refusal::NoAccount, format!("there is no account {path}")),
            ManagerError::Sync(error) => error.into(),
            ManagerError::SignIn(error) => error.into(),
        }
    }
}

/// How `Account` refuses a sign-in, a sign-out, a label and an app registration: under the
/// bus's own names.
impl From<AccountError> for Fault {
    fn from(error: AccountError) -> Self {
        let message = error.to_string();
        match error {
            AccountError::InvalidAppRegistration(_) | AccountError::InvalidLabel(_) => Fault::refused(Refusal::InvalidArgs, message),
            _ => Fault::refused(Refusal::BusFailed, message),
        }
    }
}

#[cfg(test)]
mod tests;
