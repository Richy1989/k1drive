//! Queue totals: how much is left to download and to upload, how much of this
//! run is done, and about how long the rest takes — per account, each way. `Transfers`
//! publishes them as `DownloadLeftCount`, `DownloadLeftBytes`, `DownloadDoneBytes`,
//! `DownloadTimeLeft`, and the same four for uploads.
//!
//! - **Left.** Uploads, in changes: the unsent changes not uploaded yet (`PendingCount`,
//!   `PendingBytes`; a move, a delete or a new folder is a change of no bytes), less the bytes
//!   already sent of the uploads under way. Downloads, in files: the pinned files whose
//!   content is not on this computer yet, as the store had them at the last plan
//!   (`TransferStatus::pinned_files_to_download`: known from the moment a directory is
//!   pinned, and fewer only as files land), and each other file that is downloaded now
//!   (`Transfers`: files being read, opened for writing, `Hydrate`), once however many
//!   downloads it has; less the bytes already received of the downloads of pinned files
//!   under way. No other file is queued ahead: it counts only while its download runs. A
//!   download is under way from its slot of the pool to its landing (`Transfers`): one
//!   whose bytes are all here and whose file is not in place yet is still a file left, with
//!   no byte left.
//!   What is kept back — blocked, waiting for space while the cloud is full, too big for
//!   the space left — is not left: the Not Uploaded page counts it.
//! - **Done.** The bytes moved that way (the transfer pool's count) since nothing was last
//!   left that way, or since the daemon started; 0 while nothing is left.
//! - **Time left.** The bytes left over the pool's average speed (`pool::AVERAGE_SPAN`); none
//!   while nothing has moved that way for `pool::STILL_AFTER` (the average is 0 then), while
//!   The cloud's `Retry-After` runs, and — for uploads — while syncing is paused or held back.
//!
//! [`run`] counts them into the published state at most once a
//! [`PUBLISH_EVERY`](k1drive_cloud::transfer_pool::PUBLISH_EVERY), as the pool publishes its
//! speeds, in the task a [`TotalsTask`] holds for as long as it lives.

use std::collections::{BTreeMap, BTreeSet};

use k1drive_tree::{LocalItemId, PinnedFilesToDownload};

use super::transfers::{Transfer, Transfers};
use crate::status::snapshot::{SyncSnapshot, SyncStateHandle};

/// One direction's totals, as `Transfers` publishes them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    /// Files (downloads) or changes (uploads) left.
    pub left_count: u32,
    pub left_bytes: u64,
    /// Bytes moved in this run.
    pub(crate) done_bytes: u64,
    /// Seconds; 0 when unknown.
    pub(crate) time_left: u32,
}

/// Both directions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QueueTotals {
    pub down: Totals,
    pub(crate) up: Totals,
}

/// Counts the totals, and remembers where each direction's run began: the pool's count of
/// bytes moved when nothing was last left that way.
#[derive(Debug, Default)]
pub(crate) struct Counter {
    began: [u64; 2],
}

impl Counter {
    /// The totals now, from the published state `s` and the downloads under way.
    pub fn count(&mut self, s: &SyncSnapshot, transfers: &BTreeMap<u64, Transfer>) -> QueueTotals {
        let pool = s.transfers.throughput;
        let down = count_downloads_left(&s.transfers.pinned_files_to_download, transfers);
        // `PendingCount` takes in the changes that wait for space and those too big for it:
        // kept back, not left.
        let sent: u64 = s.upload_queue.uploads.iter().map(|upload| upload.done).sum();
        let kept = s.upload_queue.space_waiting_count.saturating_add(s.upload_queue.too_big_count);
        let kept_bytes = s.upload_queue.space_waiting_bytes.saturating_add(s.upload_queue.too_big_bytes);
        let up = (s.upload_queue.pending_count.saturating_sub(kept), s.upload_queue.pending_bytes.saturating_sub(kept_bytes).saturating_sub(sent));
        let throttled = pool.retry_after > 0;
        QueueTotals {
            down: self.direction(0, down, pool.down_moved, pool.down_average, throttled),
            up: self.direction(1, up, pool.up_moved, pool.up_average, throttled || s.stopped()),
        }
    }

