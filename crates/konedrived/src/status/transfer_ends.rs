//! How each transfer that was listed ended, told as it ends: what `dbus::signals` sends as
//! `Transfers.DownloadEnded` and `UploadEnded`.
//!
//! **State owned:** a queue for each listener. Told by whoever lists the transfer: a
//! download's entry of `Transfers` as it goes (`TransferEntry::end`, and its drop), an upload
//! by the plan's task as it settles the step or a stop aborts it (`SyncPlanTask::settle_steps`,
//! `SyncPlanTask::abort_steps`). Each is told once, and only of a transfer the bus could list: a
//! client ends what it shows by this, never by the transfer leaving the list — so none is
//! dropped on the way: each listener's queue holds what it has not taken yet, however many.

use std::sync::{Arc, Mutex};

use konedrive_dbus::TransferOutcome;
use tokio::sync::mpsc;

/// Which list a transfer was in: `Transfers.Downloads` or `Transfers.Uploads`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    Download,
    Upload,
}

/// A transfer that left its list, and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TransferEnd {
    pub(crate) direction: Direction,
    /// Its id in the list.
    pub(crate) id: u64,
    /// The full path it was listed under last.
    pub(crate) path: String,
    pub(crate) outcome: TransferOutcome,
    /// Why, as the signal spells it: a `DownloadFailure`'s code, a `Reason` as stored; empty
    /// where there is nothing to say.
    pub(crate) reason: String,
}

/// The ends of one account's transfers, both ways.
#[derive(Clone, Default)]
pub struct TransferEnds {
    listeners: Arc<Mutex<Vec<mpsc::UnboundedSender<TransferEnd>>>>,
}

impl TransferEnds {
    /// Tells `end` to whoever listens; a listener gone is forgotten.
    pub(crate) fn tell(&self, end: TransferEnd) {
        // Nobody listening is not an error: a daemon with no bus, a test.
        crate::panic::lock(&self.listeners).retain(|listener| listener.send(end.clone()).is_ok());
    }

    /// Every end told from now on, in the order told. It closes when every `TransferEnds`
    /// of the account is gone.
    pub(crate) fn subscribe(&self) -> mpsc::UnboundedReceiver<TransferEnd> {
        let (listener, ends) = mpsc::unbounded_channel();
        crate::panic::lock(&self.listeners).push(listener);
        ends
    }
}
