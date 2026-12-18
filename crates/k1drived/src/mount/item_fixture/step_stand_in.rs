//! The stand-in for the runners of steps: each step is one job of the store's thread that
//! answers the request as the cloud would from what the rows say the cloud has, and commits
//! by the step's own commit. Nothing is asked of the cloud and nothing is changed on disk: a
//! `DownloadContent` it ran leaves a row that says on disk over no file.
//!
//! It is the daemon's own writing of what `k1drive-tree`'s convergence test runs its
//! plans through (`sync_plan/tests/convergence/step_stand_in.rs`, test code of that
//! crate): the answers are made the same way. It calls nothing of `RunningSteps`: the
//! plan's task begins and ends its steps, and a stand-in step is never aborted between
//! its request and its commit, since it has no request.

use std::ffi::{OsStr, OsString};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use k1drive_tree::{
    ConfirmedItem, ContentVersion, FoldedName, FolderStep, Item, ItemPlace, ItemVersion, ItemVersions, LocalItemId, CloudItemId, CloudItemReference, CloudStep, RowStep, StepCommitOutcome, Store, SyncStep,
    TreeError, TreeStore,
};

use crate::sync_parts::step_outcome::{RowsChangedFollowUp, StepFailure, StepOutcome, StepRefusal};
use crate::mount::upload_rules::UploadRules;
use crate::sync_plan_task::step_runners::StepRunners;

/// What tells one content from another in the stand-in's answers: the hash the cloud gave,
/// and for a content changed here the hash its bytes are taken to have, made of its size
/// and its time.
pub(crate) fn make_stand_in_hash(content: &ContentVersion) -> k1drive_tree::ContentHash {
    match content {
        ContentVersion::Hashed { hash: Some(hash), .. } => hash.clone(),
        ContentVersion::Hashed { size, mtime, .. } | ContentVersion::ChangedHere { size, mtime, .. } => format!("h{size}-{mtime}").into(),
    }
}

/// What one step came to, inside the store's job.
enum StandInAnswer {
    Committed(StepCommitOutcome),
    /// The cloud has another item under the name in the directory the step sends into.
    NameTaken { place: ItemPlace, holder_name: OsString },
    /// The item the request is about has no row with its binding, or the cloud does not
    /// have it any more: the cloud refuses, and nothing is written.
    ItemGone,
}

fn local_place(item: &ItemVersions) -> ItemPlace {
    item.local.as_ref().and_then(|local| local.place.clone()).expect("a step that sends an item's place is of an item the folder shows")
}

fn cloud_name(item: &ItemVersions) -> OsString {
    item.cloud.as_ref().and_then(|cloud| cloud.place.clone()).expect("a step towards the folder is of an item OneDrive has").name
}

/// The stand-in of one fixture.
pub(super) struct StepStandIn {
    store: Store,
    tree_lock: Arc<tokio::sync::Mutex<()>>,
    upload_rules: Arc<UploadRules>,
    /// How many answers the cloud gave: what a new id and a fresh item tag are made of.
    answer_count: Arc<AtomicU64>,
}

/// What a job of the store's thread is given of the stand-in.
struct Answers {
    upload_rules: Arc<UploadRules>,
    answer_count: Arc<AtomicU64>,
}

