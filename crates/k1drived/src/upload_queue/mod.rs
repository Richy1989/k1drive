//! What the bus says of what waits and what was left out
//! (`io.github.kartas39.K1Drive.UploadQueue`, `Transfers.Uploads`, the folder's `Skipped()`): pure
//! functions of the three sources of `docs/design/writes.md` §7 — the plan's answer for each unsent item,
//! what the steps remember, and the state of the sending as a whole.
//!
//! **State owned:** none. The functions below the line "thin" read the sources and call
//! the pure ones; nothing here keeps a sum. What the properties of the bus are read from
//! is the folder's state (`SyncSnapshot::upload_queue`), which [`publish_queue_status`] writes
//! (through `write_queue_status`, the one writer of its counts and uploads) and nothing
//! else does but the stop ([`publish_stopped_queue`]). The uploads `Transfers.Uploads`
//! listed ([`listed_uploads::ListedUploads`]) are beside it: noted by the one writer, held
//! by the plan's task.
//!
//! **One answer is of two moments, and no more.** The plan's answers
//! (`PublishedPlan::list_answers`) and the running steps (`RunningSteps::list_steps`) are
//! taken once, before the read, and given to the readers as values; the rows and the step
//! memory are then read in ONE read closure of the store's reading connection
//! (`Store::read_items`), which locks nothing and waits for no writer. So the answers are
//! those of the last plan, which may be older than the rows: an answered item whose row
//! agrees by now is no entry, one whose row changed since is described by the answer it
//! had, and the plan that the change woke publishes the next. Every list is by local item
//! id, so no item is in one answer twice.
//!
//! **Which removals wait for the person's answer** in the shared folders the rows alone say
//! (`ItemReader::list_removals_to_confirm`), never the plan's answers: the plan may not have been
//! given the item yet, or have answered before the person did, or say first what else the
//! removal waits for. An entry's answer is made so as it is read ([`decide_entry_answer`]), so
//! the rows, the lists, `BlockedCount` and `RemovalsToConfirm` count the same removals, and the
//! blocked less the removals are the changes that can't upload.
//!
//! **Answers for:** the members of `io.github.kartas39.K1Drive.UploadQueue` as `dbus/` defines them,
//! their row types (`k1drive_dbus::rows`) and every word they carry.
//!
//! **Not here:** `Folder.Refresh()` is `SyncTasks::refresh` (`sync_tasks::stop_order`),
//! which wakes the plan with `WakeCause::RefreshAsked` — the plan's task makes every
//! next try due on that cause, and forgets what the cloud refused as not allowed.
//!
//! **With no running sync** (it could not start, the folder was taken down, a change of
//! the folder is under way) the answers are read from the store alone: the published
//! answers and the running steps are empty, and what holds sending and whether the cloud
//! is full are not known ([`describe_stopped_sync`]). Every unsent item is then an entry
//! that reads `waiting`, but what the memory keeps as refused and the removals that wait for
//! the person's answer, which read `blocked`; the properties are empty, as the stop
//! published them ([`publish_stopped_queue`]).
//!
//! **Called from below and from above.** The plan's task publishes the properties
//! ([`publish_queue_status`], with its parts as [`UploadQueueParts`]: this directory is
//! before `sync_plan_task` in the layer order); the owner of the folder's state answers
//! the methods of the bus. `io.github.kartas39.K1Drive.Conflicts`
//! reads the conflict record. The interface has no member that drops one unsent change
//! or chooses a side of a conflict.
//!
//! **The counts** are over every unsent item, the plan's answers over the items the last
//! plan was given. `PendingCount`/`Bytes` begin as one sum of the store (`count_unsent`);
//! what the steps remember as refused for good or for space is counted from the memory's
//! own lists, over every item; what the plan alone knows (a name the cloud cannot hold, a
//! wait for space while the cloud is full, an item it leaves out) from the answers; the
//! removals that wait for the person's answer from the rows, given to the plan or not. An
//! item is counted once: an answered
//! item the memory lists too is the memory's. An item beyond the plan's reach counts as
//! pending until the plan reaches it; the plan is given the unsent items oldest first, so
//! what was refused is among the first it is given.
//!
//! **Cost.** `Changes(limit)`: `limit` rows by the index of what is unsent, with a keyed
//! read of the memory and a path each; `Changes(0)` reads every unsent row. The
//! counts: one sum over that index, the memory's two lists of refusals whole (an index
//! each, as many rows as are refused), the removals that wait for an answer (the walk of
//! `ItemReader::list_removals_to_confirm`, which every reader here makes once), and a keyed
//! read of the row and the memory per item the last plan was given — no path. They are read
//! once per plan, not per call of the bus. The summaries: the same without the sum, and the paths of the files listed.
//!
//! **Tested without the rest**, a test per state and per word (`k1drivectl`'s
//! `text/uploads/tests.rs` hold the words too):
// test: an_unbound_directory_is_mkdir_an_unbound_file_create
// test: a_changed_content_is_update_also_when_the_item_was_moved_too
// test: a_place_that_differs_alone_is_move_and_no_local_version_is_delete
// test: a_running_step_is_running_with_its_bytes
// test: a_wait_until_a_time_is_retry_when_a_failed_try_is_remembered_and_waiting_otherwise
// test: an_item_refused_for_good_is_blocked_whatever_its_reasons_group
// test: every_entry_that_is_not_blocked_is_paused_while_the_account_is
// test: a_change_that_sends_content_waits_for_space_while_cloud_is_full
// test: an_item_the_last_plan_was_not_given_is_ready_or_what_the_memory_says
// test: the_counts_are_the_stores_sum_less_what_the_memory_and_the_answers_take_out
// test: an_item_the_memory_and_the_answers_both_refuse_is_counted_once
// test: the_summary_groups_what_is_kept_back_by_reason_in_the_groups_order
// test: what_is_not_uploaded_is_listed_per_file_with_its_reason
// test: a_running_upload_is_shown_under_its_items_path
// test: an_item_not_shown_that_is_still_here_says_its_path_and_what_keeps_it
// test: an_item_with_no_stamp_or_that_agrees_has_no_kind
// test: the_words_of_the_bus_are_todays
// test: every_answer_of_the_plan_has_its_word_and_its_reason
// test: an_item_the_plan_leaves_out_is_no_entry
// test: a_row_says_the_stamp_the_full_path_and_how_far_a_kept_session_got
// test: what_is_unsent_in_a_read_only_folder_or_with_no_sync_waits
// test: what_is_kept_back_is_what_needs_the_user_or_waits_with_a_reason
// test: a_pause_changes_neither_what_is_kept_back_nor_the_counts
// test: changes_lists_every_unsent_item_once_in_its_state_oldest_first
// test: the_counts_agree_with_the_rows_of_changes
// test: what_is_kept_back_agrees_with_the_rows_and_the_counts
// test: a_pause_is_the_word_of_a_row_and_nothing_else
// test: with_no_running_sync_every_unsent_item_waits_but_what_the_memory_refuses
// test: an_entry_with_no_path_is_in_no_row
// test: the_uploads_are_the_running_steps_that_send_content_under_their_paths
// test: a_folder_that_shows_all_of_cloud_has_no_row_of_what_is_not_shown
// test: the_properties_are_written_by_the_one_writer_and_emptied_at_a_stop
// test: the_note_is_that_of_a_throttle_or_of_an_account_that_may_not_write
// test: the_queues_status_is_published_from_the_rows_the_answers_and_the_running_uploads
// test: the_removals_that_wait_for_an_answer_are_published_by_shared_folder
// test: a_removal_waits_for_the_answer_as_the_rows_say_whatever_the_plan_answered
// test: right_after_a_start_the_removals_to_answer_are_counted_beside_what_is_blocked
// test: removals_below_a_directory_that_waits_for_an_item_still_shown_are_counted_beside_what_is_blocked
// test: a_confirmed_directory_above_a_removal_to_answer_is_not_counted_as_blocked

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use k1drive_dbus::rows::{Change, KeptBack, KeptBackFiles, KeptBackReason, NotInFolder, RemovalsToConfirm, Transfer};
use k1drive_tree::{ContentVersion, Group, Item, ItemKind, ItemMemory, ItemNotShown, ItemReader, LocalItemId, Reason, RemovalToConfirm, Store, TreeError, UnsentTotal, WaitReason, WaitsFor, READ_ONLY_FOLDER};

