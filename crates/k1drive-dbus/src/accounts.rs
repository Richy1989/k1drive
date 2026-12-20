//! The client proxies of the multiple-accounts contract (definitions:
//! `dbus/io.github.kartas39.K1Drive.*.xml`, one file per interface).
//!
//! [`AccountsProxy`] and [`FilesProxy`] have a default path,
//! [`ACCOUNTS_PATH`](crate::ACCOUNTS_PATH). The proxies of an account's object —
//! [`AccountProxy`], [`FolderProxy`], [`TransfersProxy`], [`UploadQueueProxy`],
//! [`ConflictsProxy`], [`LocalScanProxy`], [`ActivityLogProxy`] and
//! [`TokenExportProxy`] — have none: each is built with one account's path, an
//! entry of [`AccountsProxy::list`] or [`account_path`](crate::account_path).
//! [`FolderProxies`] builds the six of an account's folder at once:
//!
//! ```no_run
//! # async fn example(conn: &zbus::Connection) -> zbus::Result<()> {
//! use k1drive_dbus::accounts::{AccountsProxy, FolderProxy};
//!
//! let manager = AccountsProxy::new(conn).await?;
//! for path in manager.list().await? {
//!     let folder = FolderProxy::new(conn, path).await?;
//!     println!("{}", folder.path().await?);
//! }
//! # Ok(())
//! # }
//! ```
//!
//! The same object as `Accounts` serves `org.freedesktop.DBus.ObjectManager`:
//! `zbus::fdo::ObjectManagerProxy` at [`ACCOUNTS_PATH`](crate::ACCOUNTS_PATH).

use zbus::{ObjectPath, OwnedObjectPath};

use crate::rows::{Change, Conflict, Event, Freed, FreedSpace, KeptBack, KeptBackFiles, KeptBackReason, NotInFolder, Transfer};

