//! What `io.github.kartas39.K1Drive.UploadQueue` asks of an account's folder: what waits to be uploaded
//! and what stays local. `dbus::upload_queue` is the thin wrapper around it. The answers are
//! `crate::upload_queue`'s, over the plan's answers, the step memory and the state of sending.

use std::collections::BTreeMap;
use std::path::PathBuf;

use k1drive_tree::LocalItemId;

use super::{SyncError, SyncService};
use crate::sync_parts::published_plan::ItemAnswer;
use crate::sync_parts::running_steps::RunningStep;
use crate::sync_tasks::start_order::KeptFolderParts;
use crate::upload_queue::{self, QueueConditions};

/// One change waiting to be uploaded, as `Changes()` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub(crate) seq: u64,
    /// What it does, as the upload queue spells it.
    pub kind: String,
    /// The full path.
    pub path: String,
    /// The row's state as stored, or `paused` while the account is.
    pub state: String,
    /// Bytes sent, and bytes in all.
    pub(crate) sent: u64,
    pub(crate) total: u64,
    /// Why it waits, as stored; empty when nothing holds it.
    pub reason: String,
    /// Unix seconds of the next try; 0 when none is planned.
    pub(crate) next_try: i64,
}

/// A file kept back from the cloud, and why (`NotUploaded()`, `NotUploadedFiles()`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct KeptBack {
    /// The full path.
    pub path: String,
    /// The reason as stored.
    pub reason: String,
}

/// What an answer about the queue is made over, taken once, before the one read of the store.
struct QueueSources {
    /// The parts of the folder's sync, running or stopped: the store, and the plan's wake.
    parts: KeptFolderParts,
    /// The last plan's answers; empty with no running sync.
    answers: BTreeMap<LocalItemId, ItemAnswer>,
    /// The steps that run now; none with no running sync.
    running: Vec<RunningStep>,
    conditions: QueueConditions,
    /// The folder's path.
    folder: PathBuf,
}

impl SyncService {
    /// The sources of an answer about the queue: of the running sync, the published answers, the running steps
    /// and the state of sending now; of a folder whose sync does not run, its store with empty answers, no step
    /// and `upload_queue::describe_stopped_sync`. Refused for an account with no folder, and `NotUp`, with why,
    /// for a folder that keeps no open store.
    fn read_queue_sources(&self) -> Result<QueueSources, SyncError> {
        let folder = self.require_record()?.root.path;
        let view = self.view();
        let Some(parts) = view.parts else { return Err(self.sync_not_running()) };
        let sources = match (&view.sending_holds, &view.cloud_space) {
            (Some(sending_holds), Some(cloud_space)) => {
                QueueSources {
                    answers: parts.published_plan.list_answers(),
                    running: parts.running_steps.list_steps(),
                    conditions: upload_queue::read_queue_conditions(sending_holds, cloud_space, self.clock.now()),
                    parts,
                    folder,
                }
            }
            _ => QueueSources {
                answers: BTreeMap::new(),
                running: Vec::new(),
                conditions: upload_queue::describe_stopped_sync(),
                parts,
                folder,
            },
        };
        Ok(sources)
    }

    /// `Changes(limit)`: the rows waiting to be uploaded, oldest first, at most
    /// `limit` (0 for all): (seq, kind, full path, state, bytes sent, bytes
    /// in all, reason, next try).
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn upload_queue(&self, limit: u32) -> Result<Vec<Change>, SyncError> {
        let QueueSources { parts, answers, running, conditions, folder } = self.read_queue_sources()?;
        let limit = limit as usize;
        let changes = parts
            .store
            .read_items(move |items| {
                let entries = upload_queue::read_unsent_entries(items, &answers, &running, limit)?;
                let paths = upload_queue::read_entry_paths(items, &entries.iter().collect::<Vec<_>>())?;
                // An entry with no path is left out; so is one that agrees by now, and one the plan leaves out.
                let described = entries.iter().filter_map(|entry| upload_queue::describe_queue_change(entry, paths.get(&entry.item.local_item_id)?, &conditions, &folder));
                Ok(described.collect::<Vec<_>>())
            })
            .await
            .map_err(|e| SyncError::Store(e.to_string()))?;
        Ok(changes
            .into_iter()
            .map(|c| Change { seq: c.seq, kind: c.kind, path: c.path, state: c.state, sent: c.sent, total: c.total, reason: c.reason, next_try: c.next_try })
            .collect())
    }

    /// `NotUploaded()`: what stays on this computer and why, by path — what is never uploaded (a symlink, a file from elsewhere
    /// that is not downloaded, …) and the changes that need the user
    /// (blocked: a name the cloud refuses, the cloud full).
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn not_uploaded(&self) -> Result<Vec<KeptBack>, SyncError> {
        let QueueSources { parts, answers, running, conditions, folder } = self.read_queue_sources()?;
        let kept_back = parts
            .store
            .read_items(move |items| {
                let entries = upload_queue::read_kept_back_entries(items, &answers, &running)?;
                // The paths of those the list names, and of no other.
                let paths = upload_queue::read_entry_paths(items, &upload_queue::list_blocked_entries(&entries, &conditions))?;
                Ok(upload_queue::list_not_uploaded(&entries, &paths, &conditions, &folder))
            })
            .await
            .map_err(|e| SyncError::Store(e.to_string()))?;
        Ok(kept_back.into_iter().map(|kept| KeptBack { path: kept.path, reason: kept.reason }).collect())
    }

    /// `NotUploadedSummary()`: what is kept back, one row per reason:
    /// (group, reason, count, bytes).
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn not_uploaded_summary(&self) -> Result<Vec<(String, String, u32, u64)>, SyncError> {
        let QueueSources { parts, answers, running, conditions, .. } = self.read_queue_sources()?;
        let summary = parts
            .store
            .read_items(move |items| {
                let entries = upload_queue::read_kept_back_entries(items, &answers, &running)?;
                Ok(upload_queue::summarize_kept_back(&entries, &conditions))
            })
            .await
            .map_err(|e| SyncError::Store(e.to_string()))?;
        Ok(summary.into_iter().map(|row| (row.group, row.reason, row.count, row.bytes)).collect())
    }

    /// `NotUploadedFiles(reason, limit)`: the files kept back for `reason`,
    /// at most `limit` (0 for all), and how many there are.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn not_uploaded_files(&self, reason: String, limit: u32) -> Result<(Vec<KeptBack>, u32), SyncError> {
        let QueueSources { parts, answers, running, conditions, folder } = self.read_queue_sources()?;
        let files = parts
            .store
            .read_items(move |items| {
                let entries = upload_queue::read_kept_back_entries(items, &answers, &running)?;
                // The paths of the first `limit` of them (of all for 0), and of no other.
                let mut listed = upload_queue::list_entries_kept_back_for(&entries, &conditions, &reason);
                if limit > 0 {
                    listed.truncate(limit as usize);
                }
                let paths = upload_queue::read_entry_paths(items, &listed)?;
                Ok(upload_queue::list_kept_back_files(&entries, &paths, &conditions, &reason, limit, &folder))
            })
            .await
            .map_err(|e| SyncError::Store(e.to_string()))?;
        Ok((files.items.into_iter().map(|kept| KeptBack { path: kept.path, reason: kept.reason }).collect(), files.total))
    }
}

#[cfg(test)]
mod tests;
