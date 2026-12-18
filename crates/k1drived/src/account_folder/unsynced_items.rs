//! The folder's items that are not in step with the cloud ([`UnsyncedItems`]), and why: what
//! `io.github.kartas39.K1Drive.UploadQueue` asks of an account's folder (what waits to be
//! uploaded, what stays local, how many changes are unsent), and `Folder.Skipped` (the cloud's
//! items the folder does not show). `dbus::upload_queue` and `dbus::folder` are the thin
//! wrappers around it. The answers are `crate::upload_queue`'s, over the plan's answers, the
//! step memory and the state of sending.

// test: the_sources_of_a_running_sync_are_the_plans_answers_the_running_steps_and_the_holds
// test: nothing_is_unsent_for_an_account_with_no_folder
// test: a_held_back_account_counts_the_unsent_changes_of_its_closed_store
// test: a_recorded_folder_missing_from_config_toml_counts_the_unsent_changes_of_its_closed_store

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use k1drive_tree::LocalItemId;
use tokio::sync::watch;

use super::account_section::AccountSection;
use super::folder_lifecycle::folder::{collect_folders, PublishedFolder};
use super::SyncError;
use crate::conditions::running::Clock;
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

/// The folder's items that are not in step with the cloud, read from the store of the
/// folder as last published: what waits to be uploaded, what is kept back here, the cloud's
/// items the folder does not show, and how many changes are unsent. It owns nothing, and
/// changes nothing.
pub struct UnsyncedItems {
    /// The account's span (`FolderAccount::span`): every method runs in it.
    span: tracing::Span,
    account_section: AccountSection,
    /// The file of the folder's tree store, for a count of what is unsent while the folder
    /// keeps it closed; `None` when the daemon was given no drive.
    tree_db: Option<PathBuf>,
    clock: Arc<dyn Clock>,
    published_folder: watch::Receiver<PublishedFolder>,
}

impl UnsyncedItems {
    /// The items of the folder `published_folder` publishes, of the account of
    /// `account_section`, whose tree store is the file `tree_db`.
    pub(in crate::account_folder) fn new(span: tracing::Span, account_section: AccountSection, tree_db: Option<PathBuf>, clock: Arc<dyn Clock>, published_folder: watch::Receiver<PublishedFolder>) -> Self {
        Self { span, account_section, tree_db, clock, published_folder }
    }

    /// The folder as last published.
    fn read_published_folder(&self) -> PublishedFolder {
        self.published_folder.borrow().clone()
    }

    /// The sources of an answer about the queue: of the running sync, the published answers, the running steps
    /// and the state of sending now; of a folder whose sync does not run, its store with empty answers, no step
    /// and `upload_queue::describe_stopped_sync`. Refused for an account with no folder, and `NotUp`, with why,
    /// for a folder that keeps no open store.
    fn read_queue_sources(&self) -> Result<QueueSources, SyncError> {
        let published = self.read_published_folder();
        let folder = published.require_record()?.root.path;
        let Some(parts) = published.parts.clone() else { return Err(published.refuse_without_sync(self.account_section.service())) };
        let sources = match (&published.sending_holds, &published.cloud_space) {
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
    /// `Skipped()`: every item not in the folder whose own folder is, as a
    /// full path and a reason.
    ///
    /// The store is the folder's as last published (`PublishedFolder::parts`), read on its reading
    /// connection: a Forget waits, with a bound, until every clone of the store is let go
    /// of before it removes the files, this read's among them. Empty for an account with
    /// no folder and for a folder that keeps no open store.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn skipped(&self) -> Result<Vec<(String, String, String, String)>, SyncError> {
        // Only the record and the parts are kept across the read: the rest of the published folder is let go of first.
        let (record, parts) = {
            let published = self.read_published_folder();
            (published.record, published.parts)
        };
        let (Some(record), Some(parts)) = (record, parts) else { return Ok(Vec::new()) };
        // The answers of the last plan, taken before the read; none with no plan published yet.
        let answers = parts.published_plan.list_answers();
        let folder = record.root.path;
        let not_shown = parts
            .store
            .read_items(move |items| upload_queue::read_items_not_shown(items, &answers, &folder))
            .await
            .map_err(|e| SyncError::Store(e.to_string()))?;
        Ok(not_shown.into_iter().map(|row| (row.path, row.reason, row.waits, row.here)).collect())
    }

    /// How many changes made here are unsent, for the warning before a Forget and a
    /// removal of the account: `ItemReader::count_unsent` through the folder's open store
    /// (`PublishedFolder::parts`), whether or not its sync runs; for a folder that keeps no open
    /// store (not up, taken down, held back) `sync_tasks::stop_order::count_unsent_of_closed_store`
    /// of its store's file, off the runtime; 0 with no folder. A folder is held when the
    /// published record or `config.toml` names one ([`collect_folders`]). Every unsent change
    /// counts, whatever holds it, also one cloud refused for good and one the check at start
    /// left: all of them stay only here after a Forget. (The count a switch to read-only
    /// waits for is another one, and leaves those out:
    /// `SyncPlanTaskParts::unsent_count_report`.) — the three counts of the queue's properties do not add up to
    /// it (the rows below a held directory are in none). The bus's
    /// `UploadQueue.UnsentCount()` answers exactly this: the one member the window and
    /// `k1drivectl` read before `Folder.Unregister` and `Accounts.Remove`.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn count_unsent(&self) -> Result<u64, SyncError> {
        // Only the record and the parts are kept across the reads: the rest of the published folder is let go of first.
        let (record, parts) = {
            let published = self.read_published_folder();
            (published.record, published.parts)
        };
        // The open store of the folder, whether or not its sync runs.
        if let Some(parts) = parts {
            let unsent = parts.store.read_items(|reader| reader.count_unsent()).await;
            return unsent.map(|unsent| unsent.count).map_err(|e| SyncError::Store(e.to_string()));
        }
        // No folder; or one that keeps no open store: its store's file is asked, through a reader of its own.
        if collect_folders(record.as_ref(), self.account_section.read_root().as_ref()).is_empty() {
            return Ok(0);
        }
        let Some(tree_db) = self.tree_db.clone() else { return Ok(0) };
        crate::task_start::blocking(move || crate::sync_tasks::stop_order::count_unsent_of_closed_store(&tree_db))
            .await
            .map_err(|e| SyncError::Io(format!("the task counting what is unsent failed: {e}")))?
            .map(|unsent| unsent.count)
            .map_err(|e| SyncError::Store(e.to_string()))
    }
}

#[cfg(test)]
mod tests;