use crate::sync_parts::published_plan::{decide_is_shown_blocked, ItemAnswer, PublishedPlan};
use crate::sync_parts::running_steps::{RunningStep, RunningSteps, StepClass};
use crate::status::snapshot::{SyncStateHandle, UploadQueueNote};
use crate::sync_parts::cloud_space::CloudSpace;
use crate::sync_parts::sending_holds::{SendingHold, SendingHolds};

/// The uploads listed whose end is not told yet.
pub(crate) mod listed_uploads;

use listed_uploads::ListedUploads;

/// What of an item is unsent, in the five words of `Changes()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnsentKind {
    Mkdir,
    Create,
    Update,
    Move,
    Delete,
}

impl UnsentKind {
    /// The word on the bus: `mkdir`, `create`, `update`, `move`, `delete`.
    pub fn as_str(self) -> &'static str {
        match self {
            UnsentKind::Mkdir => "mkdir",
            UnsentKind::Create => "create",
            UnsentKind::Update => "update",
            UnsentKind::Move => "move",
            UnsentKind::Delete => "delete",
        }
    }

    /// Whether sending it sends a file's content: `Create` and `Update`.
    pub(crate) fn sends_content(self) -> bool {
        matches!(self, UnsentKind::Create | UnsentKind::Update)
    }
}

/// What of `item` is unsent; the first that holds: no local version, `Delete`; no synced
/// place (nothing was agreed on yet, with a binding or without) and a directory, `Mkdir`;
/// no synced place and a file, `Create`; a file whose local content is not the synced one,
/// `Update` (also when the place differs too: one entry); a local place that is
/// not the synced one, `Move`. `None` for an item with no stamp `unsent_since`, and for
/// one none of these holds for. Pure.
///
/// An item with a stamp for which this answers `None` is no entry, for every function
/// below: it is in no list, no summary and none of the counts made from the answers, and
/// it stays in `pending`, where the store's sum counted it.
pub(crate) fn decide_unsent_kind(item: &Item) -> Option<UnsentKind> {
    item.unsent_since?;
    let Some(local) = &item.local else { return Some(UnsentKind::Delete) };
    let Some(synced_place) = &item.synced_place else {
        return Some(match item.kind {
            ItemKind::Directory => UnsentKind::Mkdir,
            ItemKind::File => UnsentKind::Create,
        });
    };
    if item.kind == ItemKind::File && local.content != item.synced_content {
        return Some(UnsentKind::Update);
    }
    (local.place.as_ref() != Some(synced_place)).then_some(UnsentKind::Move)
}

/// An entry's state, in the six words of `Changes()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueueState {
    Ready,
    Running,
    Retry,
    Waiting,
    Blocked,
    Paused,
}

impl QueueState {
    /// The word on the bus: `ready`, `running`, `retry`, `waiting`, `blocked`, `paused`.
    pub fn as_str(self) -> &'static str {
        match self {
            QueueState::Ready => "ready",
            QueueState::Running => "running",
            QueueState::Retry => "retry",
            QueueState::Waiting => "waiting",
            QueueState::Blocked => "blocked",
            QueueState::Paused => "paused",
        }
    }
}

/// The state of the sending as a whole, as an entry is described under it: read once per
/// answer of the bus ([`read_queue_conditions`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueConditions {
    /// The hold that is shown (`SendingHolds::find`): the first that holds. The entries
    /// read `paused` while it is `SendingHold::Paused`, and under no other hold: while
    /// the account is signed out, may not write, is throttled or has not ended its first
    /// listing, each entry keeps its own word and the folder's state says the hold.
    pub(crate) hold: Option<SendingHold>,
    pub(crate) is_cloud_full: bool,
    /// Whether a sync runs. False: `hold` and `is_cloud_full` are not known (`None`
    /// and `false`), and say nothing ([`describe_stopped_sync`]).
    pub(crate) is_sync_running: bool,
}

/// The conditions of a folder whose sync does not run: no hold known, the cloud not known
/// to be full, `is_sync_running` false. What the owner gives the readers in place of
/// [`read_queue_conditions`] when it has no `SendingHolds` and no `CloudSpace` to ask,
/// with empty answers and no running step. Pure.
pub(crate) fn describe_stopped_sync() -> QueueConditions {
    QueueConditions { hold: None, is_cloud_full: false, is_sync_running: false }
}

/// An unsent item with the sources read for it. It has no path: the counts need none,
/// and what lists files reads the paths of those it lists ([`read_entry_paths`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsentEntry {
    pub(crate) item: Item,
    /// `None` for an item the last plan was not given. Of a removal that waits for the
    /// person's answer, what the rows say ([`decide_entry_answer`]).
    pub(crate) answer: Option<ItemAnswer>,
    /// The step that runs for it, when one does: the step the item is of, or one that
    /// carries its row (`RunningStep::other_items`).
    pub(crate) running: Option<RunningStep>,
    /// What the steps remember of it that its row still says
    /// (`ItemReader::find_item_memory`).
    pub(crate) memory: ItemMemory,
}

/// The answer of a removal that waits for the person's answer.
const REMOVAL_TO_CONFIRM: ItemAnswer = ItemAnswer::Waiting(WaitReason::User(Reason::RemovalNotConfirmed));

/// The answer an entry has, of `answer`, the last plan's, and `is_removal_to_confirm`, whether
/// the rows say the item is a removal that waits for the person's answer. Pure. Such a removal
/// waits for that answer, whatever the plan said of it. One of which the plan said so and the
/// rows no more was answered since: it is as one the last plan was not given. Any other has the
/// plan's.
pub(crate) fn decide_entry_answer(answer: Option<ItemAnswer>, is_removal_to_confirm: bool) -> Option<ItemAnswer> {
    if is_removal_to_confirm {
        return Some(REMOVAL_TO_CONFIRM);
    }
    answer.filter(|answer| *answer != REMOVAL_TO_CONFIRM)
}

