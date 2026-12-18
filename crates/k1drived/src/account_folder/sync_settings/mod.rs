//! The account's sync settings ([`SyncSettings`]): thumbnails, the free-space reserve, the
//! user's pause and the ignore list, kept in the account's section of `config.toml`, taken
//! at once, and shown with the hold they are weighed with (`pause`).

pub(crate) mod pause;
mod pause_clock;

use std::sync::{Arc, Weak};

use k1drive_cloud::transfer_pool::TransferPool;
use tokio::sync::watch;

use super::account_section::AccountSection;
use super::folder_lifecycle::folder::PublishedFolder;
use super::SyncError;
use crate::conditions::running::{Clock, Running, Settings};
use crate::local::{IgnoreList, SharedIgnore};
use crate::status::snapshot::{FolderSettings, SyncStateHandle};
use pause_clock::PauseClock;

/// What is published of `run` and `ignore` (`Folder.Thumbnails`, `FreeSpaceReserve`,
/// `IgnorePatterns`).
fn folder_settings(run: &Settings, ignore: &IgnoreList) -> FolderSettings {
    FolderSettings { thumbnails: run.thumbnails, free_space_reserve_gb: run.free_space_reserve_gb, ignore_patterns: ignore.patterns().to_vec() }
}

/// The account's sync settings, taken from its section of `config.toml` when the folder is
/// made and changed only by the calls here: each change is written there first, then taken,
/// then published. Whether the folder has a record, and the handles of a running sync the
/// pause reaches, are read from the folder as last published; nothing here changes the
/// folder.
pub struct SyncSettings {
    /// The account's span (`FolderAccount::span`): every method runs in it.
    span: tracing::Span,
    account_section: AccountSection,
    /// What background work runs now (`conditions::running`): the one place every reader
    /// of the pause asks, with the account's settings. A start hands it to the sync.
    running: Arc<Running>,
    /// The account's ignore list (`docs/design/writes.md` §3): the folder's mount reads it,
    /// `SetIgnorePatterns` changes it. A start hands it to the sync.
    ignore: SharedIgnore,
    /// The pause as it is shown, and the timer that ends a timed one.
    pause_clock: PauseClock,
    state: SyncStateHandle,
    /// The account's transfer pool, which hands out nothing but opens while the account's
    /// background work stops.
    pool: Arc<TransferPool>,
    published_folder: watch::Receiver<PublishedFolder>,
}

impl SyncSettings {
    /// The settings of the account of `account_section`, as its section has them, published
    /// into `state` at once. `clock` keeps the pause.
    pub(in crate::account_folder) fn new(
        span: tracing::Span,
        account_section: AccountSection,
        state: SyncStateHandle,
        pool: Arc<TransferPool>,
        published_folder: watch::Receiver<PublishedFolder>,
        clock: Arc<dyn Clock>,
    ) -> Arc<Self> {
        let running = Arc::new(Running::new(account_section.read_run_settings(), Arc::clone(&clock)));
        let ignore = account_section.read_ignore_list().shared();
        let settings = Arc::new_cyclic(|me: &Weak<Self>| {
            // The timed pause has run out: shown again, as it is now.
            let me = me.clone();
            let pause_clock = PauseClock::new(clock, move || {
                if let Some(settings) = me.upgrade() {
                    settings.show_pause();
                }
            });
            Self { span, account_section, running, ignore, pause_clock, state, pool, published_folder }
        });
        settings.publish_settings();
        settings
    }