    /// One direction: `left` (count, bytes), the bytes the pool has moved that way in all,
    /// its average speed, and whether it is held back (no time left then).
    fn direction(&mut self, at: usize, (count, bytes): (u32, u64), moved: u64, average: u64, held: bool) -> Totals {
        if count == 0 {
            self.began[at] = moved;
            return Totals::default();
        }
        let time_left = if held || average == 0 || bytes == 0 {
            0
        } else {
            u32::try_from(bytes.div_ceil(average)).unwrap_or(u32::MAX)
        };
        Totals { left_count: count, left_bytes: bytes, done_bytes: moved.saturating_sub(self.began[at]), time_left }
    }
}

/// What is left to download, as (files, bytes): the files of `pinned` and the other files
/// that download now, each once. The bytes are `pinned`'s less what the downloads of its
/// files have received, and what the downloads of the other files have still to receive.
///
/// A download is taken for a pinned file's by its file alone: neither the class of its slot
/// nor who asked for it can say. The plan starts the downloads of only as many pinned files
/// as the pool has slots and a few more (`step_choice::decide_step_limits`); one further
/// down the queue that a program reads is downloaded in an open's slot with no step, and
/// only the store's reading knows it is pinned. A pin set or taken off while a file
/// downloads makes a plan, which publishes the new `pinned`.
///
/// One file can have two downloads for a while, of its old content and its new one: it is
/// one file left. Of a pinned one only the latest download is taken off its size, which
/// `pinned` holds once: an older one is of a content the file has no more, and what it
/// received would be taken off the other files' bytes. Each download of another file has
/// its bytes still to receive, and runs to its end. Pure.
pub(crate) fn count_downloads_left(pinned: &PinnedFilesToDownload, transfers: &BTreeMap<u64, Transfer>) -> (u32, u64) {
    // By id, oldest first: the download kept for a pinned file is its latest.
    let mut latest_of_pinned: BTreeMap<LocalItemId, &Transfer> = BTreeMap::new();
    let (mut others, mut left_of_others) = (BTreeSet::new(), 0u64);
    for transfer in transfers.values() {
        if pinned.items.contains(&transfer.item) {
            latest_of_pinned.insert(transfer.item, transfer);
        } else {
            others.insert(transfer.item);
            left_of_others = left_of_others.saturating_add(transfer.total.saturating_sub(transfer.done));
        }
    }
    let received_of_pinned = latest_of_pinned.values().map(|t| t.done.min(t.total)).fold(0u64, u64::saturating_add);
    let count = (pinned.items.len() as u64).saturating_add(others.len() as u64);
    (u32::try_from(count).unwrap_or(u32::MAX), pinned.bytes.saturating_sub(received_of_pinned).saturating_add(left_of_others))
}

/// The task that counts the queue's totals into an account's state ([`run`]), for as long
/// as this lives: dropped, it aborts the task, as `LocalSpace` stops its walker.
pub(crate) struct TotalsTask {
    task: tokio::task::AbortHandle,
}

impl TotalsTask {
    /// Starts counting the totals into `state`, from it and `transfers`, on the runtime.
    pub(crate) fn start(state: SyncStateHandle, transfers: Transfers) -> Self {
        Self { task: crate::task_start::task(run(state, transfers)).abort_handle() }
    }
}

impl Drop for TotalsTask {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Counts the totals into `state`: at once, then whenever the state or the downloads under way
/// change — at most once a [`PUBLISH_EVERY`](k1drive_cloud::transfer_pool::PUBLISH_EVERY). Never
/// returns while `state` is held here: its [`TotalsTask`] aborts it as it goes.
pub async fn run(state: SyncStateHandle, transfers: Transfers) {
    let mut changes = state.subscribe();
    let mut moving = transfers.subscribe();
    let mut counter = Counter::default();
    loop {
        // Both borrows end with the statement, before the state is written.
        let totals = counter.count(&changes.borrow_and_update(), &moving.borrow_and_update());
        state.set_queue(totals);
        tokio::time::sleep(k1drive_cloud::transfer_pool::PUBLISH_EVERY).await;
        tokio::select! {
            changed = changes.changed() => if changed.is_err() { return },
            changed = moving.changed() => if changed.is_err() { return },
        }
    }
}

#[cfg(test)]
mod tests;