/// The state of one entry; `None` for an item the plan leaves out
/// (`ItemAnswer::Excluded`), which is no entry at all. Pure. The first that holds:
///
/// - `blocked`, by the one rule the emblem goes by too
///   (`sync_parts::published_plan::decide_is_shown_blocked`), which is: the memory keeps a refusal for good of it (`entry.memory.refusal`), given
///   to the last plan or not, and whatever the group of its reason — this comes before
///   the rule of the group: the cloud's `NotAllowed` is of the group `waiting`, and the
///   plan answers it with the same `WaitReason::User(NotAllowed(..))` as a read-only
///   folder's wait, which the memory alone tells apart; or the answer is
///   `WaitReason::User(reason)` with a reason that neither waits for space
///   (`Reason::waits_for_space`) nor is of the group `waiting` (`Reason::group`);
/// - `waiting`, never `blocked`: `WaitReason::StartUpCheck` (the
///   reason says "could not be read on disk") and `ItemAnswer::Fault` ("being checked");
/// - `waiting`, with the reason that the folder is read-only: `sending.hold` is
///   `SendingHold::FolderReadOnly` — what was unsent at a forced switch stays here and
///   is neither blocked nor lost; and every entry while `sending.is_sync_running` is
///   false;
/// - `paused`: `sending.hold` is `SendingHold::Paused`, whatever else the entry would say,
///   a running step among it;
/// - `running`: a step runs for it (`entry.running`);
/// - `retry`: the answer is `WaitReason::Time` and the memory keeps failed tries
///   (`ItemMemory::failed_tries`);
/// - `waiting`: any other `WaitReason::Time` (the quiet time, the next try of a step
///   towards the folder); `WaitReason::User(reason)` with a reason of the group
///   `waiting` (a file open for writing, a directory the cloud does not have, a read-only
///   folder); `AnotherItem`, `ItemNotGiven`, `RunningStep` with no step found, `Listing`,
///   `ItemsInDirectoryNotGiven`;
/// - `ready`: a planned step of any class; a wait for the user whose reason waits for
///   space (`WaitingForSpace`, `TooBig`), which is kept back and stays in its place;
///   and an item the last plan was not given.
pub(crate) fn decide_queue_state(entry: &UnsentEntry, sending: &QueueConditions) -> Option<QueueState> {
    let answer = entry.answer.as_ref();
    if matches!(answer, Some(ItemAnswer::Excluded(_))) {
        return None;
    }
    if decide_is_shown_blocked(answer, entry.memory.refusal.is_some()) {
        return Some(QueueState::Blocked);
    }
    if matches!(answer, Some(ItemAnswer::Waiting(WaitReason::StartUpCheck) | ItemAnswer::Fault(_))) {
        return Some(QueueState::Waiting);
    }
    if !sending.is_sync_running || sending.hold == Some(SendingHold::FolderReadOnly) {
        return Some(QueueState::Waiting);
    }
    if matches!(sending.hold, Some(SendingHold::Paused { .. })) {
        return Some(QueueState::Paused);
    }
    if entry.running.is_some() {
        return Some(QueueState::Running);
    }
    Some(match answer {
        Some(ItemAnswer::Waiting(WaitReason::Time { .. })) if entry.memory.failed_tries.is_some() => QueueState::Retry,
        Some(ItemAnswer::Waiting(WaitReason::User(reason))) if reason.waits_for_space() => QueueState::Ready,
        Some(ItemAnswer::Waiting(_)) => QueueState::Waiting,
        // An excluded item and a fault were answered above.
        Some(ItemAnswer::Planned(_) | ItemAnswer::Excluded(_) | ItemAnswer::Fault(_)) | None => QueueState::Ready,
    })
}

/// The reason an entry of `state` carries and the time of its next try (0 for none).
/// Pure. Nothing and 0 for `paused`, `running` and a `ready` that waits for no space.
/// Otherwise, the first that holds:
///
/// - a removal that waits for the person's answer (`Reason::RemovalNotConfirmed`): that, 0,
///   whatever the memory keeps: it is not sent before the answer;
/// - the memory keeps a refusal for good (`entry.memory.refusal`): its reason
///   (`Refusal::reason`), 0 — the reason the plan's answer carries too, when the item was
///   given;
/// - `WaitReason::Time { until, reason }`: that reason and `until`;
/// - `WaitReason::User(reason)`: that reason, 0;
/// - `WaitReason::StartUpCheck`: `Reason::NotReadOnDisk`, 0; `ItemAnswer::Fault`:
///   `Reason::BeingChecked`, 0;
/// - an item the last plan was not given, of which the memory keeps a refusal for space
///   (`ItemMemory::space_refusal`): `Reason::TooBig` with the size of the content refused
///   and the free space, 0;
/// - any other wait: nothing, 0;
/// - and where none of these gave a reason, while the cloud is full
///   (`sending.is_cloud_full`) and `kind` sends content: `Reason::WaitingForSpace`.
///
/// What the window says of two of them, neither called blocked:
/// an item the check at start left reads "could not be read on disk", an item the plan is
/// at fault about "being checked" (the daemon asks a full listing by itself): the two
/// reasons above, whose state reads `waiting`, not `blocked`.
pub(crate) fn decide_queue_reason(kind: UnsentKind, state: QueueState, entry: &UnsentEntry, sending: &QueueConditions) -> (Option<Reason>, i64) {
    if matches!(state, QueueState::Paused | QueueState::Running) {
        return (None, 0);
    }
    let said = if entry.answer == Some(REMOVAL_TO_CONFIRM) {
        (Some(Reason::RemovalNotConfirmed), 0)
    } else if let Some(refusal) = &entry.memory.refusal {
        (Some(refusal.reason.clone()), 0)
    } else {
        match &entry.answer {
            Some(ItemAnswer::Waiting(WaitReason::Time { until, reason })) => (Some(reason.clone()), *until),
            Some(ItemAnswer::Waiting(WaitReason::User(reason))) => (Some(reason.clone()), 0),
            Some(ItemAnswer::Waiting(WaitReason::StartUpCheck)) => (Some(Reason::NotReadOnDisk), 0),
            Some(ItemAnswer::Fault(_)) => (Some(Reason::BeingChecked), 0),
            None => (entry.memory.space_refusal.as_ref().map(|refusal| Reason::TooBig(Some((refusal.content.size(), refusal.free_space)))), 0),
            Some(ItemAnswer::Waiting(_) | ItemAnswer::Planned(_) | ItemAnswer::Excluded(_)) => (None, 0),
        }
    };
    if said.0.is_some() {
        return said;
    }
    if sending.hold == Some(SendingHold::FolderReadOnly) && state == QueueState::Waiting {
        return (Some(Reason::NotAllowed(Some(READ_ONLY_FOLDER.to_owned()))), 0);
    }
    if sending.is_cloud_full && kind.sends_content() {
        return (Some(Reason::WaitingForSpace), 0);
    }
    (None, 0)
}

