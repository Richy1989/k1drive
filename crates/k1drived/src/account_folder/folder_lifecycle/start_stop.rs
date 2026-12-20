//! An account's folder's sync started ([`FolderLifecycle::start_sync`]) and asked for a cycle
//! (`Refresh()`, the network back). How it starts and stops is `crate::sync_tasks`'.

use crate::cloud_service::ForService;
use std::sync::Arc;

use crate::account_folder::folder_lifecycle::folder::{Down, Is, Standing, Stopped, Sync, SyncChange, TakeDownTry, Why};
use crate::account_folder::folder_lifecycle::mode::decide_account_holds;
use crate::account_folder::sync_settings::pause::decide_paused_until;
use crate::account_folder::folder_lifecycle::take_down::decide_retry_wait;
use super::FolderLifecycle;
use crate::account_folder::SyncError;
use crate::config::DriveId;
use crate::status::folder_trouble::FolderTrouble;
use crate::listing::listing_poller::Schedule;
use crate::cloud_steps::content_upload::Limits;
use crate::sync_parts::lease::Lease;
use crate::sync_parts::sync_plan_wake::WakeCause;
use crate::sync_plan_task::plan_input::PlanSettings;
use crate::sync_tasks::start_order::{start_folder_sync, FolderStartInput, StandingSendingHolds, StartRefusal};

