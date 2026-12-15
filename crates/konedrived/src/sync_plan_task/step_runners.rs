//! The runners of steps as the plan's task takes them: one seam, behind which are the
//! three real runners or, in the task's own tests, a stand-in.
//!
//! **State owned:** none: three functions held as values.
//!
//! **Answers for:** the task being filled and tested before the runners are, and never
//! naming them: [`StepRunners::of_runners`] is the one place that knows which runner a
//! step goes to and under what (the folder's lease for a step towards the folder).
//!
//! **No test of its own.**

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use konedrive_tree::{FolderStep, ItemVersions, SyncStep};
use tokio_util::sync::CancellationToken;

use super::row_steps::RowSteps;
use crate::sync_parts::step_outcome::{StepObstacle, StepOutcome};
use crate::folder_steps::FolderSteps;
use crate::sync_parts::lease::Lease;
use crate::cloud_steps::CloudSteps;

/// A step being run.
pub(crate) type RunningFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// What runs the steps of one folder's plan.
#[derive(Clone)]
pub(crate) struct StepRunners {
    /// Runs one step, any case, and answers what came of it.
    pub(crate) run_step: Arc<dyn Fn(SyncStep) -> RunningFuture<StepOutcome> + Send + Sync>,
    /// Runs the `ShowItem` steps of one plan together, each answered by itself, in the
    /// order given.
    pub(crate) run_show_steps: Arc<dyn Fn(Vec<ItemVersions>) -> RunningFuture<Vec<StepOutcome>> + Send + Sync>,
    /// Lets go the unfinished files the plan's downloads left of files no pin holds for
    /// any more (`FolderSteps::forget_unpinned_unfinished_files`); nothing in the
    /// stand-in, whose downloads leave none.
    pub(crate) forget_unpinned_unfinished_files: Arc<dyn Fn() -> RunningFuture<()> + Send + Sync>,
}

impl StepRunners {
    /// The three runners: a step of the rows to `RowSteps::run`; a step towards the cloud
    /// to `CloudSteps::run`; `DownloadContent` to `FolderSteps::run_download_content`,
    /// with no lease; every other step towards the folder to `FolderSteps::run`, and the
    /// show steps to `FolderSteps::run_show_items`, each under the folder's lease, so that
    /// a Forget waits for it. The wait for the lease
    /// races `stop`, the token of the sync's stop (`SyncTasks::stop_handle`): a step that
    /// still waits for the lease when the stop comes ends as `NotRun(SendingStopped)` and
    /// touches nothing — whoever stops the sync holds the folder's write lock, which the
    /// lease is a read of. A step that holds the lease already runs to its end. No slot
    /// of the pool is
    /// taken here: an upload's by `CloudSteps`' content upload, a download's by the
    /// downloader. The unfinished files of the plan's downloads go to
    /// `FolderSteps::forget_unpinned_unfinished_files`, with no lease: none has a name on
    /// disk. Made by the folder's start (`sync_tasks::start_order`).
    pub(crate) fn of_runners(folder_steps: Arc<FolderSteps>, cloud_steps: Arc<CloudSteps>, row_steps: Arc<RowSteps>, lease: Lease, stop: CancellationToken) -> Self {
        let for_show_steps = (Arc::clone(&folder_steps), lease.clone(), stop.clone());
        let for_unfinished_files = Arc::clone(&folder_steps);
        StepRunners {
            run_step: Arc::new(move |step| {
                let (folder_steps, cloud_steps, row_steps, lease, stop) = (Arc::clone(&folder_steps), Arc::clone(&cloud_steps), Arc::clone(&row_steps), lease.clone(), stop.clone());
                Box::pin(async move {
                    match step {
                        SyncStep::Row(step) => row_steps.run(step).await,
                        SyncStep::Cloud(step) => cloud_steps.run(step).await,
                        SyncStep::Folder(FolderStep::DownloadContent { item }) => folder_steps.run_download_content(item).await,
                        SyncStep::Folder(step) => {
                            let _held = tokio::select! {
                                biased;
                                () = stop.cancelled() => return StepOutcome::NotRun(StepObstacle::SendingStopped),
                                held = lease.hold() => held,
                            };
                            folder_steps.run(step).await
                        }
                    }
                })
            }),
            run_show_steps: Arc::new(move |items| {
                let (folder_steps, lease, stop) = (Arc::clone(&for_show_steps.0), for_show_steps.1.clone(), for_show_steps.2.clone());
                Box::pin(async move {
                    let _held = tokio::select! {
                        biased;
                        () = stop.cancelled() => return vec![StepOutcome::NotRun(StepObstacle::SendingStopped); items.len()],
                        held = lease.hold() => held,
                    };
                    folder_steps.run_show_items(items).await
                })
            }),
            forget_unpinned_unfinished_files: Arc::new(move || {
                let folder_steps = Arc::clone(&for_unfinished_files);
                Box::pin(async move { folder_steps.forget_unpinned_unfinished_files().await })
            }),
        }
    }
}