impl Answers {
    fn next_answer(&self) -> u64 {
        self.answer_count.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn is_name_ignored(&self, name: &OsStr) -> bool {
        self.upload_rules.is_name_ignored(name)
    }

    /// The content the cloud answers an upload of `local` with.
    fn confirm_content(local: Option<&ItemVersion>) -> Option<ContentVersion> {
        let content = local?.content.as_ref()?;
        let hash = make_stand_in_hash(content);
        Some(ContentVersion::Hashed { size: content.size(), mtime: content.mtime().0, mtime_nsec: 0, content_tag: Some(format!("c-{}", hash.as_str()).into()), hash: Some(hash) })
    }

    /// The name of another item than `item` that the cloud has under `name` in `parent`, as
    /// it compares names.
    fn find_name_holder(store: &mut TreeStore, item: LocalItemId, parent: &CloudItemReference, name: &OsStr) -> Result<Option<OsString>, TreeError> {
        // A step that ran for a while may find the directory gone: its commit says so.
        let Some(directory) = store.item_store().find_bound_item(parent)? else { return Ok(None) };
        let folded = FoldedName::of(name, store.name_rule()?);
        let holders = store.item_store().list_children_in_cloud_with_folded_name(directory.local_item_id, &folded)?;
        Ok(holders.into_iter().find(|holder| holder.local_item_id != item).and_then(|holder| holder.cloud.and_then(|cloud| cloud.place).map(|place| place.name)))
    }

    /// The cloud's answer for the item of `row` where the cloud has it, with `content` and a
    /// new item tag.
    fn confirm_where_it_is(&self, store: &mut TreeStore, row: &Item, content: Option<ContentVersion>) -> Result<Option<ConfirmedItem>, TreeError> {
        let Some(place) = row.cloud.as_ref().and_then(|cloud| cloud.place.clone()) else { return Ok(None) };
        let Some(parent) = store.item_store().find_item(place.parent_local_item_id)?.and_then(|parent| parent.cloud_item) else { return Ok(None) };
        let Some(item) = row.cloud_item.clone() else { return Ok(None) };
        Ok(Some(ConfirmedItem { web_link_extension: None, item, parent, name: place.name, content, item_tag: format!("e-stand-in-{}", self.next_answer()).into() }))
    }

    /// The row that has the binding of `item` now: another than the step's when a file was
    /// saved over it meanwhile.
    fn find_row_of_binding(store: &mut TreeStore, item: &ItemVersions) -> Result<Option<Item>, TreeError> {
        match &item.cloud_item {
            Some(binding) => store.item_store().find_bound_item(binding),
            None => Ok(None),
        }
    }

    fn run(&self, store: &mut TreeStore, step: &SyncStep) -> Result<StandInAnswer, TreeError> {
        let committed = match step {
            SyncStep::Cloud(step) => return self.run_cloud_step(store, step),
            SyncStep::Folder(step) => {
                let mut items = store.item_store();
                match step {
                    FolderStep::ShowItem { item } => items.commit_show_item(item, self.is_name_ignored(&cloud_name(item))),
                    FolderStep::MoveItem { item } => items.commit_move_item(item, self.is_name_ignored(&cloud_name(item)), None),
                    FolderStep::TakeMoveBack { item } => items.commit_take_move_back(item, self.is_name_ignored(&cloud_name(item)), None),
                    FolderStep::TakeCloudContent { item } => items.commit_take_cloud_content(item, None),
                    FolderStep::RemoveItem { item } => items.commit_remove_item(item, None),
                    FolderStep::DownloadContent { item } => items.commit_download_content(item, None),
                    FolderStep::RenameToConflictCopy { item, name } => items.commit_rename_to_conflict_copy(item, name, self.is_name_ignored(name)),
                    FolderStep::MoveToTemporaryName { item, place } => items.commit_move_to_temporary_name(item, place, self.is_name_ignored(&place.name), None),
                }
            }
            SyncStep::Row(step) => {
                let mut items = store.item_store();
                match step {
                    RowStep::GiveUpBinding { item } => items.commit_give_up_binding(item, self.is_name_ignored(&local_place(item).name)),
                    RowStep::MergeItems { local, cloud } => items.commit_merge_items(local, cloud),
                    RowStep::AgreeOnRemoval { item } => items.commit_agree_on_removal(item),
                    RowStep::ForgetSyncedVersion { item } => items.commit_forget_synced_version(item),
                    RowStep::HashLocalContent { item } => items.commit_hash_local_content(item, &make_stand_in_hash(item.local.as_ref().and_then(|local| local.content.as_ref()).expect("a file the folder shows"))),
                    RowStep::AgreeOnPlace { item } => items.commit_agree_on_place(item),
                    RowStep::AgreeOnContent { item } => items.commit_agree_on_content(item),
                }
            }
        };
        Ok(StandInAnswer::Committed(committed?))
    }

    fn run_cloud_step(&self, store: &mut TreeStore, step: &CloudStep) -> Result<StandInAnswer, TreeError> {
        let id = step.item().local_item_id;
        if let CloudStep::MakeDirectory { item, parent, name } | CloudStep::SendNewFile { item, parent, name } | CloudStep::SendMove { item, parent, name } = step {
            if let Some(holder_name) = Self::find_name_holder(store, id, parent, name)? {
                return Ok(StandInAnswer::NameTaken { place: local_place(item), holder_name });
            }
        }
        let committed = match step {
            CloudStep::MakeDirectory { item, parent, name } | CloudStep::SendNewFile { item, parent, name } => {
                let answer = self.next_answer();
                let made_item = CloudItemReference { drive_id: parent.drive_id.clone(), item_id: CloudItemId::new(format!("stand-in-{answer}")) };
                let made = ConfirmedItem { web_link_extension: None, item: made_item, parent: parent.clone(), name: name.clone(), content: Self::confirm_content(item.local.as_ref()), item_tag: format!("e-stand-in-{answer}").into() };
                match made.content {
                    Some(_) => store.item_store().commit_send_new_file(item, parent, name, &made, None)?,
                    None => store.item_store().commit_make_directory(item, parent, name, &made)?,
                }
            }
            CloudStep::SendContent { item } => {
                let content = Self::confirm_content(item.local.as_ref());
                let Some(row) = Self::find_row_of_binding(store, item)? else { return Ok(StandInAnswer::ItemGone) };
                let Some(sent) = self.confirm_where_it_is(store, &row, content)? else { return Ok(StandInAnswer::ItemGone) };
                store.item_store().commit_send_content(item, &sent, None)?
            }
            CloudStep::SendMove { item, parent, name } => {
                let Some(row) = Self::find_row_of_binding(store, item)? else { return Ok(StandInAnswer::ItemGone) };
                let content = row.cloud.as_ref().and_then(|cloud| cloud.content.clone());
                let Some(moved) = self.confirm_where_it_is(store, &row, content)? else { return Ok(StandInAnswer::ItemGone) };
                let moved = ConfirmedItem { parent: parent.clone(), name: name.clone(), ..moved };
                store.item_store().commit_send_move(item, parent, name, &moved)?
            }
            CloudStep::SendFileRemoval { item } => store.item_store().commit_send_file_removal(item)?,
            CloudStep::SendDirectoryRemoval { item, below } => store.item_store().commit_send_directory_removal(item, below)?,
            CloudStep::SendShortcutRemoval { item } => store.item_store().commit_send_shortcut_removal(item)?,
        };
        Ok(StandInAnswer::Committed(committed))
    }
}

fn to_step_outcome(committed: StepCommitOutcome) -> StepOutcome {
    match committed {
        StepCommitOutcome::Written => StepOutcome::Written { events: Vec::new() },
        StepCommitOutcome::RowsChanged => StepOutcome::RowsChanged(RowsChangedFollowUp::Nothing),
    }
}

fn to_store_failure(error: &TreeError) -> StepOutcome {
    StepOutcome::Failed(StepFailure::Store { detail: error.to_string() })
}

impl StepStandIn {
    pub(super) fn new(store: Store, tree_lock: Arc<tokio::sync::Mutex<()>>, upload_rules: Arc<UploadRules>) -> Self {
        StepStandIn { store, tree_lock, upload_rules, answer_count: Arc::new(AtomicU64::new(0)) }
    }