/// `/io/github/kartas39/K1Drive/Accounts`: the accounts of this user.
#[zbus::proxy(
    interface = "io.github.kartas39.K1Drive.Accounts",
    default_service = "io.github.kartas39.K1Drive.Daemon",
    default_path = "/io/github/kartas39/K1Drive/Accounts"
)]
pub trait Accounts {
    /// Starts a sign-in for a new account with the app registration `client_id` at
    /// `tenant`, two empty strings for K1Drive's own, in `mode`, `read-only` or
    /// `read-write`: its number and the URL to open in a browser. The sign-in asks for that
    /// mode's scope; the account is made only once it has succeeded, and keeps the
    /// registration and the mode. How it ends is said once, by
    /// [`sign_in_finished`](Self::receive_sign_in_finished);
    /// [`cancel_sign_in`](Self::cancel_sign_in) cancels it. Refused, with nothing started
    /// and nothing ended: `InvalidArgs` for a client ID or a tenant that cannot be one and for
    /// any other mode, and `Failed` when `config.toml` cannot be read or the listener cannot
    /// be bound.
    fn sign_in(&self, client_id: &str, tenant: &str, mode: &str) -> zbus::Result<(u32, String)>;
    /// [`sign_in`](Self::sign_in) with a device code, entered on any device: its number, the
    /// code, the address to enter it at, and how many seconds it works for. It ends and is
    /// cancelled as `sign_in`'s is. Refused as `sign_in` is, and `Failed` when Microsoft gives
    /// no code.
    fn sign_in_with_device_code(&self, client_id: &str, tenant: &str, mode: &str) -> zbus::Result<(u32, String, String, u32)>;
    /// [`sign_in`](Self::sign_in) for a new account of `service`, `google-drive`, with the
    /// app registration of the person's own `client_id` and `client_secret`, which the account
    /// keeps: the secret in the secret store. Refused `InvalidArgs` for a service that is not
    /// one, `onedrive`, a client ID that is not Google's, an empty secret and any other mode.
    fn sign_in_to_service(&self, service: &str, client_id: &str, client_secret: &str, mode: &str) -> zbus::Result<(u32, String)>;
    /// [`sign_in`](Self::sign_in) for a new account of `service`, `nextcloud`, at the person's own
    /// server `address`: its number and the server's page, where they approve it. The account
    /// keeps the address. Refused `InvalidArgs` for any other service, an address that cannot be
    /// one or is not encrypted, and any other mode; `Failed` when the server begins no sign-in.
    fn sign_in_to_server(&self, service: &str, address: &str, mode: &str) -> zbus::Result<(u32, String)>;
    /// Cancels the sign-in `sign_in`: `true` when this call ended it, and `cancelled`
    /// follows. `false` for a number that is not under way, which includes a sign-in whose
    /// account is being made at that moment: its own `SignInFinished` says how it ended.
    fn cancel_sign_in(&self, sign_in: u32) -> zbus::Result<bool>;
    /// Forgets the account's folder as `Folder.Unregister` does, deletes
    /// its token, cache and tree store, and removes the object. Refused
    /// `NoAccount` for a path that names no account.
    fn remove(&self, account: &ObjectPath<'_>) -> zbus::Result<()>;
    /// Whether every account holds back on a metered connection; written to `config.toml`.
    fn set_pause_on_metered(&self, on: bool) -> zbus::Result<()>;
    /// What every account does on battery: `sync`, `power-saver` or `pause`; refused
    /// `org.freedesktop.DBus.Error.InvalidArgs` otherwise.
    fn set_on_battery(&self, choice: &str) -> zbus::Result<()>;
    /// Which proxy every connection goes through: `system`, `none`, or `manual` for the manual
    /// proxy kept; refused `org.freedesktop.DBus.Error.InvalidArgs` with the reason otherwise.
    /// `none` forgets the manual proxy's login and keeps its address; `system` keeps both.
    fn set_proxy(&self, proxy: &str) -> zbus::Result<()>;
    /// The manual proxy from now on, gone through at once: `address`, and the login it asks
    /// for, two empty strings for none; a password left empty is the one kept for the same
    /// address and user name. Refused `org.freedesktop.DBus.Error.InvalidArgs` with the
    /// reason, and `org.freedesktop.DBus.Error.Failed` when the secret store cannot keep the
    /// password.
    fn set_manual_proxy(&self, address: &str, user_name: &str, password: &str) -> zbus::Result<()>;
    /// Where the secrets are kept from now on: `secret-service` or `files`; refused
    /// `org.freedesktop.DBus.Error.InvalidArgs` otherwise. The store left is emptied of
    /// K1Drive's secrets and every account signed out; the reply says what to do now.
    /// Refused `org.freedesktop.DBus.Error.Failed`, with nothing changed, when the store it
    /// goes to does not answer or cannot be cleared first.
    fn set_secret_store(&self, store: &str) -> zbus::Result<String>;

    /// Every account's object path, in the order the accounts were added.
    #[zbus(property)]
    fn list(&self) -> zbus::Result<Vec<OwnedObjectPath>>;
    /// Whether every account holds back on a metered connection.
    #[zbus(property)]
    fn pause_on_metered(&self) -> zbus::Result<bool>;
    /// What every account does on battery: `sync`, `power-saver` or `pause`.
    #[zbus(property)]
    fn on_battery(&self) -> zbus::Result<String>;
    /// Which proxy every connection goes through: `system`, `none` or `manual`.
    #[zbus(property)]
    fn proxy(&self) -> zbus::Result<String>;
    /// The manual proxy's address, kept whatever [`proxy`](Self::proxy) says; empty when none
    /// was given.
    #[zbus(property)]
    fn proxy_address(&self) -> zbus::Result<String>;
    /// The user name the manual proxy is logged in with; empty for none. Its password is never
    /// on the bus.
    #[zbus(property)]
    fn proxy_user_name(&self) -> zbus::Result<String>;
    /// Where the secrets are kept: `secret-service` or `files`; while `config.toml` has a value
    /// the service does not know, that value, and `LastError` says what to do.
    #[zbus(property)]
    fn secret_store(&self) -> zbus::Result<String>;
    /// A release newer than the running service, which it asks the package site for once a
    /// day: its version and its page; both empty when there is none.
    #[zbus(property)]
    fn newer_release(&self) -> zbus::Result<(String, String)>;
    /// Trouble that belongs to no account; empty when there is none.
    #[zbus(property)]
    fn last_error(&self) -> zbus::Result<String>;
    /// The daemon's version, as [`version::VERSION`](crate::version::VERSION) is this build's.
    #[zbus(property(emits_changed_signal = "const"))]
    fn version(&self) -> zbus::Result<String>;
    /// The full hash of the daemon's commit, or `unknown`.
    #[zbus(property(emits_changed_signal = "const"))]
    fn commit(&self) -> zbus::Result<String>;

    /// How the sign-in `sign_in` of a [`sign_in`](Self::sign_in) ended: `outcome` is one of
    /// [`sign_in`](crate::sign_in)'s names. `message` and `account` are the new account's
    /// label and path (`signed-in`), those of the account that has the drive
    /// (`already-added`), why and `/` (`failed`), or empty and `/` (`cancelled`).
    #[zbus(signal)]
    fn sign_in_finished(&self, sign_in: u32, outcome: String, message: String, account: OwnedObjectPath) -> zbus::Result<()>;
}

/// `/io/github/kartas39/K1Drive/Accounts`: per-file calls, each routed by path to the
/// account whose folder holds it. A path in no account's folder is refused
/// `OutsideRoot`; `item_state` answers `not-managed`.
#[zbus::proxy(
    interface = "io.github.kartas39.K1Drive.Files",
    default_service = "io.github.kartas39.K1Drive.Daemon",
    default_path = "/io/github/kartas39/K1Drive/Accounts"
)]
pub trait Files {
    fn hydrate(&self, path: &str) -> zbus::Result<()>;
    fn dehydrate(&self, path: &str) -> zbus::Result<()>;
    fn item_state(&self, path: &str) -> zbus::Result<String>;
    /// "Always keep on this device" for each path; how many paths a mark
    /// changed for.
    fn pin(&self, paths: &[&str]) -> zbus::Result<u32>;
    /// Unchecking "Always keep on this device": no pin holds for each path any
    /// more, files stay downloaded; how many paths a mark changed for. A path a
    /// folder above it pins is excepted from that pin, and the folder stays pinned.
    fn unpin(&self, paths: &[&str]) -> zbus::Result<u32>;
    /// "Free up space" for each path, which no pin holds for afterwards: also one
    /// a folder above it pins.
    fn free_up(&self, paths: &[&str]) -> zbus::Result<Freed>;
    /// The address of the page OneDrive's web interface has for the file or
    /// folder at `path`, or for the drive's root when `path` is an account's
    /// folder itself. Asks OneDrive each time and changes nothing. Refused
    /// `NotUploaded` for an item OneDrive does not have yet, `NotSignedIn`,
    /// and `Unreachable` when OneDrive does not answer.
    fn web_url(&self, path: &str) -> zbus::Result<String>;
    /// The revisions OneDrive keeps of the file at `path`, newest first, and its eTag now.
    /// Asks OneDrive and changes nothing.
    fn revisions(&self, path: &str) -> zbus::Result<crate::rows::FileRevisions>;
    /// Makes revision `revision_id` the current content of the file at `path` in OneDrive,
    /// while the file there is still what `etag` (from `revisions`) says.
    fn restore_revision(&self, path: &str, etag: &str, revision_id: &str) -> zbus::Result<()>;
    /// What a context menu may offer for the selection `paths`, under the keys of
    /// `dbus/io.github.kartas39.K1Drive.Files.xml`: `paths`, `always-keep`, `free-up`, `free-up-why`,
    /// `open-online`, `open-online-path` and `revision-history`. Changes nothing, opens no
    /// file, and is never refused for a path it does not take.
    fn menu(&self, paths: &[&str]) -> zbus::Result<std::collections::HashMap<String, zbus::OwnedVariant>>;
    /// What the space below the directory at `path` is made of, down to `levels` levels: its
    /// first level whole, below it what is at least `smallest_share` of it in the cloud or on
    /// this device, the rest of each directory as smaller items. Read from the store, changes
    /// nothing.
    fn space_breakdown(&self, path: &str, levels: u32, smallest_share: f64) -> zbus::Result<crate::rows::SpaceBreakdown>;
}