/// `Changes()`'s row of one entry: `seq` is the item's `unsent_since`, `kind` and `state`
/// the words above, the reason as stored (`Reason`'s `Display`; empty for none) and the
/// next try of [`decide_queue_reason`], the path `path` under `folder`. `sent` and
/// `total` are the running step's bytes when the step is of this item itself
/// (`RunningStep::item`; a step of another item that only carries this row says nothing
/// of this entry's bytes); else, for a kind that sends content, the remembered upload
/// session's `next_offset` (0 with none) and the local content's size; else 0 and 0.
/// `None` for an item that agrees by now ([`decide_unsent_kind`]) and for one the plan
/// leaves out ([`decide_queue_state`]). Pure. The caller leaves out an entry
/// [`read_entry_paths`] has no path for.
pub fn describe_queue_change(entry: &UnsentEntry, path: &Path, sending: &QueueConditions, folder: &Path) -> Option<Change> {
    let kind = decide_unsent_kind(&entry.item)?;
    let state = decide_queue_state(entry, sending)?;
    let (reason, next_try) = decide_queue_reason(kind, state, entry, sending);
    let own_step = entry.running.as_ref().filter(|step| step.item == entry.item.local_item_id);
    let (sent, total) = match own_step {
        Some(step) => (step.sent, step.total),
        _ if kind.sends_content() => (entry.memory.upload_session.as_ref().map_or(0, |session| session.next_offset), find_content_size(kind, &entry.item)),
        _ => (0, 0),
    };
    Some(Change {
        seq: entry.item.unsent_since.unwrap_or(0),
        kind: kind.as_str().to_owned(),
        path: describe_full_path(folder, path),
        state: state.as_str().to_owned(),
        sent,
        total,
        reason: reason.map(|reason| reason.to_string()).unwrap_or_default(),
        next_try,
    })
}

/// The counts of the queue's properties: `PendingCount`/`Bytes`, `BlockedCount`,
/// `QuotaWaitingCount`/`Bytes`, `TooBigCount`; `too_big_bytes` is on no
/// member of the bus and is taken off what is left to upload (`status::totals`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QueueCounts {
    pub(crate) pending: u32,
    pub(crate) pending_bytes: u64,
    pub(crate) blocked: u32,
    pub(crate) space_waiting: u32,
    pub(crate) space_waiting_bytes: u64,
    pub(crate) too_big: u32,
    pub(crate) too_big_bytes: u64,
}

/// What the counts are made of, each read where the module's doc says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueTotals {
    /// `ItemReader::count_unsent`.
    pub(crate) unsent: UnsentTotal,
    /// The items the memory lists as refused for good
    /// (`ItemReader::list_refusal_reasons(None, ..)`, whole), by item.
    pub(crate) refused_for_good: Vec<LocalItemId>,
    /// The files the memory lists as refused for lack of space
    /// (`ItemReader::list_space_refusal_reasons`, whole), each with the size of the
    /// content refused (`Reason::TooBig`'s first figure).
    pub(crate) refused_for_space: Vec<(LocalItemId, u64)>,
    /// The removals that wait for the person's answer (`ItemReader::list_removals_to_confirm`),
    /// whole: what `RemovalsToConfirm` counts by shared folder.
    pub(crate) removals_to_confirm: Vec<RemovalToConfirm>,
    /// The unsent items the last plan was given, with their answers, and the removals that wait
    /// for the person's.
    pub(crate) answered: Vec<UnsentEntry>,
}

/// The counts. Pure. With the state of each answered entry ([`decide_queue_state`]) and
/// the size of its local content where its kind sends content:
///
/// - `blocked`: the items refused for good by the memory, and the answered entries that
///   are `blocked` and not among them, the removals that wait for the person's answer
///   among these;
/// - `too_big`, `too_big_bytes`: the files refused for space by the memory, and their
///   sizes;
/// - `space_waiting`, `space_waiting_bytes`: the answered entries whose reason is
///   `WaitingForSpace` ([`decide_queue_reason`]) and that are not among the files refused
///   for space;
/// - `pending`: the store's count less `blocked` and the answered entries the
///   plan leaves out; `pending_bytes`: the store's sum less the sizes of the answered
///   entries that are blocked or left out. An item the memory refuses for good that
///   the last plan was not given is off `pending` and its bytes stay in `pending_bytes`
///   until the plan is given it: the memory's list carries no size. What waits for space
///   or is too big stays in both (`status::totals` takes it off what is left to
///   upload).
///
/// Each saturates at 0 and at the type's largest. A pause changes none of them: the
/// states and the reasons are decided under `sending` with a pause taken off, so what
/// waits for space is counted through a pause as before it.
pub fn count_queue(totals: &QueueTotals, sending: &QueueConditions) -> QueueCounts {
    let sending = &describe_conditions_without_pause(sending);
    let refused_for_good: BTreeSet<LocalItemId> = totals.refused_for_good.iter().copied().collect();
    let refused_for_space: BTreeSet<LocalItemId> = totals.refused_for_space.iter().map(|(item, _)| *item).collect();
    let (mut blocked, mut space_waiting, mut space_waiting_bytes) = (refused_for_good.len() as u64, 0u64, 0u64);
    // What is in the store's sum and is not pending: the items, and the bytes of their contents.
    let (mut not_pending, mut not_pending_bytes) = (refused_for_good.len() as u64, 0u64);
    for entry in &totals.answered {
        let item = entry.item.local_item_id;
        let Some(kind) = decide_unsent_kind(&entry.item) else { continue };
        let size = find_content_size(kind, &entry.item);
        let Some(state) = decide_queue_state(entry, sending) else {
            // The plan leaves it out.
            not_pending = not_pending.saturating_add(1);
            not_pending_bytes = not_pending_bytes.saturating_add(size);
            continue;
        };
        match state {
            QueueState::Blocked => {
                if !refused_for_good.contains(&item) {
                    blocked = blocked.saturating_add(1);
                    not_pending = not_pending.saturating_add(1);
                }
                not_pending_bytes = not_pending_bytes.saturating_add(size);
            }
            QueueState::Ready | QueueState::Running | QueueState::Retry | QueueState::Waiting | QueueState::Paused => {
                let (reason, _) = decide_queue_reason(kind, state, entry, sending);
                if reason == Some(Reason::WaitingForSpace) && !refused_for_space.contains(&item) {
                    space_waiting = space_waiting.saturating_add(1);
                    space_waiting_bytes = space_waiting_bytes.saturating_add(size);
                }
            }
        }
    }
    let too_big_bytes = totals.refused_for_space.iter().fold(0u64, |sum, (_, size)| sum.saturating_add(*size));
    QueueCounts {
        pending: saturate(totals.unsent.count.saturating_sub(not_pending)),
        pending_bytes: totals.unsent.bytes.saturating_sub(not_pending_bytes),
        blocked: saturate(blocked),
        space_waiting: saturate(space_waiting),
        space_waiting_bytes,
        too_big: saturate(totals.refused_for_space.len() as u64),
        too_big_bytes,
    }
}

/// The reason an entry is kept back for, when it is: the reason of
/// [`decide_queue_reason`] for an entry that is `blocked`, `waiting` or `retry` with a
/// reason, and for a `ready` one whose reason waits for space; `Reason::Blocked` for a
/// `blocked` one with none. `None` for one that goes up by itself or runs. A pause changes nothing of it: the summary and
/// the two lists give this the state and the conditions as they are with no pause
/// (`find_kept_back`), so `state` is never `paused` there. Pure.
pub(crate) fn decide_kept_back_reason(kind: UnsentKind, state: QueueState, entry: &UnsentEntry, sending: &QueueConditions) -> Option<Reason> {
    let (reason, _) = decide_queue_reason(kind, state, entry, sending);
    match state {
        QueueState::Blocked => Some(reason.unwrap_or(Reason::Blocked)),
        QueueState::Waiting | QueueState::Retry => reason,
        QueueState::Ready => reason.filter(Reason::waits_for_space),
        QueueState::Running | QueueState::Paused => None,
    }
}

