//! The runner of the sync plan's steps towards the cloud: one function per case of
//! `CloudStep`, each one request to the cloud (an upload is one request in parts),
//! the answer turned into what its commit takes, and the commit.
//!
//! **State owned:** none. [`CloudSteps`] holds the parts a step goes through — the
//! content upload, the holders of names, the lost answers, the made items — each of which
//! has what it needs and no more, and the three things only the runner uses: the tree
//! lock, the local contents and the clock. What a step keeps between tries is the step
//! memory's (`k1drive_tree::StepMemory`); which steps run is `RunningSteps`'.
//!
//! **Every step, in this order** (`docs/design/sync.md` §7, `docs/design/writes.md` §4):
//!
//! 1. takes what it sends from the versions it was planned from, never from the row as it
//!    is when the request leaves: the place sent is the step's `parent` and `name`, the
//!    precondition is `item.cloud_item_tag` and the content tags of `item.cloud` and of
//!    `item.synced_content` (`confirmed_item::decide_precondition`, by the write's kind:
//!    the service checks the tag the kind is guarded with), the content is
//!    `item.local.content`. A name is
//!    given to the cloud through `confirmed_item::to_sent_name`. What it reads of the store
//!    before the request is one read (`Store::read_items`): the item's memory
//!    (`ItemReader::find_item_memory`), and what its case says;
//! 2. writes into the step memory what must outlive a crash BEFORE the request that makes
//!    it true: the record of the request itself, for every request of one answer
//!    (`StepMemory::remember_request_record`: a directory made, a move, a removal, an
//!    empty file; it goes with the commit, with a refusal that is certain and with the
//!    fate read), the opening of an upload session, the session before its first byte,
//!    and a temporary name — for `MakeDirectory`, `SendNewFile` and `SendMove` alike, whenever
//!    `name` is not the name of the place of `item.local`:
//!    `remember_temporary_name(item, TemporaryName { name, toward })`, `toward` that
//!    local place;
//! 3. sends the request, with no lock held, and with a slot of the account's pool
//!    (`CloudAccess::pool`): `Class::Metadata` taken here for a step that sends no
//!    content, held for its requests and let go before any wait; the upload's by
//!    `ContentUpload`. The plan's task takes none;
//! 4. a refusal is read (`cloud_refusal::decide_refusal`); a taken name, a changed item and a
//!    missing item are looked at once more only for the two causes no listing will ever show — the
//!    empty file of an upload session, and its own earlier request whose answer was lost
//!    (`name_holders`, `lost_answers`) — and otherwise decide nothing. A `CloudError::NoSpace` of a
//!    step that sends no content is `CloudSpace::refuse_for_space` with a size of 0; its settlement
//!    counts a failed try (`Reason::Quota`) and keeps no refusal for lack of space, which is a
//!    content's: the step waits and is tried again. An answer that says nothing certain
//!    (`RefusedRequest::AnswerLost`, and an answer of success that cannot be read) is read ONCE for
//!    what became of the request (`LostAnswers::read_request_outcome`), and the step goes on as the
//!    fate says — `WentThrough`: the commit; `DidNotGoThrough`: `StepRefusal::Transient`;
//!    `ItemChanged`: `StepRefusal::ItemChanged`; `NameHeld`: `StepRefusal::NameTaken`. When that
//!    read says nothing certain either, the step ends `StepRefusal::Transient` with its record
//!    standing (point 2), and the record keeps the item and the directory it was sent into busy to
//!    the plan until it is settled (`lost_answers`);
//! 5. turns the item state the cloud answered into a `ConfirmedItem` (`confirmed_item`):
//!    the id, the parent's reference, the name the cloud stored, the item's tag, a file's
//!    content;
//! 6. says its commit begins (`RunningSteps::begin_commit`: a stop aborts the step's task
//!    no more; when the answer is that the step runs no more, it was aborted, and the
//!    runner returns `StepOutcome::NotRun(StepObstacle::SendingStopped)` with nothing
//!    written, which nobody settles); takes the folder's tree lock, calls its
//!    commit of `step_commit` in one job of the store (`Store::call`), and lets the lock
//!    go; the record of the request goes in that job. The commit itself forgets what the step memory kept for the confirmed request:
//!    the session that sent the content, the tries, a temporary name that led to the
//!    confirmed place. A commit the store refuses or fails is `StepFailure::Store`;
//! 7. with NO lock: on `Written` marks what it sent on disk — a mark that fails is
//!    logged and the step is written all the same — and answers the event; on
//!    `RowsChanged` asks the cloud again where it must (`made_items`: a made item whose row
//!    is gone is removed in the cloud), and everything else asks for a listing cycle.
//!
//! **The event of a written step** (`StepOutcome::Written { events }`), one each, its
//! path read in the job of the commit (`ItemReader::find_path`, relative to the folder):
//! `MakeDirectory` answers `StepEvent::DirectoryUploaded`, and `SendNewFile` and
//! `SendContent` `StepEvent::FileUploaded` with the size sent, at the item's path after the
//! commit; `SendMove` `StepEvent::CloudMoved` at the path after the commit, `former_path` the
//! path the two sides agreed on before it (`ItemReader::find_synced_path`, read before the
//! commit); the two removals `StepEvent::CloudDeleted` at the path agreed on before the
//! commit, one event for a directory with all that is in it.
//!
//! The failed tries, a refusal for good, a taken name and the wait they mean are written
//! by the plan's task from the answer (`sync_plan_task::step_settlement`), not
//! here: one place counts tries.
//!
//! **An item removed meanwhile.** A write of the store refused because the item, or the
//! directory it is sent into, has no row any more (`RowRefusalReason::ItemGone`,
//! `NoDirectory`: the person removed it while the step ran) is no failure: the step ends
//! `StepOutcome::RowsChanged(CycleWanted)`, and a listing cycle brings whatever it sent
//! before ([`fail_store`]).
//!
//! Each function names the call of `CloudDrive` it sends its request with.
//!
//! **Tested without the rest**, over the fixture (`mount::item_fixture`: its store, its
//! backing directory, its fake OneDrive) with `ItemContentFiles` made over it, and the
//! races' test (`docs/design/sync.md` §10) puts a death at every point between a request
//! and its commit:
// test: each_case_sends_the_request_of_its_planned_versions_and_commits_the_answer
// test: a_request_is_guarded_by_the_item_tag_planned_from_else_the_synced_content_tag_and_a_content_by_its_content_tag
// test: a_temporary_name_is_remembered_before_the_request_of_a_new_item_and_of_a_move
// test: a_commit_that_finds_the_rows_changed_after_a_new_item_was_made_removes_it_when_the_row_is_gone
// test: a_commit_that_finds_the_rows_changed_otherwise_asks_for_a_cycle
// test: a_step_replayed_after_a_death_between_its_request_and_its_commit_adopts_what_it_finds
// test: a_request_is_on_record_before_it_leaves_and_the_record_goes_with_its_commit_or_its_certain_refusal
// test: a_step_whose_answer_was_lost_reads_cloud_once_and_commits_what_went_through
// test: a_step_whose_answer_was_lost_and_whose_read_failed_ends_transient_with_its_record_standing
// test: a_directorys_removal_is_not_sent_while_a_record_names_an_item_below_it_or_a_destination_in_it
// test: a_refusal_is_answered_as_its_case_and_writes_no_row
// test: no_request_is_sent_while_the_tree_lock_is_held
// test: a_step_whose_commit_may_not_begin_writes_nothing
// test: each_written_step_answers_its_event_with_the_path_of_its_commit
// test: a_step_that_sends_no_content_holds_a_metadata_slot_for_its_request
// test: a_404_of_a_removal_is_its_confirmation
// test: a_record_whose_request_never_left_goes_and_the_step_is_sent_again
// test: a_directory_of_the_name_that_no_row_is_bound_to_is_adopted_only_when_it_is_empty
// test: a_move_whose_name_is_taken_answers_the_holder_as_cloud_spells_it
// test: a_notebooks_move_sends_its_name_without_the_extension
// test: a_notebooks_move_to_a_taken_name_answers_the_holder_of_the_name_the_cloud_stores
// test: a_numbered_notebooks_move_into_a_directory_that_holds_its_name_answers_the_holder
// test: a_move_to_where_the_rows_say_cloud_has_the_item_sends_nothing
// test: each_case_answered_with_no_valid_size_is_committed_with_the_size_the_step_knows
// test: a_move_of_a_file_changed_in_cloud_that_has_no_valid_size_is_left_to_a_listing
// test: a_step_that_names_an_item_of_another_drive_sends_nothing
// test: a_step_about_a_drive_the_folder_opened_goes_to_it_and_nothing_moves_across_drives
// test: a_full_drive_of_a_folder_shared_with_the_account_is_the_owners_and_not_the_accounts
// test: a_directorys_removal_is_not_sent_once_the_rows_say_cloud_has_more_in_it
// test: a_write_refused_for_an_item_removed_meanwhile_ends_the_step_as_rows_changed
// A `CloudError::ItemChanged` is answered `ItemChanged` and waits for a listing to write the
// item's tags (`SendContent`, `SendMove`, `SendFileRemoval`). That is enough where a change the
// item's tag alone says is listed too; which tag a write is checked against is the service's
// (`CloudDrive::meets_precondition`).

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::Arc;