/// `/io/github/kartas39/K1Drive/Accounts/<id>`: one Microsoft account.
#[zbus::proxy(
    interface = "io.github.kartas39.K1Drive.Account",
    default_service = "io.github.kartas39.K1Drive.Daemon"
)]
pub trait Account {
    fn begin_sign_in(&self) -> zbus::Result<String>;
    /// [`begin_sign_in`](Self::begin_sign_in) with a device code: the code, the address to
    /// enter it at on any device, and how many seconds it works for.
    fn begin_sign_in_with_device_code(&self) -> zbus::Result<(String, String, u32)>;
    fn cancel_sign_in(&self) -> zbus::Result<()>;
    fn sign_out(&self) -> zbus::Result<()>;
    fn refresh_info(&self) -> zbus::Result<()>;
    /// The rule of a label ([`check_label`](crate::account_label::check_label)), and no other
    /// account's label, regardless of case; `InvalidArgs` otherwise.
    fn set_label(&self, label: &str) -> zbus::Result<()>;
    /// Switches the mode to `read-only` or `read-write`; the URL of the
    /// sign-in the switch needs, empty when it needs none. Refused
    /// `NotSignedIn`, or `Failed` for an account whose drive is not known and cannot be
    /// asked for now (`dbus/io.github.kartas39.K1Drive.Account.xml`).
    fn set_mode(&self, mode: &str, force: bool) -> zbus::Result<String>;
    /// [`set_mode`](Self::set_mode), whose sign-in is with a device code: the code, the
    /// address and how many seconds it works for, all empty and 0 when none is needed.
    fn set_mode_with_device_code(&self, mode: &str, force: bool) -> zbus::Result<(String, String, u32)>;
    /// Changes the account's app registration to `client_id` at `tenant`, two empty strings
    /// for K1Drive's own: the URL of the sign-in with it, empty for the registration the
    /// account has already. Nothing changes until that sign-in reaches the account's own
    /// OneDrive; then [`client_id`](Self::client_id) and [`tenant`](Self::tenant) say the new
    /// one and [`app_registration_changes`](Self::app_registration_changes) rises, and otherwise
    /// [`last_error`](Self::last_error) says why not
    /// (`dbus/io.github.kartas39.K1Drive.Account.xml`).
    fn set_app_registration(&self, client_id: &str, tenant: &str) -> zbus::Result<String>;
    /// [`set_app_registration`](Self::set_app_registration), whose sign-in is with a device
    /// code: the code, the address and how many seconds it works for, all empty and 0 for
    /// the registration the account has already.
    fn set_app_registration_with_device_code(&self, client_id: &str, tenant: &str) -> zbus::Result<(String, String, u32)>;
    /// [`set_app_registration`](Self::set_app_registration) for a Google Drive account: its
    /// app registration is `client_id` and `client_secret`. Signed in with again for the
    /// client ID it has already, as the secret given may be one the secret store does not
    /// keep.
    fn set_app_registration_with_secret(&self, client_id: &str, client_secret: &str) -> zbus::Result<String>;
    /// Begins the sign-in that asks for the consent to reach all files the person can open:
    /// its URL, empty where none is needed ([`all_files_consent`](Self::all_files_consent) is
    /// `not-needed` or `given`). Refused `NotSignedIn`. Nothing changes until the sign-in grants
    /// it for the account's own drive; then `all_files_consent` reads `given`, and otherwise
    /// [`last_error`](Self::last_error) says why not (`dbus/io.github.kartas39.K1Drive.Account.xml`).
    fn begin_all_files_consent(&self) -> zbus::Result<String>;
    /// [`begin_all_files_consent`](Self::begin_all_files_consent), whose sign-in is with a device
    /// code: the code, the address and how many seconds it works for, all empty and 0 where none
    /// is needed.
    fn begin_all_files_consent_with_device_code(&self) -> zbus::Result<(String, String, u32)>;

