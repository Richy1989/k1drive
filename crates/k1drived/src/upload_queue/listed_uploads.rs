//! The uploads `Transfers.Uploads` has listed and whose end is not told yet: what the plan's
//! task tells `Transfers.UploadEnded` of, once each, as their steps are settled or a stop
//! aborts them.
//!
//! **State owned:** of each such upload, its id (the step's number), its item and the full
//! path it was listed with last. Held by the plan's task and changed by its loop alone:
//! noted as the queue's status is published (`upload_queue::publish_queue_status`), taken
//! as the step is settled (`SyncPlanTask::settle_steps`) or aborted by a stop
//! (`SyncPlanTask::abort_steps`). It is here, beside the one writer of `Transfers.Uploads`,
//! because that writer notes it. An upload the list drops before its end — its file
//! removed here while it is sent, which leaves the row no path — keeps its entry, so its
//! end is told all the same; one never listed has none, and ends unsaid.
//!
//! **Tested without the rest:**
// test: an_upload_listed_once_is_taken_once_under_the_path_it_was_listed_with_last
// test: the_uploads_of_the_steps_a_stop_aborts_are_taken_by_their_items

use std::collections::BTreeMap;

use k1drive_dbus::rows::Transfer;
use k1drive_tree::LocalItemId;

use crate::sync_parts::running_steps::RunningStep;

/// An upload that was listed: its step's item, and the full path it was listed with last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListedUpload {
    pub(crate) item: LocalItemId,
    pub(crate) path: String,
}

/// The uploads listed and not ended, by id.
#[derive(Debug, Default)]
pub(crate) struct ListedUploads {
    by_id: BTreeMap<u64, ListedUpload>,
}

impl ListedUploads {
    /// `uploads`, the rows of the steps of `running`, were published: each is listed, under
    /// the path it has now.
    pub(crate) fn note(&mut self, uploads: &[Transfer], running: &[RunningStep]) {
        for upload in uploads {
            if let Some(step) = running.iter().find(|step| step.id == upload.id) {
                self.by_id.insert(upload.id, ListedUpload { item: step.item, path: upload.path.clone() });
            }
        }
    }

    /// The step numbered `id` was settled: its upload, when one was listed, listed no more.
    pub(crate) fn take(&mut self, id: u64) -> Option<ListedUpload> {
        self.by_id.remove(&id)
    }

    /// A stop aborted the steps of `items`: their uploads that were listed, by id, listed no
    /// more.
    pub(crate) fn take_items(&mut self, items: &[LocalItemId]) -> Vec<(u64, ListedUpload)> {
        let ids: Vec<u64> = self.by_id.iter().filter(|(_, listed)| items.contains(&listed.item)).map(|(id, _)| *id).collect();
        ids.into_iter().filter_map(|id| self.by_id.remove(&id).map(|listed| (id, listed))).collect()
    }
}

#[cfg(test)]
mod tests;
