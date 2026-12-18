//! The steps of the sync plan that run now: one per item.
//!
//! **State owned:** which items have a step running, of which class, how far a content
//! got, whether its commit has begun, and the handle each step's task is aborted by. Written by the plan's task alone
//! ([`RunningSteps::begin`] before a step's task is spawned, [`RunningSteps::end`] when it
//! was settled) and by the upload's progress; read by the plan's input, by the mount (a
//! made file does not take over the binding of a file whose removal is being sent; the
//! sync mark) and by the bus. Nothing of it is stored: after a crash no step runs, and
//! the replay rests on the step memory and on what a step finds in the cloud. It is here,
//! below the mount, because the mount reads it and must not know the
//! task.
//!
//! A step is of every row it carries the versions of: a directory's removal of the rows
//! below it too, a merge of both rows. Each of them has a running step.
//!
//! **Answers for:** the plan's `items_with_running_step` (one step per item at a time:
//! `docs/design/sync.md` §8.3); `Transfers.Uploads`; the stop of a folder's sync, and the
//! downloads the plan gives up when a pin is taken off.
//!
//! **A download step is not aborted: it is withdrawn.** Its download may run for a
//! program too, and its landing is a job of the write-operation thread, so the plan does
//! not end its task: it says why it gives the step up
//! ([`withdraw_downloads`](RunningSteps::withdraw_downloads), [`WithdrawalCause`]) on a
//! channel the step's download watches (`ItemDownloader::download_and_land`). The
//! download gives the plan's asking up there, or finds its landing begun; either way
//! the step ends with an outcome and is settled as any step is. Nothing here knows
//! where a download is: the downloader decides, under its own lock.
//!
//! **Tested without the rest:**
// test: every_row_a_step_carries_has_a_running_step_until_it_ends
// test: a_step_is_not_begun_for_an_item_that_has_one
// test: progress_told_for_an_item_with_no_running_step_is_dropped
// test: the_requests_are_aborted_at_a_stop_and_the_steps_towards_the_folder_are_left_running
// test: a_step_whose_commit_has_begun_is_left_to_a_stop_and_settled
// test: a_stop_aborts_a_request_in_flight_of_every_class_but_the_one_towards_the_folder_and_the_download
// test: the_downloads_of_the_items_named_are_withdrawn_once_and_every_other_step_is_left
// test: the_directories_the_running_steps_send_into_are_listed_once_each

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};

use k1drive_tree::{LocalItemId, CloudItemReference};
use tokio::sync::watch;
use tokio::task::AbortHandle;

/// What kind of step it is: what bounds how many run at once, and what a stop does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StepClass {
    /// Towards the cloud, sending a file's content: in the pool's upload slots. Held by
    /// what holds all sending.
    Content,
    /// Towards the cloud, anything else: one at a time. Held by what holds all sending.
    Metadata,
    /// The download of a pinned file: in the pool's download slots, held by the pause and
    /// the sign-out. Its landing is a job of the write-operation thread. Withdrawn, never
    /// aborted ([`RunningSteps::withdraw_downloads`]).
    Download,
    /// Towards the folder, but a download: each one job of the write-operation thread,
    /// which runs one job at a time; no limit of its own, never held.
    Folder,
    /// Of the rows, the hash of a local content (`RowStep::HashLocalContent`): a blocking
    /// thread and a buffer each, bound by the disk; a few at once, never held.
    Hash,
    /// Of the rows alone: at once.
    Row,
}

/// A step that runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningStep {
    /// The step's number, given by [`RunningSteps::begin`] (what a caller puts here is
    /// replaced): no other step begun while the daemon runs has it. A content step's is its
    /// upload's id in `Transfers.Uploads`.
    pub(crate) id: u64,
    pub(crate) class: StepClass,
    /// The item the step is of (`SyncStep::local_item_id`).
    pub(crate) item: LocalItemId,
    /// Every other row the step carries the versions of.
    pub(crate) other_items: Vec<LocalItemId>,
    /// The directory of the cloud a `MakeDirectory`, `SendNewFile` or `SendMove` sends
    /// into: the plan is told the rows of these (`destinations_of_running_steps`).
    pub(crate) destination: Option<CloudItemReference>,
    pub(crate) sent: u64,
    pub(crate) total: u64,
}

/// Why the plan gives up the download of a step, told to the step's download
/// ([`RunningSteps::withdraw_downloads`]): what decides whether the unfinished file it
/// leaves is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WithdrawalCause {
    /// No pin holds for the file any more: nothing of its download is kept.
    PinTakenOff,
    /// The folder's sync stops — a pause, a sign-out, a stop —: the pin still holds, and
    /// the unfinished file is kept, to be gone on from.
    SyncStopped,
}

/// How far a running step got, for what a stop does to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepPhase {
    /// Its request is in flight — or its hash: nothing of the step is written yet. A stop
    /// aborts its task, unless it is a step towards the folder or a download, which is
    /// withdrawn.
    RequestInFlight,
    /// Its commit has begun (`RunningSteps::begin_commit`): a job of the store's thread
    /// that an abort of the task would neither stop nor hear the answer of. A stop leaves
    /// the step running, and the plan's loop settles it.
    CommitBegun,
}