    /// The last element of the object path.
    #[zbus(property)]
    fn id(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn label(&self) -> zbus::Result<String>;
    /// The account's cloud drive service, `onedrive` or `google-drive`; it never changes.
    #[zbus(property)]
    fn service(&self) -> zbus::Result<String>;
    /// The client ID of the account's own app registration; empty for K1Drive's.
    #[zbus(property)]
    fn client_id(&self) -> zbus::Result<String>;
    /// The tenant its own app registration signs in at; empty for `common`.
    #[zbus(property)]
    fn tenant(&self) -> zbus::Result<String>;
    /// How many changes of the app registration went through since the daemon started, a sign-in
    /// again with the same client ID and another client secret among them: what a change's
    /// caller waits to see rise.
    #[zbus(property)]
    fn app_registration_changes(&self) -> zbus::Result<u64>;
    /// The mode the account runs in: `read-only` or `read-write`.
    #[zbus(property)]
    fn mode(&self) -> zbus::Result<String>;
    /// `signed-out`, `signing-in` or `signed-in`.
    #[zbus(property)]
    fn state(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn last_error(&self) -> zbus::Result<String>;
    /// The user asked for read-only while changes were unsent: the account is read-write
    /// still, sends them, and switches by itself when none is left
    /// ([`set_mode`](Self::set_mode) forced switches at once; to read-write takes the wish back).
    #[zbus(property)]
    fn read_only_wanted(&self) -> zbus::Result<bool>;
    /// While [`read_only_wanted`](Self::read_only_wanted): how many changes are still to
    /// send before the switch; 0 otherwise.
    #[zbus(property)]
    fn unsent_before_read_only(&self) -> zbus::Result<u64>;
    /// Where the consent to reach all files stands: `not-needed` (a Google Drive account, a
    /// personal Microsoft account), `not-given`, `given`, or empty while not known.
    #[zbus(property)]
    fn all_files_consent(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn display_name(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn email(&self) -> zbus::Result<String>;
    /// The account's one quota, whoever read it: bytes used and in all, Graph's
    /// `quota.remaining` less what went up since, and `quota.state`; 0 and empty until read.
    #[zbus(property)]
    fn quota_used(&self) -> zbus::Result<u64>;
    #[zbus(property)]
    fn quota_total(&self) -> zbus::Result<u64>;
    #[zbus(property)]
    fn quota_remaining(&self) -> zbus::Result<u64>;
    #[zbus(property)]
    fn quota_state(&self) -> zbus::Result<String>;
}

/// `/io/github/kartas39/K1Drive/Accounts/<id>`: that account's folder.
#[zbus::proxy(
    interface = "io.github.kartas39.K1Drive.Folder",
    default_service = "io.github.kartas39.K1Drive.Daemon"
)]
pub trait Folder {
    /// Refused `Overlaps` for a folder that is, is inside, or contains
    /// another account's folder.
    fn register(&self, path: &str) -> zbus::Result<()>;
    fn unregister(&self) -> zbus::Result<()>;
    fn refresh(&self) -> zbus::Result<()>;
    fn skipped(&self) -> zbus::Result<Vec<NotInFolder>>;
    fn free_up_space(&self) -> zbus::Result<FreedSpace>;
    /// Nothing is uploaded, and OneDrive is not asked, for `seconds` — or
    /// until [`resume`](Self::resume) when 0.
    fn pause(&self, seconds: u32) -> zbus::Result<()>;
    fn resume(&self) -> zbus::Result<()>;
    /// Refused `org.freedesktop.DBus.Error.InvalidArgs` for a pattern that
    /// cannot match a name.
    fn set_ignore_patterns(&self, patterns: &[&str]) -> zbus::Result<()>;
    /// Written to `config.toml`; refused `Unsupported` for a folder not connected to OneDrive.
    fn set_thumbnails(&self, on: bool) -> zbus::Result<()>;
    /// How many gigabytes of the free space of this computer's disk the downloads of
    /// files kept on this device leave. Written to `config.toml`; refused `Unsupported`
    /// for a folder not connected to OneDrive.
    fn set_free_space_reserve(&self, gigabytes: u64) -> zbus::Result<()>;
    /// Lifts this account's automatic hold until a source or the hold's settings
    /// ([`AccountsProxy::pause_on_metered`], [`AccountsProxy::on_battery`]) change.
    fn sync_anyway(&self) -> zbus::Result<()>;

    #[zbus(property)]
    fn path(&self) -> zbus::Result<String>;
    /// `none`, `waiting`, `listing`, `ready` or `error`.
    #[zbus(property)]
    fn state(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn last_error(&self) -> zbus::Result<String>;
    /// The state the account is in as a whole, and the reason for it: the spellings of
    /// [`overall::State`](crate::overall::State) and [`overall::Reason`](crate::overall::Reason).
    #[zbus(property)]
    fn overall(&self) -> zbus::Result<crate::overall::Overall>;
    /// What the folder's sync is doing, the reason that holds when nothing needs the person:
    /// one of [`overall::Reason`](crate::overall::Reason)'s spellings, empty while the
    /// folder does not run.
    #[zbus(property)]
    fn sync_reason(&self) -> zbus::Result<String>;
    /// The sentence of the trouble there is now, whatever `Overall`'s reason is: the error
    /// the folder stopped on, or the trouble that does not stop it; empty with none.
    #[zbus(property)]
    fn trouble(&self) -> zbus::Result<String>;
    /// `onedrive`, `local`, or empty for none.
    #[zbus(property)]
    fn source(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn items_listed(&self) -> zbus::Result<u64>;
    #[zbus(property)]
    fn items_placed(&self) -> zbus::Result<u64>;
    #[zbus(property)]
    fn skipped_count(&self) -> zbus::Result<u64>;
    /// Unix seconds of the last successful check with OneDrive; 0 = never.
    #[zbus(property)]
    fn last_checked(&self) -> zbus::Result<i64>;
    /// What the folder's files take on disk (`st_blocks * 512`).
    #[zbus(property)]
    fn local_bytes(&self) -> zbus::Result<u64>;
    /// Files and folders with an "Always keep on this device" pin of their own.
    #[zbus(property)]
    fn pinned_count(&self) -> zbus::Result<u32>;
    /// The sizes of the files those pins hold.
    #[zbus(property)]
    fn pinned_bytes(&self) -> zbus::Result<u64>;
    #[zbus(property)]
    fn ignore_patterns(&self) -> zbus::Result<Vec<String>>;
    #[zbus(property)]
    fn paused(&self) -> zbus::Result<bool>;
    /// Unix seconds when the pause ends by itself; 0 until resumed, or not paused.
    #[zbus(property)]
    fn paused_until(&self) -> zbus::Result<i64>;
    /// Whether Graph's thumbnails of images, videos and documents are fetched.
    #[zbus(property)]
    fn thumbnails(&self) -> zbus::Result<bool>;
    /// How many gigabytes of the free space of this computer's disk the downloads of
    /// files kept on this device leave.
    #[zbus(property)]
    fn free_space_reserve(&self) -> zbus::Result<u64>;
    /// Why the account holds back by itself: `metered`, `on-battery`, `power-saver`, or empty.
    #[zbus(property)]
    fn held_back(&self) -> zbus::Result<String>;
    /// Whether what is changed in the folder is uploaded now: false for a folder that runs
    /// read-only although its account is read-write (`LastError` says why).
    #[zbus(property)]
    fn writable(&self) -> zbus::Result<bool>;
    /// The folders shared with the account that it added to its files.
    #[zbus(property)]
    fn shared_folders(&self) -> zbus::Result<Vec<crate::rows::SharedFolder>>;
    /// How changes made in OneDrive arrive: `connected`, `connecting` or `off`.
    #[zbus(property)]
    fn live_changes(&self) -> zbus::Result<String>;
}

/// `/io/github/kartas39/K1Drive/Accounts/<id>`: what that account's folder moves now.
#[zbus::proxy(
    interface = "io.github.kartas39.K1Drive.Transfers",
    default_service = "io.github.kartas39.K1Drive.Daemon"
)]
pub trait Transfers {
    /// Downloads under way.
    #[zbus(property)]
    fn downloads(&self) -> zbus::Result<Vec<Transfer>>;
    /// Uploads under way.
    #[zbus(property)]
    fn uploads(&self) -> zbus::Result<Vec<Transfer>>;
    /// Bytes a second downloaded and uploaded, the average of the last 3 s.
    #[zbus(property)]
    fn download_speed(&self) -> zbus::Result<u64>;
    #[zbus(property)]
    fn upload_speed(&self) -> zbus::Result<u64>;
    /// Files downloading and uploading now: the entries of `downloads` and `uploads`.
    #[zbus(property)]
    fn active_downloads(&self) -> zbus::Result<u32>;
    /// Thumbnails being downloaded now; none of them is a file of `Downloads`.
    #[zbus(property)]
    fn thumbnail_downloads(&self) -> zbus::Result<u32>;
    #[zbus(property)]
    fn active_uploads(&self) -> zbus::Result<u32>;
    /// Every slot of the pool held now, the opens' reserve included (may be above the size).
    #[zbus(property)]
    fn pool_in_use(&self) -> zbus::Result<u32>;
    /// The account's transfer pool now, and its ceiling.
    #[zbus(property)]
    fn pool_size(&self) -> zbus::Result<u32>;
    #[zbus(property)]
    fn pool_ceiling(&self) -> zbus::Result<u32>;
    /// The large files (100 MiB and up) the sync moves now, each once; files being opened
    /// left out.
    #[zbus(property)]
    fn large_files(&self) -> zbus::Result<u32>;
    /// The streams of large sync transfers under way now, and how many may run at once.
    #[zbus(property)]
    fn large_streams(&self) -> zbus::Result<u32>;
    #[zbus(property)]
    fn large_stream_limit(&self) -> zbus::Result<u32>;
    /// Seconds left of OneDrive's `Retry-After` wait; 0 when there is none.
    #[zbus(property)]
    fn retry_after(&self) -> zbus::Result<u32>;
    /// The full path of the file a program was first refused the content of during the
    /// `Retry-After` that runs; empty when none was, and when no wait runs.
    #[zbus(property)]
    fn retry_after_refusal(&self) -> zbus::Result<String>;
    /// The queue totals: files left to download (the pinned files whose content is not on
    /// this computer yet, and each file being opened while its download runs) and changes
    /// left to upload, their bytes, the bytes done in this run, and the seconds left (0: unknown).
    #[zbus(property)]
    fn download_left_count(&self) -> zbus::Result<u32>;
    #[zbus(property)]
    fn download_left_bytes(&self) -> zbus::Result<u64>;
    #[zbus(property)]
    fn download_done_bytes(&self) -> zbus::Result<u64>;
    #[zbus(property)]
    fn download_time_left(&self) -> zbus::Result<u32>;
    #[zbus(property)]
    fn upload_left_count(&self) -> zbus::Result<u32>;
    #[zbus(property)]
    fn upload_left_bytes(&self) -> zbus::Result<u64>;
    #[zbus(property)]
    fn upload_done_bytes(&self) -> zbus::Result<u64>;
    #[zbus(property)]
    fn upload_time_left(&self) -> zbus::Result<u32>;

    /// A download of `Downloads` ended, `outcome` a `TransferOutcome`'s spelling and `reason`
    /// a `DownloadFailure`'s code, empty for `done`.
    #[zbus(signal)]
    fn download_ended(&self, id: u64, path: String, outcome: String, reason: String) -> zbus::Result<()>;
    /// An upload of `Uploads` ended, `reason` a `Reason` as stored, empty when there is none.
    #[zbus(signal)]
    fn upload_ended(&self, id: u64, path: String, outcome: String, reason: String) -> zbus::Result<()>;
}

/// `/io/github/kartas39/K1Drive/Accounts/<id>`: the changes made in that account's folder that wait
/// to be uploaded, and what is kept back.
#[zbus::proxy(
    interface = "io.github.kartas39.K1Drive.UploadQueue",
    default_service = "io.github.kartas39.K1Drive.Daemon"
)]
pub trait UploadQueue {
    /// The changes waiting to be uploaded, oldest first, at most `limit` (0 for all).
    fn changes(&self, limit: u32) -> zbus::Result<Vec<Change>>;
    /// How many changes made here are not sent, whatever holds them: for the warning
    /// before a Forget and a removal of the account. Answered for a folder in any state.
    fn unsent_count(&self) -> zbus::Result<u64>;
    /// What stays on this computer and why.
    fn not_uploaded(&self) -> zbus::Result<Vec<KeptBack>>;
    /// What is kept back, one row per reason, by group: one-action, per-file, never,
    /// waiting, in that order.
    fn not_uploaded_summary(&self) -> zbus::Result<Vec<KeptBackReason>>;
    /// The files kept back for `reason` (as the summary names it), at most
    /// `limit` (0 for all), each with its reason as stored; and how many there are.
    fn not_uploaded_files(&self, reason: &str, limit: u32) -> zbus::Result<KeptBackFiles>;
    /// What was removed here in the shared folder at `path` and waits for an answer is removed
    /// in its owner's drive too, or shown here again: how many items.
    fn delete_removed(&self, path: &str) -> zbus::Result<u32>;
    fn restore_removed(&self, path: &str) -> zbus::Result<u32>;