    fn answers(&self) -> Answers {
        Answers { upload_rules: Arc::clone(&self.upload_rules), answer_count: Arc::clone(&self.answer_count) }
    }

    /// Runs `step` to its end, under the tree lock as a step's commit is: `Written` with no
    /// events, `RowsChanged(Nothing)`, `Refused(NameTaken)` where the cloud has another item
    /// under the name, `Refused(ItemGone)` where it does not have the item, and
    /// `Failed(Store)` for an error of the commit.
    pub(super) async fn run_step(&self, step: SyncStep) -> StepOutcome {
        let answers = self.answers();
        let _tree = self.tree_lock.lock().await;
        match self.store.call(move |store| answers.run(store, &step)).await {
            Ok(StandInAnswer::Committed(committed)) => to_step_outcome(committed),
            Ok(StandInAnswer::NameTaken { place, holder_name }) => StepOutcome::Refused(StepRefusal::NameTaken { place, holder_name }),
            Ok(StandInAnswer::ItemGone) => StepOutcome::Refused(StepRefusal::ItemGone),
            Err(error) => to_store_failure(&error),
        }
    }

    /// Commits the `ShowItem` steps of `items` together (`ItemStore::commit_show_items`),
    /// each answered by itself, in the order given.
    pub(super) async fn run_show_steps(&self, items: Vec<ItemVersions>) -> Vec<StepOutcome> {
        let answers = self.answers();
        let count = items.len();
        let _tree = self.tree_lock.lock().await;
        let committed = self.store.call(move |store| {
            let shown: Vec<(ItemVersions, bool)> = items
                .into_iter()
                .map(|item| {
                    let is_name_ignored = answers.is_name_ignored(&cloud_name(&item));
                    (item, is_name_ignored)
                })
                .collect();
            store.item_store().commit_show_items(&shown)
        });
        match committed.await {
            Ok(committed) => committed.into_iter().map(to_step_outcome).collect(),
            Err(error) => vec![to_store_failure(&error); count],
        }
    }

    /// The stand-in as the plan's task takes its runners.
    pub(super) fn into_step_runners(self) -> StepRunners {
        let for_steps = Arc::new(self);
        let for_show_steps = Arc::clone(&for_steps);
        StepRunners {
            run_step: Arc::new(move |step| {
                let stand_in = Arc::clone(&for_steps);
                Box::pin(async move { stand_in.run_step(step).await })
            }),
            run_show_steps: Arc::new(move |items| {
                let stand_in = Arc::clone(&for_show_steps);
                Box::pin(async move { stand_in.run_show_steps(items).await })
            }),
            forget_unpinned_unfinished_files: Arc::new(|| Box::pin(async {})),
        }
    }
}
