//! What the account's folder is — absent, down, or up with its sync running or stopped — and
//! every change of that ([`FolderLifecycle`]): its registration, bring-up and take-down, the
//! start and stop of its sync, its Forget and the account's retirement, the mode it follows,
//! and the daemon's end.

pub(crate) mod bring_up;
pub(in crate::account_folder) mod folder;
pub(crate) mod mode;
pub(in crate::account_folder) mod publish;
pub(crate) mod start_stop;
pub(crate) mod take_down;
/// Test code: a folder put into a state by hand.
#[cfg(test)]
pub(in crate::account_folder) mod staged_folder;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::{Arc, Weak};

use tokio::sync::watch;

use super::sync_settings::SyncSettings;
use super::wiring::{SyncPaths, Wiring};
use crate::cloud_service::CloudService;
use crate::config::AccountId;
use crate::content_source::source;
use crate::folder::root::SyncRoot;
use crate::listing::listing_cycle;
use crate::status::report::Report;
use crate::status::snapshot::SyncStateHandle;
use crate::sync_parts::restore_requests::RestoreRequests;
use folder::{Folder, PublishedFolder};

/// What the account's folder is, and every change of that: the one owner of [`Folder`], under
/// the folder's lock, and of the published folder the other parts read.
///
/// A folder that is up shows the cloud through its mount (`crate::mount`); the lifecycle
/// starts and stops the sync behind it, and keeps what a stopped sync leaves.
pub struct FolderLifecycle {
    /// The account's span (`FolderAccount::span`): every method runs in it.
    span: tracing::Span,
    /// What the account's folder was made with: the registry, the account, its section of
    /// `config.toml`, the cloud, and the rest of [`Wiring`]. Never changed.
    wiring: Wiring,
    state: SyncStateHandle,
    /// What the folder is ([`Folder`]), inside the lock that guards it: the only async
    /// lock of the account's folder.
    ///
    /// Taken for writing only by [`change`](Self::change) and
    /// [`hold_folder`](Self::hold_folder): by everything that changes which folder is
    /// registered, how, in which mode, or whether the account takes one — for the whole of
    /// the change, with the folder's sync stopped unless the change holds it running. Taken
    /// for reading by `refresh`, `follow_account` and `retry_after_take_down`, and by a step
    /// towards the folder, through the lease the plan's task is given, while it changes the
    /// folder.
    ///
    /// zbus runs every method call in a task of its own, so without it two
    /// registrations both passed the "no root yet" check before either had
    /// committed, and the last commit won.
    folder: Arc<tokio::sync::RwLock<Folder>>,
    /// The folder as last published (`publish`), for the parts that only look and the
    /// synchronous callers. Written by nothing but `publish`.
    published_folder: watch::Sender<PublishedFolder>,
    /// The activity log, the conflicts, the downloads under way and the
    /// folder's space, shared with the folder's mount and its sync. Its store is a clone of the folder's, attached by
    /// the start that opens it (`sync_tasks::start_order`) and detached before a take-down or a Forget closes it
    /// (`let_go_of_activity`): it stays attached while a stopped sync keeps its parts.
    report: Report,
    /// The account's sync settings: every start takes `Running` and the ignore list from
    /// them, and the pause is shown and dropped through them.
    sync_settings: Arc<SyncSettings>,
    /// The account's transfer pool (`k1drive_cloud::transfer_pool`): every download, upload and
    /// change of an item takes a slot of it. The folder's drive reports into it.
    pool: Arc<k1drive_cloud::transfer_pool::TransferPool>,
    /// The folder's drive, opened once from the wiring's connection; `None` when the daemon
    /// was given no drive: the tests' guard that no registration reaches a mount on the
    /// host.
    drive: Option<Arc<dyn k1drive_cloud::CloudDrive>>,
    /// Whether the service answers the account's requests: one for the account's life,
    /// which the drive reports into and every sync of its folder follows
    /// (`SendingHolds::follow_reachability`).
    reachability: Arc<k1drive_cloud::reachability::Reachability>,
    /// The large pinned files downloading in parts, and how many streams each has: who is
    /// due the next free large slot of `pool` (`source::parts`).
    parts: Arc<source::Share>,
    /// The daemon's end reached this account (`end_at_daemon_stop`), cancelled before anything of it is waited
    /// for: no sync of its folder is started any more, whoever asks (`start_sync` reads it), and the requests of
    /// a start under way are cut (`FolderStartInput::daemon_end`).
    daemon_end: tokio_util::sync::CancellationToken,
    /// The start or the stop of the folder's sync that runs now, and what it left when its caller was cut
    /// ([`folder::SyncChangeTask`]).
    sync_change: folder::SyncChangeTask,
    /// The lifecycle itself: a start gives the mount the report of its take-down, which reaches the
    /// lifecycle by a weak reference (`take_down_report`). Weak: it keeps nothing alive.
    me: Weak<FolderLifecycle>,
    /// The restores of a file's version whose request is in flight, which `FileCalls`
    /// begins: made once for the account's life. The switch to read-only waits for them,
    /// and the account asks them before it gives its token up (`mode`); the lifecycle only
    /// reads the count.
    restore_requests: Arc<RestoreRequests>,
}