    /// Changes waiting to be uploaded, and the size of what they send.
    #[zbus(property)]
    fn pending_count(&self) -> zbus::Result<u32>;
    #[zbus(property)]
    fn pending_bytes(&self) -> zbus::Result<u64>;
    /// Changes that need the user before they can go up.
    #[zbus(property)]
    fn blocked_count(&self) -> zbus::Result<u32>;
    /// The shared folders with removals made here that wait for the person's answer.
    #[zbus(property)]
    fn removals_to_confirm(&self) -> zbus::Result<Vec<crate::rows::RemovalsToConfirm>>;
    /// OneDrive is full: no content goes up until a quota read finds space.
    #[zbus(property)]
    fn quota_full(&self) -> zbus::Result<bool>;
    /// While full: the changes that send content, and their size.
    #[zbus(property)]
    fn quota_waiting_count(&self) -> zbus::Result<u32>;
    #[zbus(property)]
    fn quota_waiting_bytes(&self) -> zbus::Result<u64>;
    /// Files refused as too big for the space left.
    #[zbus(property)]
    fn too_big_count(&self) -> zbus::Result<u32>;
}

/// `/io/github/kartas39/K1Drive/Accounts/<id>`: the local versions that account's folder kept.
#[zbus::proxy(
    interface = "io.github.kartas39.K1Drive.Conflicts",
    default_service = "io.github.kartas39.K1Drive.Daemon"
)]
pub trait Conflicts {
    fn list(&self) -> zbus::Result<Vec<Conflict>>;
    fn dismiss(&self, kept_path: &str) -> zbus::Result<()>;