    /// What background work runs now, for the start of the folder's sync.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(in crate::account_folder) fn running(&self) -> &Arc<Running> {
        &self.running
    }

    /// The account's ignore list, for the start of the folder's sync.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(in crate::account_folder) fn ignore_list(&self) -> &SharedIgnore {
        &self.ignore
    }

    /// The folder as last published.
    fn read_published_folder(&self) -> PublishedFolder {
        self.published_folder.borrow().clone()
    }

    /// Publishes the settings as they are taken now (`Folder.Thumbnails`, `FreeSpaceReserve`,
    /// `IgnorePatterns`; `docs/design/writes.md` §3 for the ignore list): every change of them
    /// is shown by this.
    fn publish_settings(&self) {
        // Read under the state's own lock: of two changes at once, the one published last
        // read last, so what is published is what is taken.
        self.state.update_if_changed(|s| s.settings = folder_settings(&self.running.settings(), &crate::panic::read(&self.ignore)));
    }

    /// `SetThumbnails`, `SetFreeSpaceReserve`, `Pause`, `Resume`: `change` is written to the account's section of
    /// `config.toml`, and taken at once. Refused `NoRoot` for an account with no folder.
    /// Nothing here needs the account's sync to be running.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn change_run_settings(&self, change: impl FnOnce(&mut Settings) + Send + 'static) -> Result<(), SyncError> {
        self.published_folder.borrow().require_record()?;
        // `config.toml` first, and the settings in memory only once it is written: a change
        // that is refused changes nothing, here or on the bus. One change at a time
        // ([`Running::changing`]), so two calls at once leave the file and memory the same.
        // Only what changed is written.
        let (running, section) = (Arc::clone(&self.running), self.account_section.clone());
        crate::task_start::blocking(move || {
            let _one = running.changing();
            let before = running.settings();
            let mut after = before;
            change(&mut after);
            section.save_run_settings(&before, &after)?;
            running.change(|s| *s = after);
            Ok::<_, SyncError>(())
        })
        .await
        .map_err(|e| SyncError::Io(format!("the settings task failed: {e}")))??;
        self.publish_settings();
        self.show_pause();
        Ok(())
    }

    /// `SetFreeSpaceReserve(gigabytes)`: how much of the free space of this computer's disk
    /// the downloads of pinned files leave from now on, written to `config.toml`. The
    /// plan of a running sync is woken: downloads that waited for space may start, and
    /// ones not started yet may wait.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn set_free_space_reserve(&self, gigabytes: u64) -> Result<(), SyncError> {
        self.change_run_settings(move |s| s.free_space_reserve_gb = gigabytes).await?;
        if let Some(parts) = self.read_published_folder().parts {
            parts.sync_plan_wake.wake(crate::sync_parts::sync_plan_wake::WakeCause::SendingHoldChanged);
        }
        Ok(())
    }

    /// `SetIgnorePatterns(patterns)`: the account's ignore list from now on,
    /// written to `config.toml`: the folder's mount goes by it for every change made from
    /// now on. Refused `InvalidArgs` for a pattern that
    /// cannot match a name ([`IgnoreList::invalid`]).
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn set_ignore_patterns(&self, patterns: Vec<String>) -> Result<(), SyncError> {
        if let Some((pattern, why)) = patterns.iter().find_map(|p| IgnoreList::invalid(p).map(|why| (p, why))) {
            return Err(SyncError::InvalidArgs(format!("{pattern:?}: {why}")));
        }
        let mut unique: Vec<String> = Vec::new();
        for pattern in patterns {
            if !unique.contains(&pattern) {
                unique.push(pattern);
            }
        }
        // `config.toml` and the list the mount reads change together, under the
        // list's own lock: two calls at once leave both the same (the upload queue on the bus).
        let (shared, section) = (Arc::clone(&self.ignore), self.account_section.clone());
        crate::task_start::blocking(move || {
            let mut list = crate::panic::write(&shared);
            section.save_ignore_list(unique.clone())?;
            *list = IgnoreList::new(unique);
            Ok::<(), SyncError>(())
        })
        .await
        .map_err(|e| SyncError::Io(format!("the settings task failed: {e}")))??;
        self.publish_settings();
        // A folder whose mount is served, running or stopped, has its rows gone over once and its plan woken:
        // the list holds for what was made before it changed too.
        if let Some(parts) = self.read_published_folder().parts {
            if let Err(error) = crate::sync_tasks::access_mode_change::apply_ignore_list_change(&parts.mount, &parts.sync_plan_wake).await {
                tracing::warn!("the changed ignore list was not applied to what the folder holds: {error}");
            }
        }
        Ok(())
    }
}
