//! The task that runs a listing cycle into the rows on a schedule, on a refresh and when
//! the push channel says so (`docs/design/sync.md` §5.2).
//!
//! **State owned:** the task, its handle's signals, and the live task beside it. Stopped
//! by its owner alone ([`ListingPoller::stop`]); anyone with a [`ListingPollHandle`] may
//! ask for a cycle.
//!
//! **Answers for:** when a cycle runs: at once at its start, every interval, on the retry
//! schedule after a failure, on a refresh, and while the account's work runs
//! (`conditions::running`). How long it waits is decided in `poll_wait`, from typed cases.
//! While the account's work is stopped the poller wakes by the clock (a timed pause), at
//! its interval and on a refresh, and by nothing else: whoever ends a pause or a hold asks
//! for a cycle (`account_folder/sync_settings/pause.rs`, `show_pause`), or the first cycle after it comes
//! up to an interval late.
//! A refresh given while a cycle runs is kept, and several are one: one more cycle runs
//! after the one under way. It holds no cycle back for a read-only folder with unsent
//! changes.
//!
//! **The shared folders' cycles** (`docs/design/shared-folders.md` §3.4) run after the account's,
//! one at a time, each when its timer says (`shared_folder_timers`): the shared folders are read
//! from the rows after every account's cycle that ended, and while the last one failed none runs —
//! the account's cycle checks whose drive the token reaches. A refresh, and the task's start,
//! make every one due and ask every access again (`SharedFolderStates::ask_access_again`); a
//! shared folder's own time wakes the task for the shared folders alone. When the rows cannot be
//! read, they are read again on the retry schedule. The states of the shared folders the rows do
//! not have are forgotten (`SharedFolderStates::keep_only`).
//!
//! **Tested without the rest**, over a real cycle, the fixture's store and the fake
//! OneDrive, on the real clock with short waits (a request to the fake is real I/O):
// test: a_cycle_runs_at_once_and_then_every_interval
// test: a_refresh_runs_a_cycle_now
// test: a_refresh_given_while_a_cycle_runs_runs_another_after_it
// test: a_failed_cycle_is_tried_again_on_the_retry_schedule
// test: a_full_refresh_asks_the_store_for_a_full_listing_before_the_cycle
// test: a_stop_cancels_the_cycle_between_two_requests_and_waits_for_the_page_being_written
// test: no_cycle_runs_while_the_accounts_work_is_stopped
// test: a_handle_with_no_poller_counts_the_cycles_it_is_asked_for
// test: the_shared_folders_are_listed_after_the_accounts_cycle_and_again_when_due
// test: a_folder_whose_shortcut_is_gone_is_listed_at_once_in_the_shared_folder_it_is_in
// test: a_listing_that_failed_between_two_pages_holds_no_other_back_and_goes_on_from_its_next_page
// test: a_folder_no_longer_shared_while_it_was_listed_is_given_up
// test: a_folder_whose_changes_were_not_listed_once_holds_no_other_back
// test: a_directory_moved_between_two_shared_folders_is_listed_in_the_other_at_once
// test: shared_folders_whose_rows_cannot_be_read_wait_for_the_retry_schedule

use crate::cloud_service::ForService;
use std::time::Duration;
use std::sync::Arc;

use k1drive_proxy::proxy_setting::ProxySetting;
use tokio::sync::{watch, Notify};
use tokio_util::sync::CancellationToken;

use crate::status::sync_trouble::CycleError;
use super::listing_cycle::ListingCycle;
use super::live::{Live, LiveContext};
use crate::conditions::running::Running;
use crate::status::snapshot::LiveChanges;

/// How long the poller waits after a cycle and through a pause.
mod poll_wait;
/// When each shared folder's listing is due.
mod shared_folder_timers;

use k1drive_tree::{CloudFileSystem, CloudFileSystems};
use poll_wait::{decide_cycle_wait, decide_live_timing, decide_pause_wait, LastCycle, PushChannelState, PauseWait, SharedFolderCycleEnd};
use shared_folder_timers::{SharedFolderTimers, SharedFoldersSeen};
use crate::sync_parts::shared_folder_states::SharedFolderTrouble;

/// What may be asked of a running poller by whoever does not own it. Asking a stopped
/// poller does nothing.
#[derive(Clone)]
pub(crate) struct ListingPollHandle {
    refresh: Arc<tokio::sync::Notify>,
    cancel: CancellationToken,
    live: Option<Arc<tokio::sync::Notify>>,
    /// How many cycles this handle was asked for, in a handle made by
    /// [`for_tests`](Self::for_tests): raised by [`refresh`](Self::refresh) and
    /// [`refresh_after_full_listing_request`](Self::refresh_after_full_listing_request)
    /// before they wake the poller. `None` in every handle a poller gave.
    #[cfg(test)]
    asked_cycle_count: Option<Arc<std::sync::atomic::AtomicUsize>>,
}

