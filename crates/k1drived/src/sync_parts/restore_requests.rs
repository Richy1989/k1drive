//! The restores of a file's revision whose request is in flight (`Files.RestoreRevision`): a
//! restore is no step of the plan, so [`RunningSteps`](super::running_steps::RunningSteps)
//! does not have it.
//!
//! **State owned:** how many such requests are in flight, each counted while its
//! [`RestoreRequest`] is held: from the last check of the folder before the request is sent
//! until the cloud answers it. Nothing of it is stored. Made once for the account's life
//! (`SyncService::new`), begun by `FileCalls` and read by `FolderLifecycle`, apart from the
//! folder's parts: a restore begun under a
//! sync that was replaced, a mount that was taken down, or a folder that was forgotten is
//! still counted until the cloud answers it.
//!
//! **Answers for:** the switch of the folder to read-only, which waits for them as it waits
//! for the steps towards the cloud and under the same bound
//! (`sync_tasks::access_mode_change::switch_to_read_only`), and the account's question
//! whether a request is in flight before it gives its token up
//! (`AccountFolder::has_request_in_flight`). Nothing else reads it.
//!
//! **Tested without the rest:**
// test: a_request_is_counted_while_its_guard_is_held

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// The restores whose request is in flight in one folder.
#[derive(Debug, Default)]
pub(crate) struct RestoreRequests {
    in_flight: AtomicUsize,
}

/// One restore's request, counted while this is held.
#[derive(Debug)]
pub(crate) struct RestoreRequest {
    requests: Arc<RestoreRequests>,
}

impl RestoreRequests {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// A restore's request is in flight from now until the answer is dropped. Taken before
    /// the restore's last check of the folder: a switch to read-only sets its hold before it
    /// asks [`has_request_in_flight`](Self::has_request_in_flight), so either the switch
    /// sees this request or the restore's check sees the hold.
    pub(crate) fn begin(self: &Arc<Self>) -> RestoreRequest {
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        RestoreRequest { requests: Arc::clone(self) }
    }

    pub(crate) fn has_request_in_flight(&self) -> bool {
        self.in_flight.load(Ordering::SeqCst) > 0
    }
}

impl Drop for RestoreRequest {
    fn drop(&mut self) {
        self.requests.in_flight.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests;
