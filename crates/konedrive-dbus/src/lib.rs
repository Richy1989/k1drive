//! D-Bus names and the client proxies of `konedrived` (definitions: `dbus/*.xml`).
//!
//! The daemon, under [`SERVICE_NAME`], serves:
//!
//! - [`ACCOUNTS_PATH`]: `org.konedrive.Accounts`, `org.konedrive.Files` and
//!   `org.freedesktop.DBus.ObjectManager` (and `org.konedrive.DevTools` in a development
//!   build);
//! - one object per account, [`account_path`]: `org.konedrive.Account` (the
//!   sign-in and the quota), its folder's `org.konedrive.Folder`,
//!   `org.konedrive.Transfers`, `org.konedrive.UploadQueue`,
//!   `org.konedrive.Conflicts`, `org.konedrive.LocalScan` and
//!   `org.konedrive.ActivityLog`, and `org.konedrive.TokenExport`.
//!
//! No name carries a version: the daemon and every client of it ship together.
//!
//! Their proxies are in [`accounts`], and the rows they answer with in [`rows`]. How a transfer
//! ended is a [`TransferOutcome`], and why a download did not land a [`DownloadFailure`]. The rule of an
//! account's label, which `Account.SetLabel` takes, is in [`account_label`], and that of an app
//! registration, which `Accounts.SignIn` and `Account.SetAppRegistration` take, in
//! [`app_registration`]. Nothing is served at `/org/konedrive/Daemon`, the single-account object
//! of earlier versions.

pub mod account_label;
pub mod accounts;
pub mod app_registration;
mod download_failure;
pub mod overall;
mod refusal;
pub mod rows;
#[cfg(feature = "testing")]
pub mod testing;
mod transfer_outcome;
pub mod version;

use zbus::zvariant::OwnedObjectPath;

pub use download_failure::DownloadFailure;
pub use refusal::{Refusal, RefusalValues};
pub use transfer_outcome::TransferOutcome;

pub const SERVICE_NAME: &str = "org.konedrive.Daemon";

/// How long a client's call to the daemon waits for its answer: `konedrivectl`'s and the
/// window's, which is also D-Bus's own default. A call the daemon answers only once the work is
/// done — a download, a registration, a removal — is made on a connection with no limit.
pub const ANSWER_LIMIT: std::time::Duration = std::time::Duration::from_secs(25);

/// The account manager: `Accounts`, `Files` and the `ObjectManager` of the
/// account objects below it.
pub const ACCOUNTS_PATH: &str = "/org/konedrive/Accounts";

pub const ACCOUNTS_INTERFACE_NAME: &str = "org.konedrive.Accounts";
pub const FILES_INTERFACE_NAME: &str = "org.konedrive.Files";
pub const ACCOUNT_INTERFACE_NAME: &str = "org.konedrive.Account";
pub const TOKEN_EXPORT_INTERFACE_NAME: &str = "org.konedrive.TokenExport";
pub const DEV_TOOLS_INTERFACE_NAME: &str = "org.konedrive.DevTools";
pub const FOLDER_INTERFACE_NAME: &str = "org.konedrive.Folder";
pub const TRANSFERS_INTERFACE_NAME: &str = "org.konedrive.Transfers";
pub const UPLOAD_QUEUE_INTERFACE_NAME: &str = "org.konedrive.UploadQueue";
pub const CONFLICTS_INTERFACE_NAME: &str = "org.konedrive.Conflicts";
pub const LOCAL_SCAN_INTERFACE_NAME: &str = "org.konedrive.LocalScan";
pub const ACTIVITY_LOG_INTERFACE_NAME: &str = "org.konedrive.ActivityLog";

/// How a sign-in of `Accounts.SignIn` ended: the `outcome` of `Accounts.SignInFinished`.
/// Only `signed-in` made an account.
pub mod sign_in {
    /// The sign-in succeeded: the account was made and is in `List`; the message is its
    /// label, and the account its path.
    pub const SIGNED_IN: &str = "signed-in";
    /// `Accounts.CancelSignIn`, or a newer `SignIn`.
    pub const CANCELLED: &str = "cancelled";
    /// The drive is another account's, whose label the message is, and whose path the
    /// account.
    pub const ALREADY_ADDED: &str = "already-added";
    /// Anything else, the timeout included; the message says why.
    pub const FAILED: &str = "failed";
}

/// The object path of the account `id`: `/org/konedrive/Accounts/<id>`.
///
/// `None` for an id that cannot be one element of an object path (empty, or
/// anything but ASCII letters, digits and `_`). The daemon's ids — 12
/// lowercase hex characters — always can; one read from a hand-edited
/// `config.toml` might not.
pub fn account_path(id: &str) -> Option<OwnedObjectPath> {
    let one_element = !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    one_element.then(|| {
        OwnedObjectPath::try_from(format!("{ACCOUNTS_PATH}/{id}")).expect("a checked element makes a valid path")
    })
}

/// The prefix every named refusal of the daemon's own carries. A client that
/// wants to tell "the file was modified locally" from "the file is not
/// downloaded" matches on `<prefix>.ModifiedLocally` and
/// `<prefix>.NotHydrated` rather than on the message: in Rust, on
/// [`Refusal::ModifiedLocally`] and [`Refusal::NotHydrated`].
pub const ERROR_PREFIX: &str = "org.konedrive.Error";

/// The D-Bus error name a failed call carries, if it carries one.
///
/// `zbus::Error::MethodError` keeps the name and the message apart; matching
/// on the message is what a named error exists to replace.
pub fn error_name(error: &zbus::Error) -> Option<&str> {
    match error {
        zbus::Error::MethodError(name, _, _) => Some(name.as_str()),
        _ => None,
    }
}

/// Whether a failed read of a property failed because the daemon has no such property: a
/// daemon of an older build, not restarted since a newer client was installed. A client
/// treats the value as absent.
pub fn is_unknown_property(error: &zbus::Error) -> bool {
    const NAME: &str = "org.freedesktop.DBus.Error.UnknownProperty";
    match error {
        zbus::Error::FDO(inner) => matches!(inner.as_ref(), zbus::fdo::Error::UnknownProperty(_)),
        other => error_name(other) == Some(NAME),
    }
}

#[cfg(test)]
mod tests;