impl FolderLifecycle {
    /// Starts the sync of the folder that is up now; nothing for a folder that is not up. Inside a change of the
    /// folder's state, so that no Forget can come in between, and none runs: the change
    /// stopped it.
    ///
    /// The start itself is `sync_tasks::start_order::start_folder_sync`'s, stage by stage; what
    /// it answers is put into the state, from where only a change takes it out.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(in crate::account_folder) async fn start_sync(&self, stopped: &mut Stopped<'_>) {
        debug_assert!(stopped.folder().running().is_none(), "a sync runs inside a change");
        // The daemon's end reached the account: its folder's mount is stopped, or about to be, and nothing mounts it again.
        if self.daemon_end.is_cancelled() {
            return;
        }
        // What a start reads of the folder is what it is now.
        stopped.publish();
        let Some(up) = stopped.folder().up() else { return };
        let (root, source, tree_lock) = (up.record.root.clone(), up.record.kept.source.clone(), Arc::clone(&up.record.kept.tree_lock));
        let wanted = stopped.folder().wanted;
        let (Some(me), Some(crate::account_folder::Cloud { connection, paths }), Some(drives), Some(source)) = (self.me.upgrade(), self.wiring.cloud.clone(), self.drives().cloned(), source) else {
            let why = format!("{} shows {}, but no drive is configured; it is not synced", root.path.display(), self.service().name());
            return self.refuse_start(stopped, StartRefusal::Mount(why), &root);
        };
        // What stands of the account now: its sign-in and whether it may write, by the function the watcher of the
        // account sets them by afterwards; `config.toml` is read off the runtime.
        let snapshot = self.wiring.account.snapshot();
        let section = &self.wiring.account_section;
        let standing = section.read_write_standing().await;
        let account_holds = decide_account_holds(&snapshot, standing.as_ref());
        let standing_holds = StandingSendingHolds {
            paused_until: decide_paused_until(self.sync_settings.running().stop()),
            is_signed_out: account_holds.is_signed_out,
            writes_refusal: account_holds.writes_refusal,
        };
        let recorded_drive = section.read_drive();
        let drive_record = section.make_drive_record(recorded_drive.as_ref());
        let (clock, account) = (Arc::clone(&self.wiring.clock), Arc::clone(&self.wiring.account));
        // The parts the stopped sync kept, whole: the start has them, or gives them back.
        let kept = stopped.folder_mut().record_mut().and_then(|record| record.kept.parts.take());
        let is_mount_kept = kept.is_some();
        let input = FolderStartInput {
            root: root.clone(),
            tree_db: paths.tree_db,
            limits: Limits::of(drives.own().capabilities()),
            drives,
            reachability: Arc::clone(&self.reachability),
            proxy: connection.proxy_changes(),
            recorded_drive,
            // The drive the account's token was last seen to reach (`AccountSnapshot::live_drive`: read from the cloud at a sign-in), none before the first sign-in: what a start falls back to when neither the store nor `config.toml` names a drive (`decide_check_drive`).
            account_drive: DriveId::new(snapshot.live_drive.clone()),
            drive_record: Some(drive_record),
            neighbours: Some(self.neighbours()),
            source,
            report: self.report.clone(),
            pool: Arc::clone(&self.pool),
            split_download_share: Arc::clone(&self.parts),
            download_after: self.wiring.transfers.download_after,
            tree_lock,
            lease: Lease::on(&self.folder),
            ignore: Arc::clone(self.sync_settings.ignore_list()),
            state: self.state.clone(),
            quota: self.quota(),
            settings: PlanSettings::of(section.read_machine_name()),
            schedule: Schedule::default(),
            running: Arc::clone(self.sync_settings.running()),
            thumbnail_cache: paths.thumbnails,
            standing_holds,
            all_files_consent: snapshot.all_files_consent,
            clock: Arc::new(move || clock.now()),
            wanted,
            take_down_report: me.take_down_report(),
            unsent_count_report: Arc::new(move |unsent| account.tell_unsent_count(unsent)),
            kept,
            daemon_end: self.daemon_end.clone(),
        };
        // In a task of its own: a start is never cut between two of its stages.
        let start = async move {
            match start_folder_sync(input).await {
                Ok(started) => SyncChange::Started(Box::new(started)),
                Err(refused) => SyncChange::Refused(refused),
            }
        };
        let started = match self.sync_change.run(start, self.adopt_left_sync_change()).await {
            Some(SyncChange::Started(started)) => started,
            Some(SyncChange::Refused(refused)) => {
                if let Some(record) = stopped.folder_mut().record_mut() {
                    record.kept.parts = refused.kept;
                }
                return self.refuse_start(stopped, refused.refusal, &root);
            }
            // A stop answers no start; and a start that panicked answers nothing.
            Some(SyncChange::Stopped(_)) | None => {
                let why = "the start failed inside K1Drive".to_owned();
                return self.refuse_start(stopped, StartRefusal::Mount(why), &root);
            }
        };
        let mount = Arc::clone(&started.mount);
        // The pause as it is now, set again: one that began or ended while the start ran reached no sync.
        started.tasks.sending_holds().set_paused(decide_paused_until(self.sync_settings.running().stop()));
        match stopped.folder_mut().sync_mut() {
            Some(sync) => *sync = Sync::Running(started),
            // Nothing is up to run it: the start's caller looked a moment ago, under this lock.
            None => return,
        }
        // The readers reach the sync from here on.
        stopped.publish();
        if !is_mount_kept {
            // The mount came with this start: the folder's space is measured in the directory under it (the start
            // pointed the walk there), and a file manager that showed the folder reads it again, in either access mode.
            self.report.space.kick();
            stopped.read_again();
        }
        crate::account_folder::file_calls::pins::show_pins(&mount, &self.state).await;
        // `Paused` as the account has it, and a timer for a pause that ends.
        self.sync_settings.show_pause();
    }

    /// A start of the folder at `root` was refused: why its sync does not run, written into the state
    /// ([`decide_refused_sync`]) and published as blocking trouble. The try the start was made as is over.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(in crate::account_folder) fn refuse_start(&self, stopped: &mut Stopped<'_>, refusal: StartRefusal, root: &crate::folder::root::SyncRoot) {
        let now = self.wiring.clock.now();
        if let Some(up) = stopped.folder_mut().up_mut() {
            let why = decide_refused_sync(&up.sync, up.take_down_try.take(), &refusal, &root.path, now);
            if let Why::CannotStart(said) | Why::DriveNotKnown(said) = &why {
                tracing::error!("{}", said.said(self.service()));
            }
            up.sync = Sync::Stopped(why);
        }
        stopped.publish();
    }

    /// The activity log's clone of the store goes, once no write holds it, and so does
    /// the walker measuring the folder — a kick starts
    /// it again. Only where no sync can start meanwhile: inside a change of the folder's
    /// state.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(in crate::account_folder) async fn let_go_of_activity(&self) {
        self.report.space.stop();
        let report = self.report.clone();
        if let Err(e) = crate::task_start::blocking(move || report.activity.detach()).await {
            tracing::warn!("the task letting go of the activity failed: {e}");
        }
    }

    /// `Refresh()`: a cycle now.
    ///
    /// A folder whose sync is not running — it could not start: its tree
    /// store could not be opened, or it could not be mounted — has it started again here,
    /// the way every start is made, inside a change of the folder's state. `Ok` means a
    /// sync runs; when it still cannot, the refusal says why.
    ///
    /// A folder that is down because a bring-up failed is brought up here: this is the way
    /// back that does not wait for the next start. When that fails too, and for a folder
    /// that only waits, the refusal is `NotUp`, with why.
    // test: a_refresh_waiting_for_the_folders_lock_keeps_no_clone_of_the_store
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn refresh(&self) -> Result<(), SyncError> {
        // The published folder is read and let go of before anything is waited for: it holds the
        // store, which a take-down holding the folder's lock waits for every clone of to go.
        let is_down = {
            let published = self.published_folder();
            if published.down.is_none() {
                published.require_record()?;
            }
            published.down.is_some()
        };
        if !is_down {
            // A sync that runs is asked, and nothing is stopped for it: every next try is due, the quota is read, and a cycle now.
            // The quota is read by the plan's task alone, for the refresh it is woken with (`SyncTasks::refresh`): one read.
            let is_asked = {
                let folder = self.folder.read().await;
                folder.running().map(|started| started.tasks.refresh()).is_some()
            };
            if is_asked {
                return Ok(());
            }
        }
        {
            let mut stopped = self.change().await;
            // The user's try of a folder a fault took down: a try like the owner's own, but for the count.
            let now = self.wiring.clock.now();
            if let Some(up) = stopped.folder_mut().up_mut() {
                if let Sync::Stopped(Why::TakenDown { attempt, .. }) = &up.sync {
                    up.take_down_try = Some(TakeDownTry { attempt: *attempt, started_at: now });
                }
            }
            let refreshed = self.refresh_in(&mut stopped).await;
            if refreshed.is_err() {
                // A refusal leaves the folder as it was, its sync included.
                self.start_again(&mut stopped).await;
            }
            refreshed?;
        }
        // The sync this refresh started read the quota before its first plan: nothing is read again.
        let published = self.published_folder();
        if published.running().is_some() {
            return Ok(());
        }
        Err(published.refuse_without_sync(self.service()))
    }

    /// [`refresh`](Self::refresh), inside its change: the folder looked at again (a Forget
    /// may have come first), brought up if it is down for a failure, and its sync started.
    async fn refresh_in(&self, stopped: &mut Stopped<'_>) -> Result<(), SyncError> {
        if matches!(stopped.folder().standing, Standing::HeldBack(_)) {
            return Err(SyncError::NoRoot);
        }
        let retry = match &stopped.folder().is {
            Is::Absent => return Err(SyncError::NoRoot),
            Is::Down(_, Down::Failed { .. }) => true,
            Is::Down(..) | Is::Up(_) => false,
        };
        if retry {
            self.bring_up(stopped).await;
        }
        match &stopped.folder().is {
            Is::Absent => return Err(SyncError::NoRoot),
            Is::Down(record, down) => {
                let why = down.waits_for().map(str::to_owned).or_else(|| down.trouble(&record.root).map(|t| t.said(self.service()).to_string())).unwrap_or_default();
                return Err(if retry {
                    SyncError::FolderDown(format!("bringing it up was tried just now and failed: {why}"))
                } else {
                    SyncError::FolderDown(why)
                });
            }
            Is::Up(_) => {}
        }
        // A bring-up has started it already.
        if stopped.folder().running().is_none() {
            self.start_sync(stopped).await;
        }
        Ok(())
    }

    /// A cycle now, if the folder is syncing (the network came back); the plan's
    /// task is woken too.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) fn refresh_now(&self) {
        if self.nudge() {
            if let Some(parts) = self.published_folder().parts {
                parts.sync_plan_wake.wake(WakeCause::SendingHoldChanged);
            }
        }
    }

    /// [`refresh_now`](Self::refresh_now); whether a sync was running to
    /// nudge.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(in crate::account_folder) fn nudge(&self) -> bool {
        match self.published_folder().poll {
            Some(poll) => {
                // The push channel too: tried again at once when the network came back.
                poll.wake_live();
                poll.refresh();
                true
            }
            None => false,
        }
    }
}

