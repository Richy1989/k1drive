//! `SyncService`: one account's folder, made of its parts — the `io.github.kartas39.K1Drive.Folder`
//! D-Bus surface's own half of the work and its sibling interfaces' (`dbus/folder.rs` and the
//! rest are thin zbus wrappers around the parts, the same split `crate::account`/`crate::dbus`
//! uses for `Account`). There is one `SyncService` per account; the list of them is the
//! daemon's, in `registry.rs`.

pub mod account_section;
pub mod file_calls;
pub mod folder_activity;
pub mod folder_lifecycle;
pub mod registry;
pub mod sync_settings;
pub mod unsynced_items;
#[cfg(any(test, feature = "fault-injection"))]
pub mod testing;
pub mod wiring;

use std::sync::Arc;

use tokio::sync::watch;

use crate::account::FolderAccount;
use crate::folder::root::RegisterError;
use crate::status::report::Report;
use crate::status::snapshot::{SyncSnapshot, SyncStateHandle};
use crate::status::totals::TotalsTask;

use folder_lifecycle::folder::PublishedFolder;
pub use account_section::AccountSection;
pub use file_calls::FileCalls;
pub use folder_activity::FolderActivity;
pub use folder_lifecycle::FolderLifecycle;
pub use sync_settings::SyncSettings;
pub use unsynced_items::UnsyncedItems;
pub use wiring::{Cloud, SyncPaths, Transfers, Wiring};

/// Everything the folder can refuse.
#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("the folder must be empty")]
    NotEmpty,
    /// What the folder or its filesystem cannot do: `why`, of the folder at `path` when the
    /// sentence names it in front.
    #[error("{}", match path { Some(path) => format!("{path}: {why}"), None => why.clone() })]
    Unsupported { path: Option<String>, why: String },
    #[error("the file is in use")]
    InUse,
    #[error("no sync root is registered")]
    NoRoot,
    #[error("not a file of the account's drive")]
    NotManaged,
    /// The file is being downloaded, so there is no copy to free yet.
    #[error("the file is being downloaded")]
    NotHydrated,
    /// A path the folder does not hold, as the call named it.
    #[error("not a file or folder inside this sync root")]
    OutsideRoot(String),
    /// A folder that remembers another account's drive and is not empty
    /// (`docs/design/accounts.md` §6.3).
    #[error("this folder holds another account's files; choose an empty folder")]
    ForeignFolder,
    /// A folder that is, is inside, or contains another account's folder
    /// (§6.3); the other account's label.
    #[error("this folder is, is inside, or contains the folder of the account '{0}'")]
    Overlaps(String),
    #[error("a sync root is already registered; forget it first")]
    AlreadyRegistered,
    #[error("nobody is signed in")]
    NotSignedIn,
    #[error("no conflict is recorded for {0}")]
    NoConflict(String),
    /// A free-up of a file a pin keeps on this device: its path.
    #[error("{} is pinned: unpin it first", .0.display())]
    NotAllowed(std::path::PathBuf),
    /// A free-up of a file with a change waiting to be uploaded (`docs/design/pinning.md`
    /// §4.1): the message names it.
    #[error("{0} is not uploaded yet, so freeing it up would lose the changes made here")]
    NotUploaded(String),
    /// `WebUrl` or `Revisions` of a file or folder that carries no item id: the cloud does
    /// not have it yet, so it has no page and no revisions there. `Files` answers it
    /// `NotUploaded`.
    #[error("{0} is not uploaded yet, so the account's drive does not have it")]
    NotInCloud(String),
    /// `RestoreRevision` of a file that is not what was read of it: it changed in the cloud,
    /// or is gone from there, since. The sentence says which.
    #[error("{0}")]
    ItemChanged(String),
    /// A restore of a revision that may not be sent now, and why
    /// ([`file_calls::file_revisions::decide_restore`]).
    #[error("{0}")]
    RestoreRefused(file_calls::file_revisions::RestoreRefusal),
    /// The cloud did not answer (`WebUrl`): no network, the service kept refusing, the
    /// secret storage is locked, or the answer could not be read. The message
    /// is that cause alone; the clients put their own sentence in front of it.
    #[error("{0}")]
    Unreachable(String),
    /// An argument no value of which makes sense (`SetIgnorePatterns`, a folder to register
    /// whose path does not start at `/`).
    #[error("{0}")]
    InvalidArgs(String),
    /// `config.toml` could not be read or written.
    #[error("{0}")]
    Config(String),
    /// The folder's tree store could not be read or written.
    #[error("{0}")]
    Store(String),
    /// A folder is recorded and not up — a bring-up failed, `config.toml` does not say
    /// what it shows: why. The call needs a folder whose sync runs.
    #[error("the folder is not up: {0}")]
    FolderDown(String),
    /// The folder is up, and its sync is not running, or has not started: the whole
    /// sentence, with why. The call needs a folder whose sync runs.
    #[error("{0}")]
    NotUp(String),
    /// The account is held back (`config.toml` gives it what an earlier account has): why.
    #[error("{0}")]
    HeldBack(String),
    /// The cloud asked the account to wait (`429` or `503` with a `Retry-After`), and a
    /// download was asked for meanwhile (`Files.Hydrate`), or it answered a restore of a
    /// revision so (`Files.RestoreRevision`): the sentence, with the seconds left.
    #[error("{0}")]
    Throttled(String),
    /// `Accounts.Remove` is taking the account away.
    #[error("this account is being removed")]
    Removing,
    /// The daemon is stopping, and gave up the work the call needed.
    #[error("the daemon is stopping")]
    Stopping,
    /// A file of the folder could not be read or changed, or a task of the daemon's own
    /// failed.
    #[error("{0}")]
    Io(String),
}