    #[zbus(property)]
    fn count(&self) -> zbus::Result<u32>;
    /// What a copy of a file changed on both sides is named after.
    #[zbus(property)]
    fn machine_name(&self) -> zbus::Result<String>;
}

/// `/io/github/kartas39/K1Drive/Accounts/<id>`: the start-up check of that account's folder.
#[zbus::proxy(
    interface = "io.github.kartas39.K1Drive.LocalScan",
    default_service = "io.github.kartas39.K1Drive.Daemon"
)]
pub trait LocalScan {
    /// `running`, `idle`, or `none` for a read-only folder.
    #[zbus(property)]
    fn state(&self) -> zbus::Result<String>;
    /// Why it runs: start.
    #[zbus(property)]
    fn reason(&self) -> zbus::Result<String>;
    /// Unix seconds when it started.
    #[zbus(property)]
    fn started(&self) -> zbus::Result<i64>;
    /// Unix seconds when the last scan finished (0: none yet), and how long it took.
    #[zbus(property)]
    fn finished(&self) -> zbus::Result<i64>;
    #[zbus(property)]
    fn took(&self) -> zbus::Result<u32>;
}

/// `/io/github/kartas39/K1Drive/Accounts/<id>`: what happened in that account's folder.
#[zbus::proxy(
    interface = "io.github.kartas39.K1Drive.ActivityLog",
    default_service = "io.github.kartas39.K1Drive.Daemon"
)]
pub trait ActivityLog {
    /// The last `limit` events, newest first.
    fn recent(&self, limit: u32) -> zbus::Result<Vec<Event>>;