use k1drive_cloud::transfer_pool::{Class, TransferPool};
use k1drive_cloud::{CloudDrive, CloudError, CloudItemId, ItemMove, WriteKind, WritePrecondition};
use k1drive_tree::{ConfirmedItem, Item, ItemPlace, ItemVersions, LocalItemId, CloudItemReference, CloudStep, RecordedRequest, RequestRecord, RowRefusal, RowRefusalReason, StepCommitOutcome, Store, TemporaryName, TreeError, TreeStore};

use crate::cloud_drives::CloudDrives;
use crate::mount::{ItemContentFiles, LocalContentFile};
use crate::sync_parts::cloud_space::CloudSpace;
use crate::sync_parts::running_steps::RunningSteps;
use crate::sync_parts::step_outcome::{RowsChangedFollowUp, StepEvent, StepFailure, StepObstacle, StepOutcome, StepRefusal, StepTrouble};

/// The cloud's answer to a step as its commit takes it, and the precondition of a write.
pub(crate) mod confirmed_item;
/// A file's content sent: empty at once, otherwise through an upload session.
pub(crate) mod content_upload;
/// A refusal of the cloud, by what a step does about it.
pub(crate) mod cloud_refusal;
/// A step's own earlier request whose answer was lost.
pub(crate) mod lost_answers;
/// What a step made in the cloud that its commit did not write.
pub(crate) mod made_items;
/// Who holds a name the cloud answered is taken.
pub(crate) mod name_holders;
/// What is left to clean in the cloud: sessions to cancel, items uploads left, requests
/// whose answer was never committed.
pub(crate) mod session_cancellations;
/// The local file whose content an upload sends, as its parts read it.
pub(crate) mod upload_content_file;

use confirmed_item::{decide_precondition, to_confirmed_item, to_sent_name, KnownContent};
use content_upload::{hash_content, ContentTarget, ContentUpload, NewFilePlace, SendContentError, SentContent};
use cloud_refusal::{decide_plain_refusal, decide_read_refusal, decide_refusal, RefusedRequest};
use lost_answers::{FailedRead, LostAnswerFate, LostAnswers, SentRequest};
use made_items::MadeItems;
use name_holders::{NameHolder, NameHolders};

/// What every part that asks the cloud is made with.
#[derive(Clone)]
pub(crate) struct CloudAccess {
    /// The folder's drives: a request about an item goes to the drive of its reference
    /// (`drive_of`), what names no item to the account's own (`docs/design/account-drives.md` §3).
    pub(crate) drives: CloudDrives,
    /// The account's transfer pool: a request that sends no content holds a slot of it
    /// (`Class::Metadata`).
    pub(crate) pool: Arc<TransferPool>,
    /// The account's own drive: what an answer's item and parent are referenced in when the
    /// answer names it in any spelling. A step whose reference names a drive neither this nor
    /// one the folder opened is answered `StepFailure::AnswerUnreadable`, and nothing is sent.
    pub(crate) drive_id: k1drive_tree::DriveId,
    pub(crate) store: Store,
    /// Unix seconds: the account's clock, which the tests hold.
    pub(crate) clock: Arc<dyn Fn() -> i64 + Send + Sync>,
}

impl CloudAccess {
    /// The drive a request about the item `reference` names goes to.
    pub(crate) fn drive_of(&self, reference: &CloudItemReference) -> Arc<dyn CloudDrive> {
        self.drives.of(&reference.drive_id)
    }

    /// The account's own drive: the questions that name no item (its quota).
    pub(crate) fn own_drive(&self) -> &Arc<dyn CloudDrive> {
        self.drives.own()
    }

    /// What a `NoSpace` of a request into the drive `drive_id`, for content of `size` bytes,
    /// answers: in the account's own drive, what `cloud_space` reads of its quota
    /// (`CloudSpace::refuse_for_space`); in another — a folder shared with the account —,
    /// `StepRefusal::OwnerFull`, with no read: the owner's quota is not the account's.
    pub(crate) async fn refuse_for_space(&self, cloud_space: &CloudSpace, drive_id: &k1drive_tree::DriveId, size: u64) -> StepRefusal {
        if *drive_id != self.drive_id {
            return StepRefusal::OwnerFull;
        }
        cloud_space.refuse_for_space(self.own_drive().as_ref(), size, (self.clock)()).await
    }

    /// Whether the steps send requests about an item of the drive `id`: the account's own, or one
    /// the folder opened.
    pub(crate) fn is_reached(&self, id: &k1drive_tree::DriveId) -> bool {
        *id == self.drive_id || self.drives.is_opened(id)
    }
}

/// What the job of a commit answers: the commit's outcome, and the item's paths for the
/// event, relative to the folder.
struct CommittedStep {
    outcome: StepCommitOutcome,
    /// The path the two sides agreed on before the commit, else the one the folder showed.
    path_before: Option<PathBuf>,
    /// The path the folder shows after the commit.
    path_after: Option<PathBuf>,
}

/// What a request that was refused, or whose answer was lost, leaves the step: the item
/// to commit (none for a removal that went through), or the step's outcome.
type RequestAnswer = Result<Option<ConfirmedItem>, StepOutcome>;

/// What an error of the store leaves a step towards the cloud: the rows changed, for a
/// write refused because the item or the directory it is sent into has no row any more;
/// `StepFailure::Store` otherwise.
fn fail_store(error: TreeError) -> StepOutcome {
    match error {
        TreeError::Refused(RowRefusal { reason: RowRefusalReason::ItemGone | RowRefusalReason::NoDirectory, .. }) => StepOutcome::RowsChanged(RowsChangedFollowUp::CycleWanted),
        error => StepOutcome::Failed(StepFailure::Store { detail: error.to_string() }),
    }
}