impl From<RegisterError> for SyncError {
    fn from(e: RegisterError) -> Self {
        match e {
            RegisterError::NotADirectory | RegisterError::Missing => SyncError::Unsupported { path: None, why: e.to_string() },
            RegisterError::NotEmpty => SyncError::NotEmpty,
            // One name on the bus for both, as before the two were told apart.
            RegisterError::Unsupported { path, why } => SyncError::Unsupported { path: Some(path.display().to_string()), why },
            RegisterError::Io { path, why } => SyncError::Unsupported { path: path.map(|path| path.display().to_string()), why },
        }
    }
}

/// One account's folder, made of its parts: what the folder is and every change of that
/// ([`FolderLifecycle`]), the account's sync settings ([`SyncSettings`]), the calls on one of
/// its files ([`FileCalls`]), its items not in step with the cloud ([`UnsyncedItems`]) and its
/// activity ([`FolderActivity`]) — what that account's `io.github.kartas39.K1Drive.Folder` and
/// its sibling interfaces expose, each served by one part, and what
/// `io.github.kartas39.K1Drive.Files` routes to it.
///
/// It holds the parts and the handles they share, and does nothing itself: every call goes to
/// the part that answers it. The parts hold no `Arc` of each other in a cycle.
pub struct SyncService {
    /// The account's span (`FolderAccount::span`): every method runs in it.
    span: tracing::Span,
    account_section: AccountSection,
    account: Arc<dyn FolderAccount>,
    state: SyncStateHandle,
    /// The activity log, the conflicts, the downloads under way and the folder's space,
    /// shared with the folder's mount and its sync (`FolderLifecycle::report`).
    report: Report,
    folder_lifecycle: Arc<FolderLifecycle>,
    sync_settings: Arc<SyncSettings>,
    file_calls: FileCalls,
    unsynced_items: UnsyncedItems,
    folder_activity: FolderActivity,
    /// The task that counts the queue totals into the published state: the account's own,
    /// from its making to its drop, whether or not anything shows the account.
    _totals: TotalsTask,
}