impl ListingPollHandle {
    /// A handle with no poller and no cycle behind it, and the count of the cycles it was
    /// asked for: what the tests of the plan's task and of the folder's start give in
    /// place of a poller.
    #[cfg(test)]
    pub(crate) fn for_tests() -> (Self, Arc<std::sync::atomic::AtomicUsize>) {
        let asked_cycle_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let handle = ListingPollHandle { refresh: Arc::new(tokio::sync::Notify::new()), cancel: CancellationToken::new(), live: None, asked_cycle_count: Some(Arc::clone(&asked_cycle_count)) };
        (handle, asked_cycle_count)
    }

    /// A cycle now: the changes since the change cursor. Called by the plan's task after a
    /// refusal that asks for a cycle, by `Refresh()`, by the sign-in, and when Microsoft
    /// stops answering the account's requests (`SendingHolds::follow_reachability`): the
    /// listing is then what asks again, on the retry schedule. In a test build
    /// it first raises `asked_cycle_count` where the handle has one: the count of a
    /// handle made by `for_tests` is of these calls.
    pub fn refresh(&self) {
        #[cfg(test)]
        if let Some(asked_cycle_count) = &self.asked_cycle_count {
            asked_cycle_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        self.refresh.notify_one();
    }

    /// A cycle now, after the store was asked for a full listing by the caller
    /// (`ItemStore::request_full_listing`): the cycle begins it by the store's request,
    /// the handle only wakes. Counted in `asked_cycle_count` as [`refresh`](Self::refresh)
    /// is.
    pub(crate) fn refresh_after_full_listing_request(&self) {
        self.refresh();
    }

    /// The push channel is to be looked at again: the network is back.
    pub(crate) fn wake_live(&self) {
        if let Some(live) = &self.live {
            live.notify_one();
        }
    }
}

/// The poller of one folder's listing.
pub(crate) struct ListingPoller {
    handle: ListingPollHandle,
    /// `None` once it has been waited for.
    task: Option<tokio::task::JoinHandle<()>>,
    cycle: Arc<ListingCycle>,
    live: Option<Live>,
}

impl ListingPoller {
    /// Starts the task: a first cycle at once. Called by the folder's start, before the
    /// plan's task.
    /// `proxy`: the proxy the drive goes through, for the live task.
    pub fn start(cycle: Arc<ListingCycle>, schedule: Schedule, running: Arc<Running>, proxy: watch::Receiver<ProxySetting>) -> Self {
        let refresh = Arc::new(Notify::new());
        let cancel = CancellationToken::new();
        // Whether the push channel is up: the live task says, the poller's task reads.
        let up = Arc::new(watch::channel(false).0);
        let live = decide_live_timing(schedule.live.as_ref(), cycle.drive().capabilities().push_channel).map(|timing| {
            let context = LiveContext { drive: Arc::clone(cycle.drive()), proxy, running: Arc::clone(&running), state: cycle.state().clone(), refresh: Arc::clone(&refresh), up: Arc::clone(&up) };
            Live::start(context, timing, cancel.clone())
        });
        let task = crate::task_start::task(run_cycles(Arc::clone(&cycle), schedule, running, Arc::clone(&refresh), cancel.clone(), up.subscribe()));
        let handle = ListingPollHandle {
            refresh,
            cancel,
            live: live.as_ref().map(Live::waker),
            #[cfg(test)]
            asked_cycle_count: None,
        };
        ListingPoller { handle, task: Some(task), cycle, live }
    }

    /// What others ask the poller through.
    pub(crate) fn handle(&self) -> ListingPollHandle {
        self.handle.clone()
    }

    /// Stops the poller and waits for it: a cycle is cancelled between two requests; the
    /// page being written is written whole. Called first in the stop of a folder's sync.
    pub(crate) async fn stop(mut self) {
        self.handle.cancel.cancel();
        if let Some(task) = self.task.take() {
            if let Err(error) = task.await {
                tracing::warn!("the task of the listing's poller failed: {error}");
            }
        }
        if let Some(mut live) = self.live.take() {
            live.join().await;
        }
        self.cycle.state().set_live_changes(LiveChanges::Off);
    }
}

impl Drop for ListingPoller {
    /// A poller dropped without [`stop`](ListingPoller::stop) still ends: it is told to
    /// stop, and nobody waits for it.
    fn drop(&mut self) {
        self.handle.cancel.cancel();
    }
}

/// What the next round of the poller's task runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Round {
    /// The account's cycle, then the shared folders that are due.
    Account,
    /// The account's cycle, then every shared folder, each access read again: a refresh, the
    /// task's start.
    Refresh,
    /// The shared folders that are due alone.
    SharedFolders,
}