fn to_outcome(trouble: StepTrouble) -> StepOutcome {
    match trouble {
        StepTrouble::Obstacle(obstacle) => StepOutcome::NotRun(obstacle),
        StepTrouble::Failure(failure) => StepOutcome::Failed(failure),
    }
}

/// The place the step memory names for what `item` sends under `name`: the directory of
/// the place of `item.local`, under `name`.
fn find_sent_place(item: &ItemVersions, name: &OsStr) -> Option<ItemPlace> {
    let local_place = item.local.as_ref()?.place.as_ref()?;
    Some(ItemPlace { parent_local_item_id: local_place.parent_local_item_id, name: name.to_owned() })
}

/// The name the cloud is to store for the item of `row` that is named `name` here: a web link's
/// without the extension the folder shows it with. Pure.
fn to_stored_name<'a>(row: Option<&Item>, name: &'a str) -> &'a str {
    let extension = row.and_then(|row| row.cloud_web_link_extension.as_deref());
    extension.map_or(name, |extension| k1drive_cloud::web_link::strip_extension(name, extension))
}

/// The refusal for a name another item holds at the place `item` was sent to.
fn describe_name_taken(item: &ItemVersions, name: &OsStr, holder_name: std::ffi::OsString) -> StepOutcome {
    match find_sent_place(item, name) {
        Some(place) => StepOutcome::Refused(StepRefusal::NameTaken { place, holder_name }),
        None => StepOutcome::Refused(StepRefusal::Transient { detail: format!("the name of item {} is taken in the cloud, and the item has no local place", item.local_item_id) }),
    }
}

/// The runner of the steps towards the cloud, for one folder.
pub(crate) struct CloudSteps {
    cloud: CloudAccess,
    /// Held across each commit and nothing else (`docs/design/sync.md` §7.1): never across
    /// a request, a hash or a sync of a file.
    tree_lock: Arc<tokio::sync::Mutex<()>>,
    content_files: Arc<ItemContentFiles>,
    content_upload: ContentUpload,
    name_holders: NameHolders,
    lost_answers: LostAnswers,
    made_items: MadeItems,
    /// Told when a step's commit begins: from then on a stop does not abort the step.
    /// Read for the items and the destinations of the running steps before a directory's
    /// removal leaves.
    running_steps: Arc<RunningSteps>,
    /// Asked about a `NoSpace` of a step that sends no content, and told the bytes of each
    /// upload that was committed (`CloudSpace::count_uploaded`).
    cloud_space: Arc<CloudSpace>,
}

impl CloudSteps {
    /// Made by the folder's start (`sync_tasks::start_order::start_sync_tasks`),
    /// with the parts it made before.
    #[allow(clippy::too_many_arguments)]
    pub fn new(cloud: CloudAccess, tree_lock: Arc<tokio::sync::Mutex<()>>, content_files: Arc<ItemContentFiles>, content_upload: ContentUpload, name_holders: NameHolders, lost_answers: LostAnswers, made_items: MadeItems, running_steps: Arc<RunningSteps>, cloud_space: Arc<CloudSpace>) -> Self {
        Self { cloud, tree_lock, content_files, content_upload, name_holders, lost_answers, made_items, running_steps, cloud_space }
    }

    /// Runs `step` and answers what came of it: the function of its case. Called by the
    /// plan's task (`step_runners::StepRunners::of_runners`), which runs one step per
    /// item, content as the pool has upload slots and the rest one at a time. Its
    /// task is aborted at a stop of the folder's sync (`RunningSteps::abort_requests`)
    /// while its request is in flight — also while it reads what became of a request
    /// whose answer was lost —, and never once its commit has begun
    /// (`RunningSteps::begin_commit`): what the step memory holds — the record of the
    /// request among it — lets the next run go on or adopt.
    pub(crate) async fn run(&self, step: CloudStep) -> StepOutcome {
        match &step {
            CloudStep::MakeDirectory { item, parent, name } => self.run_make_directory(item, parent, name).await,
            CloudStep::SendNewFile { item, parent, name } => self.run_send_new_file(item, parent, name).await,
            CloudStep::SendContent { item } => self.run_send_content(item).await,
            CloudStep::SendMove { item, parent, name } => self.run_send_move(item, parent, name).await,
            CloudStep::SendFileRemoval { item } => self.run_send_file_removal(item).await,
            CloudStep::SendDirectoryRemoval { item, below } => self.run_send_directory_removal(item, below).await,
            CloudStep::SendShortcutRemoval { item } => self.run_send_shortcut_removal(item).await,
        }
    }

    /// Refuses a reference of a drive the folder does not reach (`CloudAccess::is_reached`):
    /// nothing is sent for it.
    fn check_drive(&self, item: &ItemVersions, reference: &CloudItemReference) -> Result<(), StepOutcome> {
        match self.cloud.is_reached(&reference.drive_id) {
            true => Ok(()),
            false => Err(StepOutcome::Failed(StepFailure::AnswerUnreadable { detail: format!("item {} names an item of a drive the folder does not reach", item.local_item_id) })),
        }
    }

    /// The item of the cloud `item` is bound to, in a drive the folder reaches, and what a write of
    /// `kind` about it must still find (`decide_precondition`); the failure for an item with
    /// neither.
    fn find_guarded_item(&self, item: &ItemVersions, kind: WriteKind) -> Result<(CloudItemReference, WritePrecondition), StepOutcome> {
        let unreadable = |what: &str| StepOutcome::Failed(StepFailure::AnswerUnreadable { detail: format!("item {} has {what}", item.local_item_id) });
        let cloud_item = item.cloud_item.clone().ok_or_else(|| unreadable("no item of the cloud"))?;
        self.check_drive(item, &cloud_item)?;
        let precondition = decide_precondition(item, kind).ok_or_else(|| unreadable("no tag to guard a request with"))?;
        Ok((cloud_item, precondition))
    }

    /// Writes what must outlive a crash before the request leaves, in one job of the
    /// store: the temporary name, when `name` is not the name of the item's local place,
    /// and the record of the request, when it is one of one answer.
    async fn remember_before_request(&self, item: &ItemVersions, name: Option<&OsStr>, request: Option<RecordedRequest>) -> Result<(), StepOutcome> {
        let id = item.local_item_id;
        let local_place = item.local.as_ref().and_then(|local| local.place.clone());
        let temporary_name = match (name, local_place) {
            (Some(name), Some(toward)) if toward.name != name => Some(TemporaryName { name: name.to_owned(), toward }),
            _ => None,
        };
        let record = request.map(|request| RequestRecord { item: id, cloud_item: item.cloud_item.clone(), request, sent_at: (self.cloud.clock)() });
        if temporary_name.is_none() && record.is_none() {
            return Ok(());
        }
        self.cloud
            .store
            .call(move |store| {
                if let Some(temporary_name) = &temporary_name {
                    store.step_memory().remember_temporary_name(id, temporary_name)?;
                }
                if let Some(record) = &record {
                    store.step_memory().remember_request_record(record)?;
                }
                Ok(())
            })
            .await
            .map_err(fail_store)
    }

    /// The record of the request of `item` goes: the cloud answered for certain, or what
    /// became of the request was read. A failure of the store is the step's outcome.
    async fn forget_request_record(&self, item: &ItemVersions) -> Result<(), StepOutcome> {
        let id = item.local_item_id;
        self.cloud.store.call(move |store| store.step_memory().forget_request_record(id)).await.map_err(fail_store)
    }

