//! The name a refused call carries, [`Refusal`], and the values beside it,
//! [`RefusalValues`].
//!
//! A call the daemon refuses is answered with a D-Bus error: a **name**, a message, and for
//! some refusals the values a client words its sentence from (`docs/design/desktop.md` §2.4).
//! The name says which refusal it is, and is what a client decides by; the message is for a
//! person reading the bus, and a client shows it only whole. The names are the contract with
//! the clients (`k1drivectl`, the window's and Dolphin's tables are keyed by them):
//! [`Refusal::name`] is the one place they are written in Rust. The daemon answers through
//! it, and `k1drivectl` reads an answer into it ([`Refusal::from_error`],
//! [`RefusalValues::from_error`]).

use std::fmt;

use zbus::zvariant::{DeserializeDict, SerializeDict, Type};

use crate::error_name;

/// What a refusal says besides its name, for a client to word its own sentence from: the
/// error's second argument, an `a{sv}` with a key for each value there is. A refusal with
/// none has the message alone, so that `gdbus`, which reads the message only from a body of
/// one string, shows it (`docs/design/desktop.md` §2.4).
#[derive(Debug, Clone, Default, PartialEq, Eq, SerializeDict, DeserializeDict, Type)]
#[zvariant(signature = "a{sv}")]
pub struct RefusalValues {
    /// The path the refusal is about, as the call named it: the file a pin keeps
    /// (`NotAllowed`), the file with a change not uploaded (`NotUploaded`), the path in no
    /// account's folder (`OutsideRoot`).
    pub path: Option<String>,
    /// Why, in the daemon's words, without the path in front: what the folder's filesystem
    /// cannot do (`Unsupported`), why the folder is not up (`NotUp`). Shown whole.
    pub why: Option<String>,
}

impl RefusalValues {
    /// Whether there is no value at all: the error then carries the message alone.
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// The values a failed call carries: none for an error that is no reply of the daemon's,
    /// or whose reply has the message alone.
    pub fn from_error(error: &zbus::Error) -> Self {
        let zbus::Error::MethodError(_, _, reply) = error else { return Self::default() };
        reply.body().deserialize::<(String, Self)>().map(|(_, values)| values).unwrap_or_default()
    }
}

/// Every name a call to the daemon is refused under.
///
/// The first twenty-five are the daemon's own, under [`ERROR_PREFIX`](crate::ERROR_PREFIX);
/// then the bus's names the daemon and its object server answer with; and a name this build
/// does not know, kept as it came ([`Refusal::Other`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Refusal {
    /// A folder to register that is not empty.
    NotEmpty,
    /// A folder to register that holds another account's files: it carries another drive
    /// than the account's (`user.k1drive.drive`), and is not empty.
    ForeignFolder,
    /// What the folder or its filesystem cannot do; the message says which.
    Unsupported,
    /// The file is open in another program.
    InUse,
    /// No folder is registered.
    NoRoot,
    /// A file of the user's own, not a OneDrive file.
    NotManaged,
    /// The file is not downloaded.
    NotHydrated,
    /// The file was changed here and is not uploaded.
    ModifiedLocally,
    /// A path outside the folder, or one that is no plain file.
    OutsideRoot,
    /// The account has a folder already.
    AlreadyRegistered,
    /// Nobody is signed in.
    NotSignedIn,
    /// A folder filled from a directory that has no directory yet.
    NoSource,
    /// `Conflicts.Dismiss` of a path that names no conflict.
    NoConflict,
    /// A free-up of something a pin keeps on this device; the message names the path and
    /// what pins it.
    NotAllowed,
    /// A folder that is, is inside, or contains another account's folder.
    Overlaps,
    /// A path that names no account.
    NoAccount,
    /// A free-up of a file whose change waits to be uploaded, or the page of an item
    /// OneDrive does not have yet.
    NotUploaded,
    /// OneDrive did not answer a question that needs it now.
    Unreachable,
    /// A folder is recorded and not up, or its sync is not running; the message says why.
    NotUp,
    /// Everything with no name of its own.
    Failed,
    /// `TokenExport.ReadWrite` only: no read-write token is handed out for the account's drive.
    WritesNotAllowed,
    /// The account is read-only, or its token cannot write.
    ModeNotGranted,
    /// The file is not what was read of it: it changed in OneDrive, or is gone from there,
    /// since; the message says which.
    ItemChanged,
    /// Nothing is sent to OneDrive while the account's sync is paused.
    Paused,
    /// OneDrive asked the account to wait; the message says how long.
    Throttled,
    /// The bus's `InvalidArgs`: a label, a client ID, a tenant, a mode or a choice that is not one,
    /// or a folder's path that is not a full one.
    InvalidArgs,
    /// The bus's `Failed`: what the accounts and `config.toml` refuse with no name of
    /// their own.
    BusFailed,
    /// The bus's answer for an object that is not there: an account removed meanwhile.
    UnknownObject,
    /// The bus's answer for a method that is not there.
    UnknownMethod,
    /// The bus's answer for an interface that is not there.
    UnknownInterface,
    /// What an error of zbus's own goes out as.
    Internal,
    /// A name this build does not know, as it came.
    Other(String),
}