/// What [`FolderLifecycle`] is made over: the account's handles, which its other parts share.
pub(in crate::account_folder) struct FolderLifecycleInput {
    pub(in crate::account_folder) span: tracing::Span,
    pub(in crate::account_folder) wiring: Wiring,
    pub(in crate::account_folder) state: SyncStateHandle,
    pub(in crate::account_folder) report: Report,
    pub(in crate::account_folder) sync_settings: Arc<SyncSettings>,
    pub(in crate::account_folder) pool: Arc<k1drive_cloud::transfer_pool::TransferPool>,
    pub(in crate::account_folder) drive: Option<Arc<dyn k1drive_cloud::CloudDrive>>,
    pub(in crate::account_folder) reachability: Arc<k1drive_cloud::reachability::Reachability>,
    pub(in crate::account_folder) published_folder: watch::Sender<PublishedFolder>,
    pub(in crate::account_folder) restore_requests: Arc<RestoreRequests>,
}

impl FolderLifecycle {
    /// The lifecycle of the folder `input` names, with no folder yet: `restore` or a
    /// registration brings one.
    pub(in crate::account_folder) fn new(input: FolderLifecycleInput) -> Arc<Self> {
        let FolderLifecycleInput { span, wiring, state, report, sync_settings, pool, drive, reachability, published_folder, restore_requests } = input;
        // `me` lets a method of `&self` hand the lifecycle on: to the mount's take-down report
        // and to the adoption of a cut change by a weak reference, which keeps nothing alive;
        // to a Forget's task for as long as it runs.
        Arc::new_cyclic(|me: &Weak<Self>| Self {
            span,
            wiring,
            state,
            folder: Arc::new(tokio::sync::RwLock::new(Folder::new())),
            published_folder,
            report,
            sync_settings,
            pool,
            drive,
            reachability,
            parts: source::Share::new(),
            daemon_end: tokio_util::sync::CancellationToken::new(),
            sync_change: folder::SyncChangeTask::default(),
            me: me.clone(),
            restore_requests,
        })
    }

    /// The account's service, which never changes.
    fn service(&self) -> CloudService {
        self.wiring.account_section.service()
    }

    /// The account this is the folder of.
    fn id(&self) -> &AccountId {
        self.wiring.account_section.account_id()
    }

    /// The account's quota, which the uploads' space check reads and adjusts: the one
    /// `Account` serves.
    fn quota(&self) -> crate::account::quota::Quota {
        self.wiring.account.quota()
    }