    /// Ends the step with `outcome` after a refusal that is certain: the record goes.
    async fn refuse_for_certain(&self, item: &ItemVersions, outcome: StepOutcome) -> StepOutcome {
        match self.forget_request_record(item).await {
            Ok(()) => outcome,
            Err(store_failure) => store_failure,
        }
    }

    /// What the step does with the fate of its request, read from the cloud. `name` is the name
    /// sent, for a taken name. `is_refused_for_certain`: the request was refused, so an item found
    /// as planned is no request that did not go through but a changed item
    /// (`CloudError::ItemChanged` said so) — but for a new item, where "nothing is there by now"
    /// after a `CloudError::NameTaken` is a name that is free again, tried again. The record goes
    /// with every fate but `WentThrough`, whose commit takes it.
    async fn follow_fate(&self, item: &ItemVersions, fate: LostAnswerFate, name: Option<&OsStr>, is_refused_for_certain: bool, detail: &str) -> RequestAnswer {
        let outcome = match fate {
            LostAnswerFate::WentThrough(confirmed) => return Ok(confirmed),
            LostAnswerFate::DidNotGoThrough if !is_refused_for_certain || name.is_some_and(|_| item.cloud_item.is_none()) => StepOutcome::Refused(StepRefusal::Transient { detail: detail.to_owned() }),
            LostAnswerFate::DidNotGoThrough | LostAnswerFate::ItemChanged => StepOutcome::Refused(StepRefusal::ItemChanged),
            LostAnswerFate::NameHeld { holder_name } => match name {
                Some(name) => describe_name_taken(item, name, holder_name),
                None => StepOutcome::Refused(StepRefusal::ItemChanged),
            },
        };
        Err(self.refuse_for_certain(item, outcome).await)
    }

    /// After a refusal that is certain and that an earlier try of the same step may explain (a
    /// `NameTaken` of a new directory, an `ItemChanged` of a move): one read of what the cloud has,
    /// and the fate followed. A read that fails is the step's outcome, and the record goes: the
    /// request was refused.
    async fn follow_explained_refusal(&self, item: &ItemVersions, request: SentRequest<'_>, name: Option<&OsStr>, detail: &str) -> RequestAnswer {
        match self.lost_answers.read_request_outcome(item, request).await {
            Ok(fate) => self.follow_fate(item, fate, name, true, detail).await,
            Err(failed_read) => Err(self.refuse_for_certain(item, failed_read.into_outcome()).await),
        }
    }

    /// After an answer that says nothing certain: one read of what became of the
    /// request, and the fate followed. When the read says nothing certain either, the
    /// step ends `Transient` and the record STANDS: it keeps the item and its
    /// destination busy until it is settled. A read the cloud refuses for certain will
    /// never say what became of the request: the record goes, and the step answers
    /// `StepRefusal::ItemChanged`, which counts a try and asks for the listing cycle that
    /// brings what the cloud has.
    async fn follow_lost_answer(&self, item: &ItemVersions, request: SentRequest<'_>, name: Option<&OsStr>, detail: String) -> RequestAnswer {
        match self.lost_answers.read_request_outcome(item, request).await {
            Ok(fate) => self.follow_fate(item, fate, name, false, &detail).await,
            Err(FailedRead::NothingCertain(_)) => Err(StepOutcome::Refused(StepRefusal::Transient { detail })),
            Err(FailedRead::RefusedForCertain(outcome)) => {
                tracing::warn!("what became of the request of item {} cannot be read from the cloud ({outcome:?}): a listing is what is left", item.local_item_id);
                Err(self.refuse_for_certain(item, StepOutcome::Refused(StepRefusal::ItemChanged)).await)
            }
        }
    }

    /// What a refusal that needs no second look leaves a step that sends no content to
    /// answer; the record goes. A `NoSpace` of the drive `drive_id` the request went to is
    /// `CloudAccess::refuse_for_space`, with a size of 0.
    async fn refuse_plainly(&self, item: &ItemVersions, drive_id: &k1drive_tree::DriveId, error: &CloudError, not_found: StepRefusal) -> StepOutcome {
        let refusal = match decide_refusal(error) {
            RefusedRequest::NotFound => not_found,
            RefusedRequest::NoSpace => self.cloud.refuse_for_space(&self.cloud_space, drive_id, 0).await,
            RefusedRequest::Settled(refusal) => refusal,
            RefusedRequest::NameExists | RefusedRequest::Changed | RefusedRequest::SessionGone | RefusedRequest::AnswerLost { .. } | RefusedRequest::ContentNotRead(_) => decide_plain_refusal(error),
        };
        self.refuse_for_certain(item, StepOutcome::Refused(refusal)).await
    }

    /// The commit of a step: says that it begins, takes the tree lock, and runs `commit`
    /// in ONE job of the store with the end of the request's record and the reading of
    /// the item's paths for the event. `Err` with the outcome when the step runs no more
    /// (a stop aborted it: nothing is written) and when the store refuses or fails.
    async fn commit_step(&self, item: &ItemVersions, commit: impl FnOnce(&mut TreeStore) -> Result<StepCommitOutcome, TreeError> + Send + 'static) -> Result<CommittedStep, StepOutcome> {
        let id = item.local_item_id;
        if !self.running_steps.begin_commit(id) {
            return Err(StepOutcome::NotRun(StepObstacle::SendingStopped));
        }
        let _tree = self.tree_lock.lock().await;
        self.cloud
            .store
            .call(move |store| {
                let path_before = store.read_items(|items| Ok(items.find_synced_path(id)?.or(items.find_path(id)?)))?;
                let outcome = commit(store)?;
                store.step_memory().forget_request_record(id)?;
                let path_after = store.read_items(|items| items.find_path(id))?;
                Ok(CommittedStep { outcome, path_before, path_after })
            })
            .await
            .map_err(fail_store)
    }