impl Refusal {
    /// Every variant but [`Refusal::Other`].
    pub const ALL: [Refusal; 31] = [
        Self::NotEmpty,
        Self::ForeignFolder,
        Self::Unsupported,
        Self::InUse,
        Self::NoRoot,
        Self::NotManaged,
        Self::NotHydrated,
        Self::ModifiedLocally,
        Self::OutsideRoot,
        Self::AlreadyRegistered,
        Self::NotSignedIn,
        Self::NoSource,
        Self::NoConflict,
        Self::NotAllowed,
        Self::Overlaps,
        Self::NoAccount,
        Self::NotUploaded,
        Self::Unreachable,
        Self::NotUp,
        Self::Failed,
        Self::WritesNotAllowed,
        Self::ModeNotGranted,
        Self::ItemChanged,
        Self::Paused,
        Self::Throttled,
        Self::InvalidArgs,
        Self::BusFailed,
        Self::UnknownObject,
        Self::UnknownMethod,
        Self::UnknownInterface,
        Self::Internal,
    ];

    /// The name of a variant this build knows; `None` for [`Refusal::Other`].
    pub fn known_name(&self) -> Option<&'static str> {
        Some(match self {
            Self::NotEmpty => "io.github.kartas39.K1Drive.Error.NotEmpty",
            Self::ForeignFolder => "io.github.kartas39.K1Drive.Error.ForeignFolder",
            Self::Unsupported => "io.github.kartas39.K1Drive.Error.Unsupported",
            Self::InUse => "io.github.kartas39.K1Drive.Error.InUse",
            Self::NoRoot => "io.github.kartas39.K1Drive.Error.NoRoot",
            Self::NotManaged => "io.github.kartas39.K1Drive.Error.NotManaged",
            Self::NotHydrated => "io.github.kartas39.K1Drive.Error.NotHydrated",
            Self::ModifiedLocally => "io.github.kartas39.K1Drive.Error.ModifiedLocally",
            Self::OutsideRoot => "io.github.kartas39.K1Drive.Error.OutsideRoot",
            Self::AlreadyRegistered => "io.github.kartas39.K1Drive.Error.AlreadyRegistered",
            Self::NotSignedIn => "io.github.kartas39.K1Drive.Error.NotSignedIn",
            Self::NoSource => "io.github.kartas39.K1Drive.Error.NoSource",
            Self::NoConflict => "io.github.kartas39.K1Drive.Error.NoConflict",
            Self::NotAllowed => "io.github.kartas39.K1Drive.Error.NotAllowed",
            Self::Overlaps => "io.github.kartas39.K1Drive.Error.Overlaps",
            Self::NoAccount => "io.github.kartas39.K1Drive.Error.NoAccount",
            Self::NotUploaded => "io.github.kartas39.K1Drive.Error.NotUploaded",
            Self::Unreachable => "io.github.kartas39.K1Drive.Error.Unreachable",
            Self::NotUp => "io.github.kartas39.K1Drive.Error.NotUp",
            Self::Failed => "io.github.kartas39.K1Drive.Error.Failed",
            Self::WritesNotAllowed => "io.github.kartas39.K1Drive.Error.WritesNotAllowed",
            Self::ModeNotGranted => "io.github.kartas39.K1Drive.Error.ModeNotGranted",
            Self::ItemChanged => "io.github.kartas39.K1Drive.Error.ItemChanged",
            Self::Paused => "io.github.kartas39.K1Drive.Error.Paused",
            Self::Throttled => "io.github.kartas39.K1Drive.Error.Throttled",
            Self::InvalidArgs => "org.freedesktop.DBus.Error.InvalidArgs",
            Self::BusFailed => "org.freedesktop.DBus.Error.Failed",
            Self::UnknownObject => "org.freedesktop.DBus.Error.UnknownObject",
            Self::UnknownMethod => "org.freedesktop.DBus.Error.UnknownMethod",
            Self::UnknownInterface => "org.freedesktop.DBus.Error.UnknownInterface",
            Self::Internal => "org.freedesktop.zbus.Error",
            Self::Other(_) => return None,
        })
    }

    /// The D-Bus error name; of [`Refusal::Other`], the name as it came.
    pub fn name(&self) -> &str {
        match self {
            Self::Other(name) => name,
            known => known.known_name().unwrap_or_default(),
        }
    }

    /// What `name` names; a name this build does not know is [`Refusal::Other`].
    pub fn parse(name: &str) -> Self {
        Self::ALL.iter().find(|refusal| refusal.known_name() == Some(name)).cloned().unwrap_or_else(|| Self::Other(name.to_owned()))
    }

    /// The refusal a failed call or a failed read of a property carries, if it carries a
    /// name ([`error_name`], or the name of the bus's own error a property read comes back
    /// as): an error that is no reply of the daemon's (the connection, a timeout zbus made
    /// itself) has none.
    pub fn from_error(error: &zbus::Error) -> Option<Self> {
        use zbus::DBusError;
        match error {
            zbus::Error::FDO(inner) => match inner.as_ref() {
                zbus::fdo::Error::ZBus(error) => Self::from_error(error),
                named => Some(Self::parse(named.name().as_str())),
            },
            other => error_name(other).map(Self::parse),
        }
    }

    /// Whether `error` says that the object called is not there ([`Refusal::is_gone`]): an
    /// account removed while a command ran.
    pub fn says_gone(error: &zbus::Error) -> bool {
        Self::from_error(error).is_some_and(|refusal| refusal.is_gone())
    }

    /// Whether this is the bus's answer for an object, interface or method that is not
    /// there: an account removed while the call was made.
    pub fn is_gone(&self) -> bool {
        matches!(self, Self::UnknownObject | Self::UnknownMethod | Self::UnknownInterface)
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests;