    #[zbus(signal)]
    fn added(&self, time: i64, kind: String, path: String, detail: String) -> zbus::Result<()>;
}

/// The six proxies of one account's folder, on one path.
#[derive(Clone)]
pub struct FolderProxies<'a> {
    pub folder: FolderProxy<'a>,
    pub transfers: TransfersProxy<'a>,
    pub queue: UploadQueueProxy<'a>,
    pub conflicts: ConflictsProxy<'a>,
    pub scan: LocalScanProxy<'a>,
    pub activity: ActivityLogProxy<'a>,
}

impl FolderProxies<'static> {
    /// The proxies of the folder of the account at `path`, caching properties as zbus does.
    pub async fn new(conn: &zbus::Connection, path: OwnedObjectPath) -> zbus::Result<Self> {
        Self::build(conn, path, zbus::proxy::CacheProperties::Lazily).await
    }

    /// As [`new`](Self::new), each property read from the daemon every time.
    pub async fn uncached(conn: &zbus::Connection, path: OwnedObjectPath) -> zbus::Result<Self> {
        Self::build(conn, path, zbus::proxy::CacheProperties::No).await
    }

    async fn build(
        conn: &zbus::Connection,
        path: OwnedObjectPath,
        cache: zbus::proxy::CacheProperties,
    ) -> zbus::Result<Self> {
        Ok(Self {
            folder: FolderProxy::builder(conn).path(path.clone()).cache_properties(cache).build().await?,
            transfers: TransfersProxy::builder(conn).path(path.clone()).cache_properties(cache).build().await?,
            queue: UploadQueueProxy::builder(conn).path(path.clone()).cache_properties(cache).build().await?,
            conflicts: ConflictsProxy::builder(conn).path(path.clone()).cache_properties(cache).build().await?,
            scan: LocalScanProxy::builder(conn).path(path.clone()).cache_properties(cache).build().await?,
            activity: ActivityLogProxy::builder(conn).path(path).cache_properties(cache).build().await?,
        })
    }
}