/// `NotUploadedSummary()`: one row per key of a reason ([`decide_kept_back_reason`],
/// `Reason::key`), with how many entries are kept back for it and the sum of their local
/// contents' sizes, in the groups' order, then by key. The group is the reason's
/// (`Reason::group`), but `per-file` for a `blocked` entry whose reason is of the group
/// `waiting` or of none. Pure. The groups and the keys are `k1drive-reason`'s,
/// unchanged.
pub(crate) fn summarize_kept_back(entries: &[UnsentEntry], sending: &QueueConditions) -> Vec<KeptBackReason> {
    // By the group, in the groups' order (`Group`'s own), then by key: how many, and their bytes.
    let mut sums: BTreeMap<(Group, String), (u64, u64)> = BTreeMap::new();
    for entry in entries {
        let Some((kind, state, reason)) = find_kept_back(entry, sending) else { continue };
        let sum = sums.entry((decide_group(&reason, state == QueueState::Blocked), reason.key().to_owned())).or_default();
        sum.0 = sum.0.saturating_add(1);
        sum.1 = sum.1.saturating_add(find_content_size(kind, &entry.item));
    }
    sums.into_iter().map(|((group, reason), (count, bytes))| KeptBackReason { group: group.as_str().to_owned(), reason, count: saturate(count), bytes }).collect()
}

/// The entries of `entries` that `NotUploaded()` lists: those whose state is `blocked`.
/// Pure. What the thin part reads the paths of.
pub(crate) fn list_blocked_entries<'a>(entries: &'a [UnsentEntry], sending: &QueueConditions) -> Vec<&'a UnsentEntry> {
    entries.iter().filter(|entry| decide_unsent_kind(&entry.item).is_some() && decide_queue_state(entry, sending) == Some(QueueState::Blocked)).collect()
}

/// The entries of `entries` kept back for the reason of key `reason`
/// ([`decide_kept_back_reason`]), by local item id. Pure. What `NotUploadedFiles` counts;
/// the thin part reads the paths of the first `limit` of them (of all for 0), and of no
/// other.
pub(crate) fn list_entries_kept_back_for<'a>(entries: &'a [UnsentEntry], sending: &QueueConditions, reason: &str) -> Vec<&'a UnsentEntry> {
    let mut kept_back: Vec<&UnsentEntry> = entries.iter().filter(|entry| find_kept_back(entry, sending).is_some_and(|(_, _, why)| why.key() == reason)).collect();
    kept_back.sort_by_key(|entry| entry.item.local_item_id);
    kept_back
}

/// `NotUploaded()`: the files that need the user ([`list_blocked_entries`]), each with
/// its full path (`paths`, under `folder`) and its reason as stored, by path. An entry
/// `paths` has no path for is left out. Pure. What is left here (an ignored name) is not
/// among them.
pub fn list_not_uploaded(entries: &[UnsentEntry], paths: &BTreeMap<LocalItemId, PathBuf>, sending: &QueueConditions, folder: &Path) -> Vec<KeptBack> {
    let mut files: Vec<KeptBack> = list_blocked_entries(entries, sending).into_iter().filter_map(|entry| describe_kept_back(entry, paths, sending, folder)).collect();
    files.sort_by(|a, b| (&a.path, &a.reason).cmp(&(&b.path, &b.reason)));
    files
}

/// `NotUploadedFiles(reason, limit)`: the files kept back for the reason of key `reason`
/// ([`list_entries_kept_back_for`]): the first `limit` of them in that function's order,
/// by local item id (all for 0) — those `paths` was read for, as a read with a
/// `LIMIT` — each with its full path and its reason as stored, sorted by path among
/// themselves; one `paths` has no path for is left out. `total` is how many entries are
/// kept back for the reason, whatever `limit` and whatever `paths` holds. Pure.
pub fn list_kept_back_files(entries: &[UnsentEntry], paths: &BTreeMap<LocalItemId, PathBuf>, sending: &QueueConditions, reason: &str, limit: u32, folder: &Path) -> KeptBackFiles {
    let kept_back = list_entries_kept_back_for(entries, sending, reason);
    let total = saturate(kept_back.len() as u64);
    let listed = if limit == 0 { kept_back.len() } else { limit as usize };
    let mut items: Vec<KeptBack> = kept_back.into_iter().take(listed).filter_map(|entry| describe_kept_back(entry, paths, sending, folder)).collect();
    items.sort_by(|a, b| (&a.path, &a.reason).cmp(&(&b.path, &b.reason)));
    KeptBackFiles { items, total }
}

/// `Transfers.Uploads`: one row per running step of the class `StepClass::Content`, under
/// the step's id and the full path of its item (`paths`, under `folder`), with `sent` and
/// `total`. A step `paths` has no path for is left out. Pure.
pub fn describe_running_uploads(running: &[RunningStep], paths: &BTreeMap<LocalItemId, PathBuf>, folder: &Path) -> Vec<Transfer> {
    running
        .iter()
        .filter(|step| step.class == StepClass::Content)
        .filter_map(|step| paths.get(&step.item).map(|path| Transfer { id: step.id, path: describe_full_path(folder, path), done: step.sent, total: step.total }))
        .collect()
}

/// `Folder.Skipped()`'s row of an item the folder cannot show: its full path in the cloud
/// (`ItemNotShown::cloud_path` under `folder`) and the reason as stored. `here` and
/// `waits` are empty when the folder does not show the item (`local_path` is `None`).
/// While it does: `here` is `local_path` under `folder`, and `waits` what keeps it, as
/// `WaitsFor` is stored, its path a full one: `WaitsFor::OpenForWriting(here)` for the
/// answer `WaitReason::User(Reason::OpenForWriting)`; `WaitsFor::Cycle` for no answer,
/// for `WaitReason::Listing` and for `ItemAnswer::Planned`, `Excluded` and `Fault` (the
/// step that takes the item out of the folder is planned, or no upload keeps it);
/// `WaitsFor::Uploads(1)` for any other wait. Pure.
///
/// An item the folder cannot show is listed at the level of the item
/// itself, one row, with no count of what waits below it (`WaitsFor::Uploads(1)` for a
/// directory too). This list is also where the user finds why a directory cannot be
/// removed here: the rows of what it holds that cannot be shown
/// (`mount`'s `rmdir` answers `ENOTEMPTY` for it and says so once in the activity log).
pub(crate) fn describe_item_not_shown(not_shown: &ItemNotShown, local_path: Option<&Path>, answer: Option<&ItemAnswer>, folder: &Path) -> NotInFolder {
    let path = describe_full_path(folder, &not_shown.cloud_path);
    let reason = not_shown.reason.as_str().to_owned();
    let Some(local_path) = local_path else { return NotInFolder { path, reason, waits: String::new(), here: String::new() } };
    let here = describe_full_path(folder, local_path);
    let waits = match answer {
        Some(ItemAnswer::Waiting(WaitReason::User(Reason::OpenForWriting))) => WaitsFor::OpenForWriting(here.clone()),
        None | Some(ItemAnswer::Waiting(WaitReason::Listing) | ItemAnswer::Planned(_) | ItemAnswer::Excluded(_) | ItemAnswer::Fault(_)) => WaitsFor::Cycle,
        Some(ItemAnswer::Waiting(_)) => WaitsFor::Uploads(1),
    };
    NotInFolder { path, reason, waits: waits.to_string(), here }
}

