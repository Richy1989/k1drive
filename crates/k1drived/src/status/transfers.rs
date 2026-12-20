//! The downloads under way, as `Transfers` publishes them.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use k1drive_dbus::rows;
use k1drive_dbus::{DownloadFailure, TransferOutcome};
use k1drive_tree::LocalItemId;
use tokio::sync::watch;

use super::transfer_ends::{Direction, TransferEnd, TransferEnds};

/// One download under way, as `Transfers.Downloads` publishes it under its id (the key of
/// [`Transfers`]' map): (full path, bytes done, bytes total); with the file it is of and
/// the class of its slot, neither of which the bus is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Transfer {
    /// The file the download is of: set when the entry is made, never changed. What is left
    /// to download tells by it whether this is a download of a pinned file that is counted
    /// already (`totals::count_downloads_left`).
    pub(crate) item: LocalItemId,
    pub(crate) path: String,
    pub(crate) done: u64,
    pub(crate) total: u64,
    /// It runs in an open's slot of the pool (`Class::Open`), which `LargeFiles` leaves out.
    pub(crate) open: bool,
}

/// `Transfers.LargeFiles`: the large files
/// ([`LARGE_FROM`](k1drive_cloud::transfer_pool::LARGE_FROM) and up) the sync moves now, each
/// once however many streams it runs — the downloads of that size but the files being opened, and
/// the uploads of that size.
pub(crate) fn large_files(downloads: &BTreeMap<u64, Transfer>, uploads: &[rows::Transfer]) -> u32 {
    let large = |total: u64| total >= k1drive_cloud::transfer_pool::LARGE_FROM;
    let down = downloads.values().filter(|t| !t.open && large(t.total)).count();
    let up = uploads.iter().filter(|upload| large(upload.total)).count();
    u32::try_from(down + up).unwrap_or(u32::MAX)
}

/// The downloads under way (`Transfers`): fills on open,
/// `Hydrate`, and pinned files — not thumbnails.
///
/// A download is under way for as long as it holds its slot of the account's pool: from
/// the slot, before the cloud has answered anything, through its bytes, the check of the
/// content and the landing of its file, to the row written or the failure
/// (`mount::item_downloader`). One that waits for a slot is not under way.
///
/// Watched, so that `dbus::signals` can publish it coalesced. An entry is added
/// by [`start`](Self::start) under an id no other download of this account is given, and
/// removed when the [`TransferEntry`] it returns is ended or dropped, however the download
/// ends; its end is told to [`TransferEnds`] as it goes.
#[derive(Clone)]
pub struct Transfers {
    tx: Arc<watch::Sender<BTreeMap<u64, Transfer>>>,
    next: Arc<AtomicU64>,
    ends: TransferEnds,
}

/// Downloads whose ends nobody hears: a test's.
impl Default for Transfers {
    fn default() -> Self {
        Self::new(TransferEnds::default())
    }
}

impl Transfers {
    /// No download under way; their ends are told to `ends`.
    pub fn new(ends: TransferEnds) -> Self {
        Self { tx: Arc::new(watch::Sender::new(BTreeMap::new())), next: Arc::new(AtomicU64::new(0)), ends }
    }

    /// A download of the file `item`, shown at `path`, `total` bytes as far as is known yet;
    /// in an open's slot of the pool when `open`.
    pub fn start(&self, item: LocalItemId, path: String, total: u64, open: bool) -> TransferEntry {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.tx.send_modify(|all| {
            all.insert(id, Transfer { item, path, done: 0, total, open });
        });
        TransferEntry { handle: TransferHandle { id, transfers: self.clone() }, is_ended: false }
    }

    /// Every download under way, oldest first.
    #[cfg(test)]
    pub(crate) fn list(&self) -> Vec<Transfer> {
        self.tx.borrow().values().cloned().collect()
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<BTreeMap<u64, Transfer>> {
        self.tx.subscribe()
    }

    fn progress(&self, id: u64, done: u64, total: u64) {
        self.tx.send_if_modified(|all| match all.get_mut(&id) {
            Some(entry) if (entry.done, entry.total) != (done, total) => {
                entry.done = done;
                entry.total = total;
                true
            }
            _ => false,
        });
    }

    /// Takes the entry `id` out, and tells that it ended `outcome`, for `failure`.
    fn end(&self, id: u64, outcome: TransferOutcome, failure: Option<DownloadFailure>) {
        let mut ended = None;
        self.tx.send_if_modified(|all| {
            ended = all.remove(&id);
            ended.is_some()
        });
        if let Some(ended) = ended {
            let reason = failure.map(|failure| failure.to_string()).unwrap_or_default();
            self.ends.tell(TransferEnd { direction: Direction::Download, id, path: ended.path, outcome, reason });
        }
    }
}

/// A download's entry in [`Transfers`]: ended with how the download ended
/// ([`end`](Self::end)), and when it is dropped without, as stopped — its task was aborted.
pub struct TransferEntry {
    handle: TransferHandle,
    is_ended: bool,
}

impl TransferEntry {
    pub fn progress(&self, done: u64, total: u64) {
        self.handle.progress(done, total);
    }

    /// The download ended `outcome`, for `failure` (none when it is done): its entry goes, and
    /// its end is told.
    pub(crate) fn end(mut self, outcome: TransferOutcome, failure: Option<DownloadFailure>) {
        self.is_ended = true;
        self.handle.transfers.end(self.handle.id, outcome, failure);
    }

    /// Something that can move the entry on but does not keep it: the
    /// source a download fetches through, and the stream it reads.
    pub(crate) fn handle(&self) -> TransferHandle {
        self.handle.clone()
    }
}

impl Drop for TransferEntry {
    fn drop(&mut self) {
        if !self.is_ended {
            self.handle.transfers.end(self.handle.id, TransferOutcome::Stopped, Some(DownloadFailure::Stopped));
        }
    }
}

#[derive(Clone)]
pub(crate) struct TransferHandle {
    id: u64,
    transfers: Transfers,
}

impl TransferHandle {
    pub(crate) fn progress(&self, done: u64, total: u64) {
        self.transfers.progress(self.id, done, total);
    }

    /// How big the download is, as far as is known; 0 once its entry is gone.
    pub(crate) fn total(&self) -> u64 {
        self.transfers.tx.borrow().get(&self.id).map_or(0, |t| t.total)
    }
}

#[cfg(test)]
mod tests;