/// `/io/github/kartas39/K1Drive/Accounts/<id>`: development only.
#[zbus::proxy(
    interface = "io.github.kartas39.K1Drive.TokenExport",
    default_service = "io.github.kartas39.K1Drive.Daemon"
)]
pub trait TokenExport {
    /// An access token of this account that can change nothing, whatever
    /// its mode. Refused `NotSignedIn` when there is none.
    fn read_only(&self) -> zbus::Result<String>;
    /// The test-account harness's token, which can change files. Refused
    /// `WritesNotAllowed` for an account whose drive `write_test_drive_ids`
    /// does not list, `ModeNotGranted` for one that is not read-write.
    fn read_write(&self) -> zbus::Result<String>;
}

/// `/io/github/kartas39/K1Drive/Accounts`: development only, as [`TokenExportProxy`] is.
#[zbus::proxy(
    interface = "io.github.kartas39.K1Drive.DevTools",
    default_service = "io.github.kartas39.K1Drive.Daemon",
    default_path = "/io/github/kartas39/K1Drive/Accounts"
)]
pub trait DevTools {
    /// Adds a signed-out, read-only account with no folder under `label`, which never has
    /// to sign in; its object path. Refused `InvalidArgs` for a label that breaks the rules.
    fn add_account(&self, label: &str) -> zbus::Result<OwnedObjectPath>;
}

#[cfg(test)]
mod tests;