/// How many rows a reader below asks the store for at a time.
const READ_PAGE: usize = 500;

/// The group what is kept back for `reason` is shown in: the reason's (`Reason::group`),
/// `waiting` for a reason of no group, and `per-file` for a `blocked` entry whose reason
/// is of the group `waiting` or of none. Pure.
fn decide_group(reason: &Reason, is_blocked: bool) -> Group {
    match reason.group() {
        Some(Group::Waiting) | None if is_blocked => Group::PerFile,
        Some(group) => group,
        None => Group::Waiting,
    }
}

/// A count as the bus carries it: the type's largest for one beyond it.
fn saturate(count: u64) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// `path`, relative to the root, as the full path under `folder` that the bus carries.
fn describe_full_path(folder: &Path, path: &Path) -> String {
    folder.join(path).display().to_string()
}

/// The size of the local content of `item` where `kind` sends content; 0 otherwise.
fn find_content_size(kind: UnsentKind, item: &Item) -> u64 {
    if !kind.sends_content() {
        return 0;
    }
    item.local.as_ref().and_then(|local| local.content.as_ref()).map_or(0, ContentVersion::size)
}

/// `sending` with a pause taken off: the conditions what is kept back and the counts are
/// decided under. A pause is a word of a row of `Changes()` and nothing else: what was
/// kept back before it is kept back through it. Pure.
fn describe_conditions_without_pause(sending: &QueueConditions) -> QueueConditions {
    let hold = sending.hold.clone().filter(|hold| !matches!(hold, SendingHold::Paused { .. }));
    QueueConditions { hold, ..sending.clone() }
}

/// The kind, the state and the reason `entry` is kept back for, as they are with no pause
/// ([`describe_conditions_without_pause`]); `None` for one that is no entry or is not
/// kept back ([`decide_kept_back_reason`]). Pure.
fn find_kept_back(entry: &UnsentEntry, sending: &QueueConditions) -> Option<(UnsentKind, QueueState, Reason)> {
    let sending = &describe_conditions_without_pause(sending);
    let kind = decide_unsent_kind(&entry.item)?;
    let state = decide_queue_state(entry, sending)?;
    let reason = decide_kept_back_reason(kind, state, entry, sending)?;
    Some((kind, state, reason))
}

/// The row of a file kept back: its full path and its reason as stored; `None` for an
/// entry `paths` has no path for, and for one that is not kept back. Pure.
fn describe_kept_back(entry: &UnsentEntry, paths: &BTreeMap<LocalItemId, PathBuf>, sending: &QueueConditions, folder: &Path) -> Option<KeptBack> {
    let (_, _, reason) = find_kept_back(entry, sending)?;
    let path = paths.get(&entry.item.local_item_id)?;
    Some(KeptBack { path: describe_full_path(folder, path), reason: reason.to_string() })
}

/// The note of the queue (`SyncSnapshot::upload_queue`'s `note`) under `hold`, the hold
/// that is shown: a throttle and an account that may not write, each as the note of its
/// name; none under any other hold and with none. Written by the plan's task with every
/// plan it publishes, also to none (`SyncPlanTask::publish_round`). Pure.
pub(crate) fn decide_queue_note(hold: Option<&SendingHold>) -> Option<UploadQueueNote> {
    match hold {
        Some(SendingHold::Throttled { until }) => Some(UploadQueueNote::Throttled(*until)),
        Some(SendingHold::WritesNotAllowed { reason }) => Some(UploadQueueNote::WritesNotAllowed(reason.clone())),
        Some(SendingHold::Stopping | SendingHold::SignedOut | SendingHold::FolderReadOnly | SendingHold::Paused { .. } | SendingHold::Unreachable | SendingHold::FirstListingNotEnded) | None => None,
    }
}

// ---- thin: the sources read ----

/// The state of the sending as a whole, now: `SendingHolds::find(now)` and
/// `CloudSpace::is_full`. The one reader of it for the bus. Called before
/// `Store::read_items`, never inside it.
pub(crate) fn read_queue_conditions(sending_holds: &SendingHolds, cloud_space: &CloudSpace, now: i64) -> QueueConditions {
    QueueConditions { hold: sending_holds.find(now), is_cloud_full: cloud_space.is_full(), is_sync_running: true }
}

/// What the entries are read with, of one answer of the bus: what the caller took before the
/// read, and which removals the rows say wait for the person's answer.
struct EntrySources<'a> {
    answers: &'a BTreeMap<LocalItemId, ItemAnswer>,
    running: &'a [RunningStep],
    removals_to_confirm: BTreeSet<LocalItemId>,
}

impl<'a> EntrySources<'a> {
    /// Called inside `Store::read_items`, once by each reader below.
    fn read(items: &ItemReader<'_>, answers: &'a BTreeMap<LocalItemId, ItemAnswer>, running: &'a [RunningStep]) -> Result<Self, TreeError> {
        Ok(Self::with_removals(&items.list_removals_to_confirm()?, answers, running))
    }

    fn with_removals(removals: &[RemovalToConfirm], answers: &'a BTreeMap<LocalItemId, ItemAnswer>, running: &'a [RunningStep]) -> Self {
        Self { answers, running, removals_to_confirm: removals.iter().map(|removal| removal.item).collect() }
    }
}

/// The entry of `item`: its memory (`ItemReader::find_item_memory`), its answer
/// ([`decide_entry_answer`]), and the running step that is of it or carries its row. Called
/// inside `Store::read_items` by the readers below.
fn read_unsent_entry(items: &ItemReader<'_>, item: Item, sources: &EntrySources<'_>) -> Result<UnsentEntry, TreeError> {
    let id = item.local_item_id;
    Ok(UnsentEntry {
        memory: items.find_item_memory(id)?,
        answer: decide_entry_answer(sources.answers.get(&id).cloned(), sources.removals_to_confirm.contains(&id)),
        running: sources.running.iter().find(|step| step.item == id || step.other_items.contains(&id)).cloned(),
        item,
    })
}