/// The poller's task: a cycle at once, then when the next is due
/// ([`decide_cycle_wait`]) or at once on a refresh, each followed by the shared folders' cycles
/// that are due ([`run_shared_folder_cycles`]); the shared folders alone when one is due first; none
/// while the account's work is stopped, which is looked at again when a timed pause ends
/// ([`decide_pause_wait`]), after the interval and on a refresh.
async fn run_cycles(cycle: Arc<ListingCycle>, schedule: Schedule, running: Arc<Running>, refresh: Arc<Notify>, cancel: CancellationToken, mut up: watch::Receiver<bool>) {
    let mut failure_count = 0usize;
    // False once the sender is gone: `changed` would then answer at once, for good.
    let mut is_up_open = true;
    let mut timers = SharedFolderTimers::default();
    let mut round = Round::Refresh;
    let mut last_cycle = LastCycle::Ended;
    let mut cycle_ended_at = tokio::time::Instant::now();
    loop {
        // Paused, or held: the cloud is not asked until that ends or a refresh nudges.
        if let Some(stop) = running.stop() {
            let clock = running.clock();
            let pause_wait = decide_pause_wait(stop, clock.now());
            let pause_ended = async {
                match pause_wait {
                    PauseWait::UntilClock(at) => clock.sleep_until(at).await,
                    PauseWait::NotByClock => std::future::pending().await,
                }
            };
            tokio::select! {
                () = pause_ended => round = round.max_with(Round::Account),
                () = tokio::time::sleep(schedule.interval) => round = round.max_with(Round::Account),
                () = refresh.notified() => round = Round::Refresh,
                () = cancel.cancelled() => return,
            }
            continue;
        }
        if round != Round::SharedFolders {
            last_cycle = match cycle.run(&cancel).await {
                Ok(_) => {
                    failure_count = 0;
                    LastCycle::Ended
                }
                Err(CycleError::Cancelled) => return,
                Err(error) => {
                    tracing::warn!("the listing of the cloud failed: {}", error.said(cycle.state().get().service));
                    failure_count += 1;
                    LastCycle::Failed { failures_before: failure_count - 1 }
                }
            };
            // Counted from the end of the cycle: a channel that goes down makes the next cycle
            // due at most `interval` after it, and one that comes up puts it off.
            cycle_ended_at = tokio::time::Instant::now();
        }
        if last_cycle == LastCycle::Ended && run_shared_folder_cycles(&cycle, &schedule, &mut timers, round == Round::Refresh, &cancel).await.is_err() {
            return;
        }
        loop {
            let channel = if *up.borrow_and_update() { PushChannelState::Up } else { PushChannelState::Down };
            let wait = decide_cycle_wait(&schedule, last_cycle, channel);
            let shared_folder_due = timers.find_next_due().filter(|_| last_cycle == LastCycle::Ended);
            let shared_folder_due = async {
                match shared_folder_due {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = tokio::time::sleep_until(cycle_ended_at + wait) => {
                    round = Round::Account;
                    break;
                }
                () = shared_folder_due => {
                    round = Round::SharedFolders;
                    break;
                }
                () = refresh.notified() => {
                    round = Round::Refresh;
                    break;
                }
                () = cancel.cancelled() => return,
                changed = up.changed(), if is_up_open => is_up_open = changed.is_ok(),
            }
        }
    }
}

impl Round {
    /// The round that runs `other` too: a refresh is more than the account's cycle, which is
    /// more than the shared folders alone.
    fn max_with(self, other: Round) -> Round {
        match (self, other) {
            (Round::Refresh, _) | (_, Round::Refresh) => Round::Refresh,
            (Round::Account, _) | (_, Round::Account) => Round::Account,
            (Round::SharedFolders, Round::SharedFolders) => Round::SharedFolders,
        }
    }
}

/// The shared folders' cycles that are due ([`run_due_shared_folders`]), after an account's cycle that
/// ended or when one is due; with `is_refresh` every one is due, and every access is asked again.
/// Rows that cannot be read end the round like a cycle that failed: the next is on the retry
/// schedule, and what was due then is due still. `Err` when the poller was stopped.
async fn run_shared_folder_cycles(cycle: &ListingCycle, schedule: &Schedule, timers: &mut SharedFolderTimers, is_refresh: bool, cancel: &CancellationToken) -> Result<(), ()> {
    if is_refresh {
        cycle.shared_folder_states().ask_access_again();
        timers.refresh(tokio::time::Instant::now());
    }
    match run_due_shared_folders(cycle, schedule, timers, cancel).await {
        Ok(()) => timers.note_rows_read(),
        Err(CycleError::Cancelled) => return Err(()),
        Err(error) => {
            tracing::warn!("the folders shared with the account could not be read: {}", error.said(cycle.state().get().service));
            timers.note_rows_unread(schedule, tokio::time::Instant::now());
        }
    }
    Ok(())
}

/// The shared folders read from the rows and followed by `timers`, and the states of those the rows
/// do not have forgotten; then each one due listed once and its next cycle timed by how it ended.
/// The rows are read again after each cycle, which may have asked a full listing of another: that
/// one is listed in this round too; one that comes due by the clock meanwhile in the next. At the end the shared folders are published
/// (`ListingCycle::publish_shared_folders`). `Err` for rows that cannot be read and for a poller
/// that was stopped, never for a shared folder's cycle that failed.
async fn run_due_shared_folders(cycle: &ListingCycle, schedule: &Schedule, timers: &mut SharedFolderTimers, cancel: &CancellationToken) -> Result<(), CycleError> {
    let round_began_at = tokio::time::Instant::now();
    loop {
        let file_systems = follow_shared_folders(cycle, timers, round_began_at).await?;
        let Some(shared) = timers.find_due(round_began_at).and_then(|due| file_systems.find(due)) else { break };
        let end = match cycle.run_shared_folder(shared, cancel).await {
            Ok(_) => SharedFolderCycleEnd::Ended,
            Err(CycleError::Cancelled) => return Err(CycleError::Cancelled),
            Err(error) => describe_shared_folder_failure(cycle, shared, &error, timers.count_failures(shared.id)),
        };
        timers.note_end(shared.id, end, schedule, tokio::time::Instant::now());
    }
    cycle.publish_shared_folders().await;
    Ok(())
}

/// Reads the shared folders from the rows, gives `timers` what is seen of them at `now`, and has
/// the states of the others forgotten. Answers the file systems the rows have.
async fn follow_shared_folders(cycle: &ListingCycle, timers: &mut SharedFolderTimers, now: tokio::time::Instant) -> Result<CloudFileSystems, CycleError> {
    let (file_systems, asked) = cycle.store().read_items(|items| Ok((items.read_cloud_file_systems()?, items.list_full_listings_requested()?))).await?;
    let seen = SharedFoldersSeen {
        present: file_systems.list_shared_folders().map(|shared| shared.id).collect(),
        written: cycle.take_shortcuts_written().iter().filter_map(|folder| file_systems.find_of_folder(folder)).map(|shared| shared.id).collect(),
        full_listing_asked: asked.into_iter().collect(),
    };
    cycle.shared_folder_states().keep_only(&seen.present);
    timers.follow(&seen, now);
    Ok(file_systems)
}

/// How a cycle of `shared` that failed with `error` ended, after `failures_before` failures in
/// a row: a drive that lists no folder's changes, as its trouble says, or a failure.
fn describe_shared_folder_failure(cycle: &ListingCycle, shared: &CloudFileSystem, error: &CycleError, failures_before: usize) -> SharedFolderCycleEnd {
    tracing::info!("the listing of the shared folder {} failed: {}", shared.id, error.said(cycle.state().get().service));
    match cycle.shared_folder_states().find(shared.id).trouble {
        Some(SharedFolderTrouble::ChangesNotListed) => SharedFolderCycleEnd::ChangesNotListed,
        Some(SharedFolderTrouble::FolderRefused) | None => SharedFolderCycleEnd::Failed { failures_before },
    }
}

/// How often the poller runs a cycle, and how soon after a failure.
#[derive(Debug, Clone)]
pub(crate) struct Schedule {
    pub(crate) interval: Duration,
    /// The waits after the first, second, … failure in a row; after the last,
    /// the ordinary interval.
    pub(crate) retry: Vec<Duration>,
    /// The interval while the push channel is up (`live`): the poll is only the safety
    /// net for an event the cloud never sent.
    pub(crate) live_interval: Duration,
    /// The live task's waits; `None` runs none, and the poll alone brings changes (the tests
    /// that do not ask for it).
    pub(crate) live: Option<super::live::Timing>,
    /// How often each shared folder's listing runs: it has no push channel
    /// (`docs/design/shared-folders.md` §3.4).
    pub(crate) shared_folder_interval: Duration,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(60),
            retry: vec![Duration::from_secs(5), Duration::from_secs(15), Duration::from_secs(30)],
            live_interval: Duration::from_secs(300),
            live: Some(super::live::Timing::default()),
            shared_folder_interval: Duration::from_secs(300),
        }
    }
}

impl Schedule {
    /// The poll alone, every `interval`, with these retries: no live task.
    #[cfg(test)]
    pub(crate) fn polled(interval: Duration, retry: Vec<Duration>) -> Self {
        Self { interval, retry, live: None, ..Self::default() }
    }
}

#[cfg(test)]
mod tests;