impl SyncService {
    /// One account's folder, made with `wiring`, on a tokio runtime: its totals are counted
    /// from now on. It is not one of the daemon's accounts until whoever made it adds it
    /// to the registry ([`registry::Registry::add`]).
    pub fn new(wiring: Wiring) -> Arc<Self> {
        // What it starts here is the account's too.
        let span = wiring.account.span();
        let _span = span.enter();
        let account_section = wiring.account_section.clone();
        let account = Arc::clone(&wiring.account);
        let state = SyncStateHandle::new(SyncSnapshot { service: account_section.service(), ..SyncSnapshot::default() });
        // The account's one pool and reachability, which every drive of the account reports into
        // (`docs/design/account-drives.md` §2.2); a folder with no cloud has its own, which nothing
        // reports into.
        let (pool, reachability) = match &wiring.cloud {
            Some(cloud) => (Arc::clone(cloud.connection.pool()), Arc::clone(cloud.connection.reachability())),
            None => (k1drive_cloud::transfer_pool::TransferPool::new(k1drive_cloud::transfer_pool::DEFAULT_CEILING), k1drive_cloud::reachability::Reachability::new()),
        };
        let shown = state.clone();
        pool.set_observer(Arc::new(move |throughput| shown.set_throughput(throughput)));
        pool.set_limits(wiring.transfers.ceiling, wiring.transfers.large);
        let drives = wiring.cloud.as_ref().map(|cloud| crate::cloud_drives::CloudDrives::of_connection(&cloud.connection));
        let report = Report::new(state.clone());
        let published_folder = watch::Sender::new(PublishedFolder::default());
        let restore_requests = Arc::new(crate::sync_parts::restore_requests::RestoreRequests::new());
        let sync_settings = SyncSettings::new(span.clone(), account_section.clone(), state.clone(), Arc::clone(&pool), published_folder.subscribe(), Arc::clone(&wiring.clock));
        let file_calls = FileCalls::new(file_calls::FileCallsInput {
            span: span.clone(),
            account_section: account_section.clone(),
            drives: drives.clone(),
            report: report.clone(),
            state: state.clone(),
            restore_requests: Arc::clone(&restore_requests),
            clock: Arc::clone(&wiring.clock),
            published_folder: published_folder.subscribe(),
        });
        let tree_db = wiring.cloud.as_ref().map(|cloud| cloud.paths.tree_db.clone());
        let unsynced_items = UnsyncedItems::new(span.clone(), account_section.clone(), tree_db, Arc::clone(&wiring.clock), published_folder.subscribe());
        let folder_activity = FolderActivity::new(span.clone(), account_section.clone(), report.clone());
        let folder_lifecycle = FolderLifecycle::new(folder_lifecycle::FolderLifecycleInput {
            span: span.clone(),
            wiring,
            state: state.clone(),
            report: report.clone(),
            sync_settings: Arc::clone(&sync_settings),
            pool,
            drives,
            reachability,
            published_folder,
            restore_requests,
        });
        let totals = TotalsTask::start(state.clone(), report.transfers.clone());
        Arc::new(Self {
            span: span.clone(),
            account_section,
            account,
            state,
            report,
            folder_lifecycle,
            sync_settings,
            file_calls,
            unsynced_items,
            folder_activity,
            _totals: totals,
        })
    }

    /// The account this is the folder of.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn id(&self) -> &crate::config::AccountId {
        self.account_section.account_id()
    }

    /// The account's service, which never changes.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) fn service(&self) -> crate::cloud_service::CloudService {
        self.account_section.service()
    }

    /// The account's section of `config.toml`, and its own record of its folder.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn account_section(&self) -> &AccountSection {
        &self.account_section
    }

    /// The folder's account: its sign-in is part of the account's overall state
    /// (`status::overall`).
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn account(&self) -> &Arc<dyn FolderAccount> {
        &self.account
    }

    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn state(&self) -> &SyncStateHandle {
        &self.state
    }

    /// Where every download, free-up and step reports to.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn report(&self) -> &Report {
        &self.report
    }

    /// What the folder is, and every change of that.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn folder_lifecycle(&self) -> &Arc<FolderLifecycle> {
        &self.folder_lifecycle
    }

    /// The account's sync settings: `Folder`'s settings, its pause and the hold.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn sync_settings(&self) -> &Arc<SyncSettings> {
        &self.sync_settings
    }

    /// The calls on one file or folder of the account's folder.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn file_calls(&self) -> &FileCalls {
        &self.file_calls
    }

    /// The folder's items that are not in step with the cloud.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn unsynced_items(&self) -> &UnsyncedItems {
        &self.unsynced_items
    }

    /// The folder's activity log and conflicts.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn folder_activity(&self) -> &FolderActivity {
        &self.folder_activity
    }
}