/// `Changes(limit)`'s entries: the first `limit` unsent items in the order they came to
/// be unsent (`ItemReader::list_unsent(None, limit)`; `limit` 0 for all, read in pages by
/// the stamp), each as [`read_unsent_entry`] reads it. `answers` and `running` are
/// `PublishedPlan::list_answers` and `RunningSteps::list_steps`, taken by the caller
/// before the read. Called inside `Store::read_items`: the rows and the memory
/// are of one moment, and the bus waits for no writer.
pub(crate) fn read_unsent_entries(items: &ItemReader<'_>, answers: &BTreeMap<LocalItemId, ItemAnswer>, running: &[RunningStep], limit: usize) -> Result<Vec<UnsentEntry>, TreeError> {
    let sources = EntrySources::read(items, answers, running)?;
    let mut entries = Vec::new();
    let mut after = None;
    loop {
        let wanted = if limit == 0 { READ_PAGE } else { (limit - entries.len()).min(READ_PAGE) };
        let page = items.list_unsent(after, wanted)?;
        let Some(last_stamp) = page.last().and_then(|item| item.unsent_since) else { break };
        after = Some(last_stamp);
        for item in page {
            if limit != 0 && entries.len() >= limit {
                break;
            }
            entries.push(read_unsent_entry(items, item, &sources)?);
        }
        if limit != 0 && entries.len() >= limit {
            break;
        }
    }
    Ok(entries)
}

/// The path of each of `entries`, relative to the root, by item: its local path
/// (`ItemReader::find_path`), or for an item with no local version the path of its synced
/// place (`ItemReader::find_synced_path`). An entry that has neither has no
/// path here, and neither has one whose synced path the store refuses to tell: any other
/// error of the store fails the read. Called inside the `Store::read_items` that read the entries, for those of
/// them a list of files names.
pub(crate) fn read_entry_paths(items: &ItemReader<'_>, entries: &[&UnsentEntry]) -> Result<BTreeMap<LocalItemId, PathBuf>, TreeError> {
    let mut paths = BTreeMap::new();
    for entry in entries {
        let id = entry.item.local_item_id;
        let path = if entry.item.local.is_some() {
            items.find_path(id)?
        } else {
            match items.find_synced_path(id) {
                // One row whose synced places end at no directory the folder shows: that
                // entry has no path and is left out; the answer of the bus stands.
                Err(TreeError::Refused(refusal)) => {
                    tracing::debug!("an unsent removal is left out of what the queue lists: {refusal}");
                    None
                }
                found => found?,
            }
        };
        if let Some(path) = path {
            paths.insert(id, path);
        }
    }
    Ok(paths)
}

/// What the counts are made of: `ItemReader::count_unsent`; the memory's two lists of
/// refusals and the removals that wait for the person's answer, whole; and for each item of
/// `answers` and of those removals its row (`ItemReader::find_item`) — left out when the row
/// is gone, has no stamp `unsent_since` or is left here (`ItemReader::is_ignored`) — as
/// [`read_unsent_entry`] reads it. Called inside
/// `Store::read_items`, with `answers` and `running` taken before it.
pub fn read_queue_totals(items: &ItemReader<'_>, answers: &BTreeMap<LocalItemId, ItemAnswer>, running: &[RunningStep]) -> Result<QueueTotals, TreeError> {
    let unsent = items.count_unsent()?;
    let refused_for_good = items.list_refusal_reasons(None, None, usize::MAX)?.into_iter().map(|refused| refused.item).collect();
    let refused_for_space = items.list_space_refusal_reasons(None, usize::MAX)?.into_iter().map(|refused| (refused.item, refused.reason.sizes().map_or(0, |(size, _)| size))).collect();
    let removals_to_confirm = items.list_removals_to_confirm()?;
    let answered = read_answered_entries(items, &EntrySources::with_removals(&removals_to_confirm, answers, running))?.into_values().collect();
    Ok(QueueTotals { unsent, refused_for_good, refused_for_space, removals_to_confirm, answered })
}

/// The entries the summaries and the lists of what is kept back are made of, each item
/// once, by local item id: the unsent items of `answers` and the removals that wait for the
/// person's answer, as [`read_queue_totals`] reads them, and the items the memory lists as
/// refused for good or for space (`list_refusal_reasons(None, ..)`,
/// `list_space_refusal_reasons`, both whole) that are not among them, read the same way. As many rows as the last plan was given and the
/// memory refuses; no path. Called inside `Store::read_items`.
pub(crate) fn read_kept_back_entries(items: &ItemReader<'_>, answers: &BTreeMap<LocalItemId, ItemAnswer>, running: &[RunningStep]) -> Result<Vec<UnsentEntry>, TreeError> {
    let sources = EntrySources::read(items, answers, running)?;
    let mut entries = read_answered_entries(items, &sources)?;
    let refused_for_good = items.list_refusal_reasons(None, None, usize::MAX)?;
    let refused_for_space = items.list_space_refusal_reasons(None, usize::MAX)?;
    for refused in refused_for_good.iter().chain(&refused_for_space) {
        if entries.contains_key(&refused.item) {
            continue;
        }
        if let Some(entry) = read_entry_of(items, refused.item, &sources)? {
            entries.insert(refused.item, entry);
        }
    }
    Ok(entries.into_values().collect())
}

/// The path of the item of each step of `running` that sends content
/// (`StepClass::Content`), relative to the root (`ItemReader::find_path`), by item: what
/// [`describe_running_uploads`] is given. As many reads as uploads run. Called inside
/// `Store::read_items`.
pub(crate) fn read_running_upload_paths(items: &ItemReader<'_>, running: &[RunningStep]) -> Result<BTreeMap<LocalItemId, PathBuf>, TreeError> {
    let mut paths = BTreeMap::new();
    for step in running.iter().filter(|step| step.class == StepClass::Content) {
        if let Some(path) = items.find_path(step.item)? {
            paths.insert(step.item, path);
        }
    }
    Ok(paths)
}

/// `Folder.Skipped()`: a row ([`describe_item_not_shown`]) per item the cloud has that the
/// folder cannot show (`ItemReader::list_items_not_shown`, whole, in pages by item), each
/// with its local path when the folder still shows it (`ItemReader::find_path`) and its
/// answer of `answers`. Called inside `Store::read_items`, with `answers` taken before
/// it.
pub(crate) fn read_items_not_shown(items: &ItemReader<'_>, answers: &BTreeMap<LocalItemId, ItemAnswer>, folder: &Path) -> Result<Vec<NotInFolder>, TreeError> {
    let mut rows = Vec::new();
    let mut after = None;
    loop {
        let page = items.list_items_not_shown(after, READ_PAGE)?;
        let Some(last) = page.last() else { break };
        after = Some(last.item.local_item_id);
        for not_shown in &page {
            let id = not_shown.item.local_item_id;
            let local_path = if not_shown.item.local.is_some() { items.find_path(id)? } else { None };
            rows.push(describe_item_not_shown(not_shown, local_path.as_deref(), answers.get(&id), folder));
        }
    }
    Ok(rows)
}

/// `RemovalsToConfirm`: how many of `removals`, those that wait for the person's answer, are in
/// each shared folder, at its shortcut's full path, by path. Called inside
/// `Store::read_items`.
fn read_removals_to_confirm(items: &ItemReader<'_>, removals: &[RemovalToConfirm], folder: &Path) -> Result<Vec<RemovalsToConfirm>, TreeError> {
    let mut waiting = Vec::new();
    for shared in items.read_cloud_file_systems()?.list_shared_folders() {
        let count = removals.iter().filter(|removal| removal.shared_folder == shared.id).count();
        if count == 0 {
            continue;
        }
        if let Some(path) = items.find_path(shared.shown_at)? {
            waiting.push(RemovalsToConfirm { path: describe_full_path(folder, &path), count: saturate(count as u64) });
        }
    }
    waiting.sort_by(|one, other| one.path.cmp(&other.path));
    Ok(waiting)
}