/// Whether a stop aborts the task of a step of `class` that is in `phase`. Pure. Never a
/// step towards the folder: it is between a disk change and its commit. Never a
/// download: it is withdrawn ([`RunningSteps::withdraw_downloads`]), and settled. Never
/// one whose commit has begun.
pub(crate) fn decide_is_aborted_at_stop(class: StepClass, phase: StepPhase) -> bool {
    !matches!(class, StepClass::Folder | StepClass::Download) && phase == StepPhase::RequestInFlight
}

struct Running {
    step: RunningStep,
    abort: Option<AbortHandle>,
    phase: StepPhase,
    /// Why the plan gave the step's download up, once it did; `None` before. Watched by
    /// that download ([`RunningSteps::watch_withdrawal`]).
    withdrawal: watch::Sender<Option<WithdrawalCause>>,
}

impl RunningStep {
    /// Every row the step carries the versions of, its own item first.
    fn list_rows(&self) -> impl Iterator<Item = LocalItemId> + '_ {
        std::iter::once(self.item).chain(self.other_items.iter().copied())
    }
}

/// The running steps of one folder.
pub(crate) struct RunningSteps {
    steps: std::sync::Mutex<Steps>,
}

/// The steps by the item each is of, and for every row a step carries, the item of its
/// step.
#[derive(Default)]
struct Steps {
    by_item: BTreeMap<LocalItemId, Running>,
    step_items_by_row: BTreeMap<LocalItemId, LocalItemId>,
}

/// The number the next step begun is given, in any folder and any run of its sync: a window
/// that heard an upload end never takes another upload for it.
static NEXT_STEP_NUMBER: AtomicU64 = AtomicU64::new(0);

impl Steps {
    /// Takes the step of `item` out, with every row it carries.
    fn remove(&mut self, item: LocalItemId) -> Option<Running> {
        let running = self.by_item.remove(&item)?;
        for row in running.step.list_rows() {
            self.step_items_by_row.remove(&row);
        }
        Some(running)
    }
}

impl RunningSteps {
    /// No step runs. Made by the folder's start and given to the mount's setup and to the
    /// plan's task.
    pub fn new() -> Self {
        RunningSteps { steps: std::sync::Mutex::default() }
    }

    /// `step` runs from now on, under a number of its own; `false`, and nothing begun, when
    /// one of its rows has a running step already. Called by the plan's task before it
    /// spawns the step's task.
    pub(crate) fn begin(&self, mut step: RunningStep) -> bool {
        let mut steps = crate::panic::lock(&self.steps);
        if step.list_rows().any(|row| steps.step_items_by_row.contains_key(&row)) {
            return false;
        }
        step.id = NEXT_STEP_NUMBER.fetch_add(1, Ordering::Relaxed);
        for row in step.list_rows() {
            steps.step_items_by_row.insert(row, step.item);
        }
        steps.by_item.insert(step.item, Running { step, abort: None, phase: StepPhase::RequestInFlight, withdrawal: watch::Sender::new(None) });
        true
    }

    /// What the download of the step of `item` watches for the plan giving it up
    /// ([`withdraw_downloads`](Self::withdraw_downloads)): `None` when no step of `item`
    /// runs. A cause told before this is asked is seen at once. Called by the downloader
    /// when the plan's step asks for its download (`ItemDownloader::download_and_land`).
    pub(crate) fn watch_withdrawal(&self, item: LocalItemId) -> Option<watch::Receiver<Option<WithdrawalCause>>> {
        crate::panic::lock(&self.steps).by_item.get(&item).map(|running| running.withdrawal.subscribe())
    }

    /// The task of the step of `item` is aborted by `abort`. Called by the plan's task
    /// right after the spawn.
    pub(crate) fn keep_abort_handle(&self, item: LocalItemId, abort: AbortHandle) {
        if let Some(running) = crate::panic::lock(&self.steps).by_item.get_mut(&item) {
            running.abort = Some(abort);
        }
    }

    /// The step of `item` was settled: none of its rows has a running step any more. The
    /// step that ran, `None` when none did.
    pub(crate) fn end(&self, item: LocalItemId) -> Option<RunningStep> {
        crate::panic::lock(&self.steps).remove(item).map(|running| running.step)
    }

    /// Every row a step runs for: the plan's `items_with_running_step`.
    pub(crate) fn list_items(&self) -> BTreeSet<LocalItemId> {
        crate::panic::lock(&self.steps).step_items_by_row.keys().copied().collect()
    }

    /// Whether a step runs for `item`. Called by the mount's `make` and its sync mark.
    pub(crate) fn has_running_step(&self, item: LocalItemId) -> bool {
        crate::panic::lock(&self.steps).step_items_by_row.contains_key(&item)
    }