    /// What this folder's cycles ask of, or tell, the rest of the daemon: a drive that is
    /// not the folder's is told to the account, which records it and works its mode out
    /// again.
    fn neighbours(&self) -> listing_cycle::Neighbours {
        let account = Arc::clone(&self.wiring.account);
        listing_cycle::Neighbours { drive_seen: Arc::new(move |drive| account.drive_seen(drive)) }
    }

    /// The drive a folder shows; without one, none can be registered.
    fn drive(&self) -> Option<&Arc<dyn k1drive_cloud::CloudDrive>> {
        self.drive.as_ref()
    }

    /// Where the folder's tree store and thumbnails go.
    fn sync_paths(&self) -> Option<&SyncPaths> {
        self.wiring.cloud.as_ref().map(|cloud| &cloud.paths)
    }

    /// Every folder this account holds or records: the one it acts on, and
    /// the one `config.toml` names (held back, or being registered).
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(in crate::account_folder) fn folders(&self) -> Vec<PathBuf> {
        // The record is taken out first: the published folder is not held while `config.toml` is read.
        let record = self.published_folder.borrow().record.clone();
        folder::collect_folders(record.as_ref(), self.wiring.account_section.read_root().as_ref())
    }

    /// The folder this account acts on, up or not; none without one.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) fn root(&self) -> Option<SyncRoot> {
        self.published_folder.borrow().record.as_ref().map(|record| record.root.clone())
    }

    /// The path of the folder this account acts on, up or not; none without one.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn folder_path(&self) -> Option<PathBuf> {
        self.root().map(|root| root.path)
    }

    /// The daemon is stopping: the ONE call of the daemon's end for this account's
    /// folder. Nothing new is sent, the requests in flight are cut or settled, the sync
    /// is stopped, and then the folder loses its mount and is locked, so that it shows
    /// its downloaded files and takes nothing until the daemon is back. Its path, for
    /// the desktop to be told; `None` for an account whose folder is not mounted. A second
    /// signal cuts the caller's wait (`crate::daemon::stop`): the work runs in a task of its
    /// own, which a caller that is cut leaves running until the process exits.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn end_at_daemon_stop(&self) -> Option<PathBuf> {
        // Nothing starts this folder from here on, also when this call is cut before it has the folder's lock: a
        // `Refresh()` during the stop, the report of the mount that is being stopped, a change that starts
        // again what ran — the adoption of this call's own stop among them.
        self.daemon_end.cancel();
        let mut stopped = self.change().await;
        // A folder a fault took down is not tried again: the daemon ends.
        if let Some(folder::Sync::Stopped(folder::Why::TakenDown { next_try_at, .. })) = stopped.folder_mut().sync_mut() {
            *next_try_at = None;
        }
        let record = stopped.folder_mut().record_mut()?;
        let path = record.root.path.clone();
        let kept = record.kept.parts.take()?;
        // The published folder lets go of the parts: nothing of the bus reaches a mount that is
        // being stopped.
        stopped.publish();
        // In a task of its own: a caller cut by a second signal leaves it running until the process exits.
        if let Err(error) = crate::task_start::task(crate::sync_tasks::stop_order::end_kept_folder_at_daemon_stop(kept)).await {
            tracing::warn!("the task ending the folder {} at the daemon's stop failed: {error}", path.display());
        }
        Some(path)
    }

    /// `Writable`: whether the folder takes changes now, and what is changed in it is
    /// uploaded: its mount says (`AccessModeSwitch::is_read_write`).
    #[cfg(any(test, feature = "testing", feature = "fault-injection"))]
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn writable(&self) -> bool {
        self.state.get().folder.writable
    }
}

impl Drop for FolderLifecycle {
    /// The published folder lets go of the running sync's handles: a part of that sync reads the
    /// published folder (what holds its sending), so left there they would keep each other, and the
    /// tree store, alive after the lifecycle. The sync itself goes with the folder's state, which
    /// tells its parts to stop.
    fn drop(&mut self) {
        self.published_folder.send_replace(PublishedFolder::default());
    }
}