/// The parts of a folder's sync that the queue's status is read from and written into,
/// borrowed for one publish ([`publish_queue_status`]): the plan's task gives its own.
pub(crate) struct UploadQueueParts<'a> {
    pub(crate) store: &'a Store,
    /// The folder's state, written.
    pub(crate) state: &'a SyncStateHandle,
    pub(crate) sending_holds: &'a SendingHolds,
    pub(crate) cloud_space: &'a CloudSpace,
    pub(crate) published_plan: &'a PublishedPlan,
    pub(crate) running_steps: &'a RunningSteps,
    /// The folder's path: what the uploads' full paths are under.
    pub(crate) folder: &'a Path,
    /// Unix seconds: when the hold is read at.
    pub(crate) now: i64,
}

/// Publishes what the properties of the bus say of the queue, from ONE `Store::read_items`
/// ([`read_queue_totals`], [`count_queue`], [`read_removals_to_confirm`],
/// [`read_running_upload_paths`], [`describe_running_uploads`]) with the published answers, the running steps and
/// [`read_queue_conditions`] taken before it; the uploads published are noted in
/// `listed_uploads`, whose ends the plan's task tells. With `is_counts_read` false only
/// the bytes of the running uploads are published, with the counts as they were last
/// published: the tick's round, which reads no row but the paths of the uploads. A read
/// that fails is a warning and publishes nothing.
///
/// Called by the plan's task alone (`SyncPlanTask::run`), after every plan it published,
/// after every round of steps it settled, and by its timer while a step that sends content
/// runs, at most once a second, for the bytes of `uploads` (`RunningSteps::tell_progress`
/// wakes nobody). The stop of a folder's sync publishes through [`publish_stopped_queue`].
pub(crate) async fn publish_queue_status(parts: &UploadQueueParts<'_>, listed_uploads: &Mutex<ListedUploads>, is_counts_read: bool) {
    let conditions = read_queue_conditions(parts.sending_holds, parts.cloud_space, parts.now);
    let answers = parts.published_plan.list_answers();
    let running = parts.running_steps.list_steps();
    let read = {
        let (running, folder) = (running.clone(), parts.folder.to_owned());
        move |items: &ItemReader<'_>| {
            let mut counted = None;
            if is_counts_read {
                let totals = read_queue_totals(items, &answers, &running)?;
                let removals = read_removals_to_confirm(items, &totals.removals_to_confirm, &folder)?;
                counted = Some((totals, removals));
            }
            Ok((counted, read_running_upload_paths(items, &running)?))
        }
    };
    let (totals, upload_paths) = match parts.store.read_items(read).await {
        Ok(read) => read,
        Err(error) => {
            tracing::warn!("cannot read the upload queue of {}: {error}", parts.folder.display());
            return;
        }
    };
    let counts = totals.map(|(totals, removals)| (count_queue(&totals, &conditions), removals));
    // The bytes are those the steps said before the read: a step that began since is published with the next round.
    let uploads = describe_running_uploads(&running, &upload_paths, parts.folder);
    crate::panic::lock(listed_uploads).note(&uploads, &running);
    write_queue_status(parts.state, counts, uploads, conditions.is_cloud_full);
}

/// Writes what the properties of the bus are read from, when it changed
/// (`SyncStateHandle::update_if_changed`): `counts` into `SyncSnapshot::upload_queue`'s seven
/// counts and the removals that wait for an answer — `None` leaves them as they were last written —, `uploads` into its `uploads`
/// (path, done, total) and `is_cloud_full` into its `quota_full`. The note there is the
/// plan's task's and is left as it is. The one writer of these fields but the stop: the
/// properties' change signals, the folder's overall state (`status::overall`) and what is
/// left to upload (`status::totals`) follow from it. Called by
/// [`publish_queue_status`] alone.
fn write_queue_status(state: &SyncStateHandle, counts: Option<(QueueCounts, Vec<RemovalsToConfirm>)>, uploads: Vec<Transfer>, is_cloud_full: bool) {
    state.update_if_changed(|snapshot| {
        let upload_queue = &mut snapshot.upload_queue;
        if let Some((counts, removals_to_confirm)) = counts {
            upload_queue.removals_to_confirm = removals_to_confirm;
            upload_queue.pending_count = counts.pending;
            upload_queue.pending_bytes = counts.pending_bytes;
            upload_queue.blocked_count = counts.blocked;
            upload_queue.space_waiting_count = counts.space_waiting;
            upload_queue.space_waiting_bytes = counts.space_waiting_bytes;
            upload_queue.too_big_count = counts.too_big;
            upload_queue.too_big_bytes = counts.too_big_bytes;
        }
        upload_queue.uploads = uploads;
        upload_queue.quota_full = is_cloud_full;
    });
}

/// Publishes the queue of a sync that stopped: every count 0, no upload, the cloud not
/// full, and the note none — the note is the plan's task's too, and a stopped task says
/// nothing. Called by the plan's loop as the last thing before it returns at a stop
/// (`SyncPlanTask::run`), so by the task that publishes these fields; and by nobody else:
/// a Forget finds them empty.
pub fn publish_stopped_queue(state: &SyncStateHandle) {
    state.update_if_changed(|snapshot| {
        let upload_queue = &mut snapshot.upload_queue;
        upload_queue.note = None;
        upload_queue.pending_count = 0;
        upload_queue.pending_bytes = 0;
        upload_queue.blocked_count = 0;
        upload_queue.removals_to_confirm.clear();
        upload_queue.space_waiting_count = 0;
        upload_queue.space_waiting_bytes = 0;
        upload_queue.too_big_count = 0;
        upload_queue.too_big_bytes = 0;
        upload_queue.uploads.clear();
        upload_queue.quota_full = false;
    });
}

/// The entry of the item `id`, as [`read_unsent_entry`] reads it; `None` when its row is
/// gone, has no stamp `unsent_since` or is left here (`ItemReader::is_ignored`). Called
/// inside `Store::read_items`.
fn read_entry_of(items: &ItemReader<'_>, id: LocalItemId, sources: &EntrySources<'_>) -> Result<Option<UnsentEntry>, TreeError> {
    let Some(item) = items.find_item(id)? else { return Ok(None) };
    if item.unsent_since.is_none() || items.is_ignored(id)? {
        return Ok(None);
    }
    read_unsent_entry(items, item, sources).map(Some)
}

/// The unsent items the last plan was given and the removals that wait for the person's answer,
/// by item: an entry ([`read_entry_of`]) per item that has one. Called inside
/// `Store::read_items`.
fn read_answered_entries(items: &ItemReader<'_>, sources: &EntrySources<'_>) -> Result<BTreeMap<LocalItemId, UnsentEntry>, TreeError> {
    let mut entries = BTreeMap::new();
    let answered: BTreeSet<LocalItemId> = sources.answers.keys().chain(&sources.removals_to_confirm).copied().collect();
    for id in answered {
        if let Some(entry) = read_entry_of(items, id, sources)? {
            entries.insert(id, entry);
        }
    }
    Ok(entries)
}

#[cfg(test)]
mod tests;