    /// The directories the running steps send into: for the plan's input.
    pub(crate) fn list_destinations(&self) -> Vec<CloudItemReference> {
        let mut destinations = Vec::new();
        for running in crate::panic::lock(&self.steps).by_item.values() {
            if let Some(destination) = running.step.destination.as_ref().filter(|destination| !destinations.contains(*destination)) {
                destinations.push(destination.clone());
            }
        }
        destinations
    }

    /// Every running step. Called for the choice of what to start, for the queue's
    /// entries and for `Transfers.Uploads`.
    pub(crate) fn list_steps(&self) -> Vec<RunningStep> {
        crate::panic::lock(&self.steps).by_item.values().map(|running| running.step.clone()).collect()
    }

    /// The upload or download of `item` got as far as `sent` of `total`. Called by the
    /// upload's progress and the download's.
    pub(crate) fn tell_progress(&self, item: LocalItemId, sent: u64, total: u64) {
        if let Some(running) = crate::panic::lock(&self.steps).by_item.get_mut(&item) {
            (running.step.sent, running.step.total) = (sent, total);
        }
    }

    /// The step of `item` begins its commit: from here on a stop leaves it alone
    /// (`StepPhase::CommitBegun`). `false` when the step runs no more — a stop aborted it
    /// between its request and this call: the caller writes nothing and returns. Called
    /// by the runners of the steps towards the cloud and of the rows, right before the job
    /// of the store's thread that commits; a step towards the folder need not say it, nor
    /// a download, which is never aborted: whether its landing has begun is its
    /// download's (`ItemDownloadStates::begin_landing`).
    pub(crate) fn begin_commit(&self, item: LocalItemId) -> bool {
        match crate::panic::lock(&self.steps).by_item.get_mut(&item) {
            Some(running) => {
                running.phase = StepPhase::CommitBegun;
                true
            }
            None => false,
        }
    }

    /// Aborts the task of every step a stop may abort ([`decide_is_aborted_at_stop`]):
    /// one towards the network or of the rows whose request — or hash — is in flight.
    /// Their requests are dropped, and what the step memory holds lets the next run go
    /// on or adopt; their rows have no running step afterwards. Every download is
    /// withdrawn instead ([`withdraw_downloads`](Self::withdraw_downloads),
    /// `WithdrawalCause::SyncStopped`). The items of the steps aborted, in their order. A
    /// step towards the folder, a download, and one whose commit has begun, is left
    /// running: the loop settles it
    /// ([`count_steps_to_settle`](Self::count_steps_to_settle)). Called by the plan's
    /// loop when its stop comes.
    pub(crate) fn abort_requests(&self) -> Vec<LocalItemId> {
        let aborted: Vec<Running> = {
            let mut steps = crate::panic::lock(&self.steps);
            withdraw(steps.by_item.values(), |_| true, WithdrawalCause::SyncStopped);
            let items: Vec<LocalItemId> = steps.by_item.values().filter(|running| decide_is_aborted_at_stop(running.step.class, running.phase)).map(|running| running.step.item).collect();
            items.into_iter().filter_map(|item| steps.remove(item)).collect()
        };
        let items = aborted.iter().map(|running| running.step.item).collect();
        for abort in aborted.into_iter().filter_map(|running| running.abort) {
            abort.abort();
        }
        items
    }

    /// The plan gives up the download of each of `items` that runs as a step, for
    /// `cause`: told to the step's download, which gives the plan's asking up, or goes on
    /// to the landing it has begun (`ItemDownloader::download_and_land`). The step runs
    /// on until it is settled with what its download answers. A download told once is not
    /// told again: the items it was told to now, in their order. Called by the plan's
    /// loop for the files no pin holds any more (`WithdrawalCause::PinTakenOff`); the stop
    /// withdraws every download by the same rule in
    /// [`abort_requests`](Self::abort_requests).
    pub(crate) fn withdraw_downloads(&self, items: &BTreeSet<LocalItemId>, cause: WithdrawalCause) -> Vec<LocalItemId> {
        withdraw(crate::panic::lock(&self.steps).by_item.values(), |item| items.contains(&item), cause)
    }

    /// How many running steps a stop does not abort: those towards the folder, the
    /// downloads, and those whose commit has begun. What the plan's loop goes on settling
    /// before it returns at a stop.
    pub(crate) fn count_steps_to_settle(&self) -> usize {
        crate::panic::lock(&self.steps).by_item.values().filter(|running| !decide_is_aborted_at_stop(running.step.class, running.phase)).count()
    }
}

/// Tells `cause` to the download of every running download step whose item `is_named`,
/// unless one was told already; the items told, in their order.
fn withdraw<'a>(running: impl Iterator<Item = &'a Running>, is_named: impl Fn(LocalItemId) -> bool, cause: WithdrawalCause) -> Vec<LocalItemId> {
    running
        .filter(|running| running.step.class == StepClass::Download && is_named(running.step.item))
        .filter(|running| {
            running.withdrawal.send_if_modified(|told| {
                let is_first = told.is_none();
                *told = told.or(Some(cause));
                is_first
            })
        })
        .map(|running| running.step.item)
        .collect()
}

#[cfg(test)]
mod tests;