    /// `MakeDirectory`: a directory made here is made in the cloud in `parent` under
    /// `name`.
    ///
    /// Request: `make_directory`, with the id asked for first where the service takes one
    /// (`request_item_id`), which the record keeps and a lost answer is read by. Answer: the
    /// made item's state as a `ConfirmedItem`. `NameTaken`:
    /// one read of the place (`LostAnswers::read_request_outcome` with
    /// `SentRequest::MakeDirectory`): an EMPTY directory there that no row is bound to is this
    /// step's own earlier request, and is adopted (`WentThrough`); another item — a directory with
    /// something in it too: another client's, whose content no row knows — is
    /// `StepRefusal::NameTaken` with the name it has there (`NameHeld`) and the place the step
    /// memory names (the directory of the place of `item.local`, under `name`); nothing there by
    /// now is `StepRefusal::Transient`. `NotFound`: `DirectoryGone`. Commit:
    /// `commit_make_directory(item, parent, name, made)`; then, with no lock,
    /// `ItemContentFiles::mark_made_directory`. Step memory before the request: the record of the
    /// request, and a temporary name, when `name` is one; the commit forgets the tries and a
    /// temporary name the directory was not made under. `RowsChanged`:
    /// `MadeItems::follow_up_new_item`.
    async fn run_make_directory(&self, item: &ItemVersions, parent: &CloudItemReference, name: &OsStr) -> StepOutcome {
        if let Err(outcome) = self.check_drive(item, parent) {
            return outcome;
        }
        let cloud_name = match to_sent_name(name) {
            Ok(cloud_name) => cloud_name,
            Err(refusal) => return StepOutcome::Refused(refusal),
        };
        let drive = self.cloud.drive_of(parent);
        let requested_id = match request_item_id(drive.as_ref()).await {
            Ok(requested_id) => requested_id,
            Err(outcome) => return outcome,
        };
        let recorded = RecordedRequest::MakeDirectory { parent: parent.clone(), name: name.to_owned(), requested_id: requested_id.clone() };
        if let Err(outcome) = self.remember_before_request(item, Some(name), Some(recorded)).await {
            return outcome;
        }
        let request = SentRequest::MakeDirectory { parent, name, requested_id: requested_id.as_ref() };
        let answered = {
            let _slot = self.cloud.pool.acquire(Class::Metadata).await;
            drive.make_directory(&parent.item_id, cloud_name, requested_id.as_ref()).await
        };
        let made = match answered {
            Ok(answer) => match to_confirmed_item(&answer, &self.cloud.drive_id, KnownContent::Nothing) {
                Ok(made) => Ok(Some(made)),
                Err(failure) => self.follow_lost_answer(item, request, Some(name), format!("{failure:?}")).await,
            },
            Err(error) => match decide_refusal(&error) {
                RefusedRequest::NameExists => self.follow_explained_refusal(item, request, Some(name), "nothing holds the name of the new directory in the cloud any more").await,
                RefusedRequest::AnswerLost { detail } => self.follow_lost_answer(item, request, Some(name), detail).await,
                _ => Err(self.refuse_plainly(item, &parent.drive_id, &error, StepRefusal::DirectoryGone).await),
            },
        };
        let made = match made {
            Ok(Some(made)) => made,
            Ok(None) => return self.refuse_for_certain(item, StepOutcome::Failed(StepFailure::AnswerUnreadable { detail: "the cloud answered no directory for the one that was made".to_owned() })).await,
            Err(outcome) => return outcome,
        };
        let (planned, sent_parent, sent_name, committed_item) = (item.clone(), parent.clone(), name.to_owned(), made.clone());
        let committed = match self.commit_step(item, move |store| store.item_store().commit_make_directory(&planned, &sent_parent, &sent_name, &committed_item)).await {
            Ok(committed) => committed,
            Err(outcome) => return outcome,
        };
        match committed.outcome {
            StepCommitOutcome::Written => {
                let (content_files, planned, marked) = (Arc::clone(&self.content_files), item.clone(), made);
                match crate::task_start::blocking(move || content_files.mark_made_directory(&planned, &marked)).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => tracing::warn!("the directory of item {} is not marked with its item id: {error}", item.local_item_id),
                    Err(error) => tracing::warn!("the marking of the directory of item {} ended: {error}", item.local_item_id),
                }
                StepOutcome::Written { events: vec![StepEvent::DirectoryUploaded { path: committed.path_after.unwrap_or_default() }] }
            }
            StepCommitOutcome::RowsChanged => StepOutcome::RowsChanged(self.made_items.follow_up_new_item(item, &made).await),
        }
    }

    /// Opens the content `item` sends, off the runtime.
    async fn open_content(&self, item: &ItemVersions) -> Result<Arc<LocalContentFile>, StepOutcome> {
        let (content_files, planned) = (Arc::clone(&self.content_files), item.clone());
        match crate::task_start::blocking(move || content_files.open_to_send(&planned)).await {
            Ok(Ok(file)) => Ok(Arc::new(file)),
            Ok(Err(trouble)) => Err(to_outcome(trouble)),
            Err(error) => Err(StepOutcome::Failed(StepFailure::Store { detail: format!("the opening of the content of item {} ended: {error}", item.local_item_id) })),
        }
    }

    /// After the commit of an upload was written, with no lock: the file that was sent is
    /// marked, and the bytes counted off the space the cloud has.
    async fn mark_sent_content(&self, item: &ItemVersions, file: &Arc<LocalContentFile>, sent: &SentContent) {
        let (content_files, marked_file, confirmed) = (Arc::clone(&self.content_files), Arc::clone(file), sent.item.clone());
        match crate::task_start::blocking(move || content_files.mark_sent_file(&marked_file, &confirmed)).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!("the file of item {} is not marked as sent: {error}", item.local_item_id),
            Err(error) => tracing::warn!("the marking of the file of item {} ended: {error}", item.local_item_id),
        }
        self.cloud_space.count_uploaded(file.size());
    }

    /// `SendNewFile`: a file made here is sent, with its content, into `parent` under
    /// `name`.
    ///
    /// First the content is opened (`ItemContentFiles::open_to_send`, off the runtime; a
    /// trouble of it is the outcome). Then an item an earlier upload of this item left
    /// with other content is removed, or adopted and committed as the upload
    /// (`ContentUpload::remove_mismatched_item`). Request:
    /// `ContentUpload::send_content` with `ContentTarget::NewFile`. Answer: a
    /// `SentContent`, its hash asked already. `NameTaken` (`SendContentError::NameExists`): the
    /// hash of the file is read (`LocalContentFile::hash`) and
    /// `NameHolders::find_name_holder` asked — the
    /// empty file of this item's own session: the upload goes on; this folder's own empty
    /// file, an abandoned session or another item's session past its end: removed,
    /// cancelled or forgotten, and the request sent once more in
    /// this step; an unknown empty file or another item's live session:
    /// `NameHeldByUploadSession`; the same content there
    /// that no row is bound to: adopted; another item: `NameTaken`, with the place the
    /// step memory names (the directory of the place of `item.local`, under `name`).
    /// `NotFound`: `DirectoryGone`. `NoSpace`: the same, read by the upload.
    /// Commit: `commit_send_new_file(item, parent, name, made, ended_session)` — `parent`
    /// and `name` those of `SentContent::new_file_place`, the place of the session's
    /// empty file when a session was gone on with; `ended_session` the address of the
    /// upload session that sent the content, none for an empty file —, which forgets
    /// that session and the tries; then, with no lock, `ItemContentFiles::mark_sent_file`
    /// and `CloudSpace::count_uploaded`. Step memory
    /// before the request: a temporary name, when `name` is one; the opening and the
    /// session, or the record of an empty file's one request (see `content_upload`).
    /// `RowsChanged`: `MadeItems::follow_up_new_item`; the session stays, and the next try
    /// finds it gone and forgets it (`forget_ended_upload_session`).
    async fn run_send_new_file(&self, item: &ItemVersions, parent: &CloudItemReference, name: &OsStr) -> StepOutcome {
        let id = item.local_item_id;
        if let Err(outcome) = self.check_drive(item, parent) {
            return outcome;
        }
        if let Err(refusal) = to_sent_name(name) {
            return StepOutcome::Refused(refusal);
        }
        let file = match self.open_content(item).await {
            Ok(file) => file,
            Err(outcome) => return outcome,
        };
        let memory = match self.cloud.store.read_items(move |items| items.find_item_memory(id)).await {
            Ok(memory) => memory,
            Err(error) => return fail_store(error),
        };
        if let Err(outcome) = self.remember_before_request(item, Some(name), None).await {
            return outcome;
        }
        let place = NewFilePlace { parent: parent.clone(), name: name.to_owned() };
        let target = ContentTarget::NewFile(place.clone());
        let sent = match self.content_upload.remove_mismatched_item(item, &memory, &file).await {
            Err(outcome) => return outcome,
            Ok(Some(adopted)) => adopted,
            Ok(None) => {
                let mut is_sent_once_more = false;
                loop {
                    match self.content_upload.send_content(item, &target, &file).await {
                        Ok(sent) => break sent,
                        Err(SendContentError::Outcome(outcome)) => return outcome,
                        // A second taken name in the same step: no step asks a third time.
                        Err(SendContentError::NameExists) if is_sent_once_more => return StepOutcome::Refused(StepRefusal::NameHeldByUploadSession),
                        Err(SendContentError::NameExists) => {}
                    }
                    let sent_hash = match hash_content(&file, self.cloud.drive_of(parent).content_hasher()).await {
                        Ok(sent_hash) => sent_hash,
                        Err(outcome) => return outcome,
                    };
                    match self.name_holders.find_name_holder(item, parent, name, Some(&sent_hash), file.size()).await {
                        Err(outcome) => return outcome,
                        Ok(NameHolder::Nobody | NameHolder::OwnSession | NameHolder::AnotherItemsEndedSession { .. } | NameHolder::AbandonedSession(_) | NameHolder::OwnEmptyFile(_)) => is_sent_once_more = true,
                        Ok(NameHolder::AnotherItemsSession | NameHolder::UnknownEmptyFile) => return StepOutcome::Refused(StepRefusal::NameHeldByUploadSession),
                        Ok(NameHolder::OwnEarlierUpload(found)) => break SentContent { item: found, sent_hash, ended_session: None, new_file_place: Some(place.clone()) },
                        Ok(NameHolder::AnotherItem { holder_name }) => return describe_name_taken(item, name, holder_name),
                    }
                }
            }
        };
        let sent_place = sent.new_file_place.clone().unwrap_or(place);
        let (planned, made, ended_session) = (item.clone(), sent.item.clone(), sent.ended_session.clone());
        let committed = match self.commit_step(item, move |store| store.item_store().commit_send_new_file(&planned, &sent_place.parent, &sent_place.name, &made, ended_session.as_ref())).await {
            Ok(committed) => committed,
            Err(outcome) => return outcome,
        };
        match committed.outcome {
            StepCommitOutcome::Written => {
                self.mark_sent_content(item, &file, &sent).await;
                StepOutcome::Written { events: vec![StepEvent::FileUploaded { path: committed.path_after.unwrap_or_default(), size: file.size() }] }
            }
            StepCommitOutcome::RowsChanged => StepOutcome::RowsChanged(self.made_items.follow_up_new_item(item, &sent.item).await),
        }
    }

    /// `SendContent`: the content of a file the cloud has, changed here, is sent into that
    /// item where the cloud has it, guarded.
    ///
    /// The content is opened as for a new file. Guarded by the content tag of what the cloud has
    /// (`confirmed_item::decide_precondition` of `WriteKind::Content`); an item with no
    /// precondition is `StepFailure::AnswerUnreadable`. Request: `ContentUpload::send_content` with
    /// `ContentTarget::ExistingItem { precondition }`. The commit writes to the row that has the
    /// binding at the commit, which after a save-over is another local item id than the step's.
    /// Answer: a `SentContent`. What the upload decides itself and answers as the outcome:
    /// `ItemChanged` — the hash sent, there already, is this step's own earlier upload and is
    /// answered as sent; anything else is `ItemChanged`, and the next plan has the case as rows —,
    /// `NotFound` `ItemGone`, `NoSpace` the same. Commit: `commit_send_content(item, sent,
    /// ended_session)`, which forgets the session it is told ended and the tries; then
    /// `mark_sent_file` and `CloudSpace::count_uploaded`. `RowsChanged` — the versions changed, no
    /// row has the binding any more, or a second `SendContent` of the same item committed first: a
    /// listing cycle is asked for.
    async fn run_send_content(&self, item: &ItemVersions) -> StepOutcome {
        let precondition = match self.find_guarded_item(item, WriteKind::Content) {
            Ok((_, precondition)) => precondition,
            Err(outcome) => return outcome,
        };
        let file = match self.open_content(item).await {
            Ok(file) => file,
            Err(outcome) => return outcome,
        };
        let sent = match self.content_upload.send_content(item, &ContentTarget::ExistingItem { precondition }, &file).await {
            Ok(sent) => sent,
            Err(SendContentError::Outcome(outcome)) => return outcome,
            // No place is named for an existing item: the upload answers this itself.
            Err(SendContentError::NameExists) => return StepOutcome::Refused(StepRefusal::ItemChanged),
        };
        let (planned, confirmed, ended_session) = (item.clone(), sent.item.clone(), sent.ended_session.clone());
        let committed = match self.commit_step(item, move |store| store.item_store().commit_send_content(&planned, &confirmed, ended_session.as_ref())).await {
            Ok(committed) => committed,
            Err(outcome) => return outcome,
        };
        match committed.outcome {
            StepCommitOutcome::Written => {
                self.mark_sent_content(item, &file, &sent).await;
                StepOutcome::Written { events: vec![StepEvent::FileUploaded { path: committed.path_after.unwrap_or_default(), size: file.size() }] }
            }
            StepCommitOutcome::RowsChanged => StepOutcome::RowsChanged(RowsChangedFollowUp::CycleWanted),
        }
    }

    /// `SendMove`: a move or a rename made here is sent, guarded: the item goes into
    /// `parent` under `name`, the local name or a temporary one.
    ///
    /// Step memory before the request: the record of the request, and, when `name` is a temporary
    /// name, `remember_temporary_name`. Request: `move_item` with only what differs from where the
    /// row says the cloud has the item (`item.cloud`'s place): the name the cloud is to store
    /// (`to_stored_name`) when that place's is not `name`, the
    /// directory when the row bound to `parent` (`ItemReader::find_bound_item`, in the read before
    /// the request) is not that place's directory. When neither differs nothing is sent — the item
    /// is there already, an answer lost and the rows merged since —: the item is read (`read_item`)
    /// and committed as it is; one that cannot be read as an item is `ItemChanged`, for a listing to
    /// bring. An item with no guard is `StepFailure::AnswerUnreadable`. Answer:
    /// the item's state as a `ConfirmedItem`: the name the cloud stored. `NameTaken`: `NameTaken`
    /// with the holder's name as the cloud spells it (`NameHolders::find_holder_name`, of the
    /// name sent, or of the one the cloud keeps where none is, `name_in_cloud`) and the
    /// place the step memory names (the directory of the place of `item.local`, under `name`);
    /// `Transient` when nothing holds the name by now. `ItemChanged`: the item is read once
    /// (`LostAnswers::read_request_outcome` with `SentRequest::SendMove`): there already under the
    /// place sent is this step's own earlier request and is adopted; anything else is
    /// `ItemChanged`. `NotFound`: `ItemGone`, also when it is the directory sent into that is gone,
    /// which the cloud answers alike: both ask for a cycle. Commit: `commit_send_move(item, parent,
    /// name, moved)`, which forgets the tries and the temporary name when the confirmed place is
    /// the one it led to. `RowsChanged` — also when the directory sent into has no cloud version
    /// any more: a listing cycle is asked for.
    async fn run_send_move(&self, item: &ItemVersions, parent: &CloudItemReference, name: &OsStr) -> StepOutcome {
        let (cloud_item, precondition) = match self.find_guarded_item(item, WriteKind::Item) {
            Ok(guarded) => guarded,
            Err(outcome) => return outcome,
        };
        if let Err(outcome) = self.check_drive(item, parent) {
            return outcome;
        }
        // The service moves nothing across drives.
        if parent.drive_id != cloud_item.drive_id {
            return StepOutcome::Failed(StepFailure::AnswerUnreadable { detail: format!("item {} is moved into a directory of another drive", item.local_item_id) });
        }
        let name_here = match to_sent_name(name) {
            Ok(name_here) => name_here,
            Err(refusal) => return StepOutcome::Refused(refusal),
        };
        let (bound, moved_item) = (parent.clone(), item.local_item_id);
        let read = self.cloud.store.read_items(move |items| Ok((items.find_bound_item(&bound)?.map(|row| row.local_item_id), items.find_item(moved_item)?)));
        let (parent_row, row) = match read.await {
            Ok(read) => read,
            Err(error) => return fail_store(error),
        };
        let cloud_place = item.cloud.as_ref().and_then(|cloud| cloud.place.as_ref());
        let is_name_other = cloud_place.is_none_or(|place| place.name != name);
        let sent_name = is_name_other.then(|| to_stored_name(row.as_ref(), name_here).to_owned());
        let is_directory_other = match (cloud_place, parent_row) {
            (Some(place), Some(parent_row)) => place.parent_local_item_id != parent_row,
            _ => true,
        };
        let moved = if !is_name_other && !is_directory_other {
            // The item is there already: nothing is sent, and it is committed as it is.
            if let Err(outcome) = self.remember_before_request(item, Some(name), None).await {
                return outcome;
            }
            let read = {
                let _slot = self.cloud.pool.acquire(Class::Metadata).await;
                self.cloud.drive_of(&cloud_item).read_item(&cloud_item.item_id).await
            };
            match read {
                Ok(answer) => to_confirmed_item(&answer, &self.cloud.drive_id, KnownContent::of_moved(item)).map(Some).map_err(|failure| {
                    // Read again it answers the same, as after a lost answer ([`follow_lost_answer`](Self::follow_lost_answer)).
                    tracing::warn!("where the cloud has item {} cannot be read ({failure:?}): a listing is what is left", item.local_item_id);
                    StepOutcome::Refused(StepRefusal::ItemChanged)
                }),
                Err(CloudError::NotFound) => Err(StepOutcome::Refused(StepRefusal::ItemGone)),
                Err(error) => Err(StepOutcome::Refused(decide_read_refusal(error))),
            }
        } else {
            let recorded = RecordedRequest::SendMove { parent: parent.clone(), name: name.to_owned() };
            if let Err(outcome) = self.remember_before_request(item, Some(name), Some(recorded)).await {
                return outcome;
            }
            let request = SentRequest::SendMove { parent, name };
            let change = ItemMove { name: sent_name.clone(), parent: is_directory_other.then(|| parent.item_id.clone()), mtime: None };
            let answered = {
                let _slot = self.cloud.pool.acquire(Class::Metadata).await;
                self.cloud.drive_of(&cloud_item).move_item(&cloud_item.item_id, &change, &precondition).await
            };
            match answered {
                Ok(answer) => match to_confirmed_item(&answer, &self.cloud.drive_id, KnownContent::of_moved(item)) {
                    Ok(moved) => Ok(Some(moved)),
                    Err(failure) => self.follow_lost_answer(item, request, None, format!("{failure:?}")).await,
                },
                Err(error) => match decide_refusal(&error) {
                    RefusedRequest::NameExists => {
                        // A move that sends no name keeps the one the cloud has.
                        let stored_name = sent_name.map(std::ffi::OsString::from).or_else(|| row.as_ref().and_then(k1drive_tree::name_in_cloud)).unwrap_or_else(|| name.to_owned());
                        let outcome = match self.name_holders.find_holder_name(parent, &stored_name).await {
                            Ok(Some(holder_name)) => describe_name_taken(item, name, holder_name),
                            Ok(None) => StepOutcome::Refused(StepRefusal::Transient { detail: "nothing holds the name the item is moved to in the cloud any more".to_owned() }),
                            Err(outcome) => outcome,
                        };
                        Err(self.refuse_for_certain(item, outcome).await)
                    }
                    RefusedRequest::Changed => self.follow_explained_refusal(item, request, None, "the item changed in the cloud").await,
                    RefusedRequest::AnswerLost { detail } => self.follow_lost_answer(item, request, None, detail).await,
                    _ => Err(self.refuse_plainly(item, &parent.drive_id, &error, StepRefusal::ItemGone).await),
                },
            }
        };
        let moved = match moved {
            Ok(Some(moved)) => moved,
            Ok(None) => return self.refuse_for_certain(item, StepOutcome::Refused(StepRefusal::ItemGone)).await,
            Err(outcome) => return outcome,
        };
        let (planned, sent_parent, sent_under) = (item.clone(), parent.clone(), name.to_owned());
        let committed = match self.commit_step(item, move |store| store.item_store().commit_send_move(&planned, &sent_parent, &sent_under, &moved)).await {
            Ok(committed) => committed,
            Err(outcome) => return outcome,
        };
        match committed.outcome {
            StepCommitOutcome::Written => StepOutcome::Written { events: vec![StepEvent::CloudMoved { path: committed.path_after.unwrap_or_default(), former_path: committed.path_before }] },
            StepCommitOutcome::RowsChanged => StepOutcome::RowsChanged(RowsChangedFollowUp::CycleWanted),
        }
    }

    /// What a removal's request leaves the step: `Ok` when the item is gone in the cloud —
    /// removed, found gone (`NotFound` is a confirmation), or read as gone after a lost
    /// answer —, else the outcome. A `CloudError::ItemChanged` is `ItemChanged`.
    async fn follow_removal_answer(&self, item: &ItemVersions, answered: Result<(), CloudError>) -> Result<(), StepOutcome> {
        let error = match answered {
            Ok(()) | Err(CloudError::NotFound) => return Ok(()),
            Err(error) => error,
        };
        match decide_refusal(&error) {
            RefusedRequest::AnswerLost { detail } => match self.follow_lost_answer(item, SentRequest::SendRemoval, None, detail).await? {
                None => Ok(()),
                // A removal confirms no item: read as one that did not go through.
                Some(_) => Err(self.refuse_for_certain(item, StepOutcome::Refused(StepRefusal::ItemChanged)).await),
            },
            RefusedRequest::Changed => Err(self.refuse_for_certain(item, StepOutcome::Refused(StepRefusal::ItemChanged)).await),
            _ => {
                let drive_id = item.cloud_item.as_ref().map_or(&self.cloud.drive_id, |cloud_item| &cloud_item.drive_id);
                Err(self.refuse_plainly(item, drive_id, &error, StepRefusal::ItemGone).await)
            }
        }
    }

    /// `SendFileRemoval`: the removal of a file that was removed here is sent, guarded.
    ///
    /// Request: `remove_item`, on record before it leaves. An item with no guard is
    /// `StepFailure::AnswerUnreadable`. Answer: nothing. `NotFound` is a confirmation: the item is
    /// gone. `ItemChanged`: the same; the next plan has "the cloud changed its content: the item
    /// comes back" or "only moved it: the removal is sent" as rows, with the item tag a listing
    /// wrote. Commit: `commit_send_file_removal(item)`, which forgets what was kept for the
    /// request. `RowsChanged`: a listing cycle is asked for.
    async fn run_send_file_removal(&self, item: &ItemVersions) -> StepOutcome {
        let (cloud_item, precondition) = match self.find_guarded_item(item, WriteKind::Item) {
            Ok(guarded) => guarded,
            Err(outcome) => return outcome,
        };
        if let Err(outcome) = self.remember_before_request(item, None, Some(RecordedRequest::SendFileRemoval)).await {
            return outcome;
        }
        let answered = {
            let _slot = self.cloud.pool.acquire(Class::Metadata).await;
            self.cloud.drive_of(&cloud_item).remove_item(&cloud_item.item_id, &precondition).await
        };
        if let Err(outcome) = self.follow_removal_answer(item, answered).await {
            return outcome;
        }
        let planned = item.clone();
        let committed = match self.commit_step(item, move |store| store.item_store().commit_send_file_removal(&planned)).await {
            Ok(committed) => committed,
            Err(outcome) => return outcome,
        };
        match committed.outcome {
            StepCommitOutcome::Written => StepOutcome::Written { events: vec![StepEvent::CloudDeleted { path: committed.path_before.unwrap_or_default() }] },
            StepCommitOutcome::RowsChanged => StepOutcome::RowsChanged(RowsChangedFollowUp::CycleWanted),
        }
    }

    /// `SendDirectoryRemoval`: the removal of a directory is sent, with no guard, as one
    /// removal of all the cloud has in it.
    ///
    /// Request: `remove_directory`. `NotFound` is a confirmation. BEFORE the request
    /// leaves, under the tree lock, in one job of the store:
    /// `ItemStore::can_directory_removal_be_sent(item,
    /// below, items_with_running_step, destinations_of_running_steps)`, the two sets as
    /// the plan is given them and with nothing taken out — `RunningSteps::list_items`
    /// and the items of the request records that stand
    /// (`ItemReader::list_request_records`), and the rows bound to
    /// `RunningSteps::list_destinations` and to the destinations of those records
    /// (`ItemReader::find_bound_item` of each, as `plan_input.rs` resolves them), both
    /// read under the lock: every item a request not
    /// settled yet is about, and every directory such a request sends an item into, a
    /// request whose answer was lost among them, by its record; the
    /// store leaves this step's own request out itself; when it
    /// answers no, nothing is sent and the step ends `RowsChanged(Nothing)` — an
    /// unguarded removal takes all the cloud has in the directory, and it is sent only
    /// while the rows still say that all of it was shown here and removed here, no
    /// listing is under way and no request not settled is about any of it. When it
    /// answers yes, the record of this removal is written in the same job. The lock is
    /// let go before the request.
    /// Commit: `commit_send_directory_removal(item, below)`, which asks the same of
    /// the rows alone. `RowsChanged`: the directory is gone in the cloud with what the rows
    /// still say it has: a listing cycle is asked for.
    async fn run_send_directory_removal(&self, item: &ItemVersions, below: &[ItemVersions]) -> StepOutcome {
        let id = item.local_item_id;
        let Some(cloud_item) = item.cloud_item.clone() else {
            return StepOutcome::Failed(StepFailure::AnswerUnreadable { detail: format!("item {id} has no item of the cloud to remove") });
        };
        if let Err(outcome) = self.check_drive(item, &cloud_item) {
            return outcome;
        }
        let can_be_sent = {
            let _tree = self.tree_lock.lock().await;
            let (mut busy_items, mut destinations) = (self.running_steps.list_items(), self.running_steps.list_destinations());
            let (planned, planned_below) = (item.clone(), below.to_vec());
            let record = RequestRecord { item: id, cloud_item: Some(cloud_item.clone()), request: RecordedRequest::SendDirectoryRemoval, sent_at: (self.cloud.clock)() };
            self.cloud
                .store
                .call(move |store| {
                    let destination_rows = store.read_items(|items| {
                        // The requests on record are not settled either, whether their step runs or not; this removal's own has none yet.
                        for standing in items.list_request_records(usize::MAX)? {
                            destinations.extend(standing.request.destination().cloned());
                            busy_items.insert(standing.item);
                        }
                        let mut destination_rows: BTreeSet<LocalItemId> = BTreeSet::new();
                        for destination in &destinations {
                            destination_rows.extend(items.find_bound_item(destination)?.map(|row| row.local_item_id));
                        }
                        Ok(destination_rows)
                    })?;
                    let can_be_sent = store.item_store().can_directory_removal_be_sent(&planned, &planned_below, &busy_items, &destination_rows)?;
                    if can_be_sent {
                        store.step_memory().remember_request_record(&record)?;
                    }
                    Ok(can_be_sent)
                })
                .await
        };
        match can_be_sent {
            Ok(true) => {}
            Ok(false) => return StepOutcome::RowsChanged(RowsChangedFollowUp::Nothing),
            Err(error) => return fail_store(error),
        }
        let answered = {
            let _slot = self.cloud.pool.acquire(Class::Metadata).await;
            self.cloud.drive_of(&cloud_item).remove_directory(&cloud_item.item_id).await
        };
        if let Err(outcome) = self.follow_removal_answer(item, answered).await {
            return outcome;
        }
        let (planned, planned_below) = (item.clone(), below.to_vec());
        let committed = match self.commit_step(item, move |store| store.item_store().commit_send_directory_removal(&planned, &planned_below)).await {
            Ok(committed) => committed,
            Err(outcome) => return outcome,
        };
        match committed.outcome {
            StepCommitOutcome::Written => StepOutcome::Written { events: vec![StepEvent::CloudDeleted { path: committed.path_before.unwrap_or_default() }] },
            StepCommitOutcome::RowsChanged => StepOutcome::RowsChanged(RowsChangedFollowUp::CycleWanted),
        }
    }

    /// `SendShortcutRemoval`: the removal of a shortcut is sent, with no guard: it removes
    /// the shortcut from the account's files and nothing of the shared folder it points to
    /// (`docs/design/shared-folders.md` §3.5).
    ///
    /// Request: `remove_directory` of the shortcut, in the account's drive, on record before it
    /// leaves. `NotFound` is a confirmation. Commit: `commit_send_shortcut_removal(item)`,
    /// which forgets what the rows say is below the shortcut. `RowsChanged`: a listing cycle
    /// is asked for.
    async fn run_send_shortcut_removal(&self, item: &ItemVersions) -> StepOutcome {
        let id = item.local_item_id;
        let Some(cloud_item) = item.cloud_item.clone() else {
            return StepOutcome::Failed(StepFailure::AnswerUnreadable { detail: format!("item {id} has no item of the cloud to remove") });
        };
        if let Err(outcome) = self.check_drive(item, &cloud_item) {
            return outcome;
        }
        if let Err(outcome) = self.remember_before_request(item, None, Some(RecordedRequest::SendShortcutRemoval)).await {
            return outcome;
        }
        let answered = {
            let _slot = self.cloud.pool.acquire(Class::Metadata).await;
            self.cloud.drive_of(&cloud_item).remove_directory(&cloud_item.item_id).await
        };
        if let Err(outcome) = self.follow_removal_answer(item, answered).await {
            return outcome;
        }
        let planned = item.clone();
        let committed = match self.commit_step(item, move |store| store.item_store().commit_send_shortcut_removal(&planned)).await {
            Ok(committed) => committed,
            Err(outcome) => return outcome,
        };
        match committed.outcome {
            StepCommitOutcome::Written => StepOutcome::Written { events: vec![StepEvent::CloudDeleted { path: committed.path_before.unwrap_or_default() }] },
            StepCommitOutcome::RowsChanged => StepOutcome::RowsChanged(RowsChangedFollowUp::CycleWanted),
        }
    }
}


/// The id a new item is asked to be made with, where the service takes one
/// (`CloudDrive::request_item_id`; none, with no request, where it does not): asked before
/// the request is on record, which keeps it, so that a lost answer is read by it. A refusal
/// is the step's, as a read's. No slot of the pool is taken: most calls send no request
/// (OneDrive's none, Google's one in ten, which asks for ids in tens).
async fn request_item_id(drive: &dyn CloudDrive) -> Result<Option<CloudItemId>, StepOutcome> {
    drive.request_item_id().await.map_err(|error| StepOutcome::Refused(decide_read_refusal(error)))
}
#[cfg(test)]
pub(in crate::cloud_steps) mod tests;