/// Why the sync of the folder at `folder` does not run after a start that was refused with
/// `refusal` at `now`, by what its sync was before the start (`before`) and the try the start
/// was made as (`take_down_try`). Pure.
///
/// - A folder a fault took down stays `Why::TakenDown`, with its cause, whatever the refusal:
///   `Why::CannotStart` is tried again by nothing. The owner's own try (its attempt is one more
///   than the starts tried before) is counted, and the next is due after the wait of that
///   count; the user's try (`Refresh()`: the attempt as it was) changes neither the count nor
///   the time of the next try.
/// - `StartRefusal::DriveNotKnown` is `Why::DriveNotKnown`, which the watcher of the account
///   starts again.
/// - Any other refusal is `Why::CannotStart`, with the sentence.
// test: a_refused_try_after_a_take_down_keeps_the_cause_and_counts_the_try
// test: a_refused_refresh_of_a_taken_down_folder_leaves_its_count_and_its_next_try
// test: a_start_refused_for_no_drive_waits_for_the_account
fn decide_refused_sync(before: &Sync, take_down_try: Option<TakeDownTry>, refusal: &StartRefusal, folder: &std::path::Path, now: i64) -> Why {
    if let Sync::Stopped(Why::TakenDown { cause, attempt, next_try_at }) = before {
        return match take_down_try {
            Some(tried) if tried.attempt > *attempt => {
                let wait = decide_retry_wait(tried.attempt).as_secs() as i64;
                Why::TakenDown { cause: cause.clone(), attempt: tried.attempt, next_try_at: Some(now.saturating_add(wait)) }
            }
            _ => Why::TakenDown { cause: cause.clone(), attempt: *attempt, next_try_at: *next_try_at },
        };
    }
    match refusal {
        StartRefusal::DriveNotKnown => Why::DriveNotKnown(FolderTrouble::DriveNotKnown { path: folder.to_owned() }),
        StartRefusal::Store(why) => Why::CannotStart(FolderTrouble::StoreFailed { path: folder.to_owned(), detail: why.clone() }),
        StartRefusal::Mount(why) => Why::CannotStart(FolderTrouble::MountFailed { path: folder.to_owned(), detail: why.clone() }),
    }
}

#[cfg(test)]
mod tests;
