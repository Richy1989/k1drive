//! What came of one step of the sync plan: the one answer every runner of steps gives —
//! towards the cloud, towards the folder, of the rows alone — and the plan's task settles.
//!
//! **State owned:** none: values. It is here, below the runners, because the runner
//! towards the folder (`folder_steps`), the one towards the cloud (`cloud_steps`) and
//! the task that reads their answers (`sync_plan_task`) must name one type, and none of
//! them may name the others
//! above it.
//!
//! **Answers for:** `docs/design/sync.md` §7: a step that is done says so with its commit; a step whose
//! commit found other rows than it was planned from changed nothing; a step the cloud
//! refuses decides nothing, and says which refusal it was.
//!
//! **Tested without the rest:** nothing to test: no function decides here.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use k1drive_tree::{ActivityKind, ItemPlace, CloudItemReference};

/// What came of a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StepOutcome {
    /// The step is done and its commit wrote the rows: what happened, for the activity
    /// log.
    Written { events: Vec<StepEvent> },
    /// The commit found the rows changed and wrote nothing; what the runner did then.
    /// Never a fault, and never tried again with the same versions: the next plan decides.
    RowsChanged(RowsChangedFollowUp),
    /// The cloud refused the request.
    Refused(StepRefusal),
    /// The step did not run to its request or its change of the folder, for a cause on
    /// this computer that is no failure.
    NotRun(StepObstacle),
    /// The disk or the store failed.
    Failed(StepFailure),
}

/// What a runner did after its commit answered that the rows changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RowsChangedFollowUp {
    /// Nothing was to undo, or the change of the backing directory was undone.
    Nothing,
    /// The cloud did change and the rows do not say so: a listing cycle is asked for, and
    /// brings it (a sent move, content, removal; a new item whose row is still there).
    CycleWanted,
    /// The item's row is gone, and what the step had made in the cloud was removed there
    /// again: which item of the cloud.
    MadeItemRemoved(CloudItemReference),
    /// The row is gone and what was made could not be removed: it stays in the cloud, and
    /// a listing brings it as an item of the cloud's.
    MadeItemLeft(CloudItemReference),
}

/// A refusal of the cloud, by what the plan's task does about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StepRefusal {
    /// `CloudError::NameTaken`: another item has the name at `place`, spelt `holder_name` there.
    /// Kept as a taken name; a listing cycle is asked for.
    NameTaken { place: ItemPlace, holder_name: OsString },
    /// `CloudError::NameTaken`: the empty file of an upload session holds the name, and it is not
    /// provably this folder's own: the step waits for it (`docs/design/writes.md` §4.4).
    NameHeldByUploadSession,
    /// `CloudError::ItemChanged`: the item changed in the cloud since the versions the step was
    /// planned from. A listing cycle is asked for.
    ItemChanged,
    /// `CloudError::NotFound` where the item itself was asked for: the cloud does not have it. A
    /// listing cycle is asked for.
    ItemGone,
    /// `CloudError::NotFound` for the directory sent into. A listing cycle is asked for.
    DirectoryGone,
    /// `CloudError::NoSpace`: no space for this content. `free_space` is what the quota read after
    /// it said, when it could be read: with space left, the file alone is too big.
    NoSpace { free_space: Option<u64> },
    /// `CloudError::NoSpace` of a request into another drive than the account's: a folder shared
    /// with the account, whose owner's drive is full. Tried again with the growing wait; the
    /// account's `CloudSpace` is not told, and the owner's quota is not read.
    OwnerFull,
    /// `CloudError::Throttled`: all sending waits, until the time the cloud named or one chosen.
    Throttled { retry_after: Option<Duration> },
    /// `CloudError::Locked`: the item is locked in the cloud. Tried again later.
    Locked,
    /// `CloudError::Forbidden`: not allowed. Refused for good as this version, until a sign-in.
    Forbidden,
    /// `CloudError::Refused`: refused for good as this version, with the cloud's message.
    RefusedForGood { message: String },
    /// `CloudError::TooLarge`: the file is larger than the cloud takes. Refused for good as this
    /// version.
    TooLarge,
    /// The account is signed out: all sending waits for the sign-in.
    SignedOut,
    /// The upload ended with other content in the cloud than was sent. For a new file the
    /// item it made was remembered and its removal asked; for an existing item the fact
    /// was kept (`OwnUploadContent`). A listing cycle is asked for either way.
    ContentMismatch,
    /// The upload session is gone in the cloud and the content is not there: one new
    /// session, later.
    UploadSessionGone,
    /// The network, or an answer that says nothing certain: tried again later.
    Transient { detail: String },
}

/// Why a step did not run, on this computer. The first two end by themselves and write
/// nothing; the other three do not change by themselves, and count a failed try, so that
/// the same step is not planned again at once for good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StepObstacle {
    /// A program opened the file for writing since the plan was made: its close wakes the
    /// plan.
    OpenForWriting,
    /// The sending as a whole was stopped between two parts, or the step's job was
    /// dropped at a stop: the session is kept, and the end of the hold wakes the plan.
    SendingStopped,
    /// The file on disk has not the size and the time of the content the step was planned
    /// from, and no writer holds it: seen before the request, or between two parts.
    ContentChanged,
    /// The backing file the row says is on disk is not there, or is not readable.
    BackingFileMissing,
    /// The place the folder is to take is held on disk by what no row says.
    PlaceHeldOnDisk { path: PathBuf },
}

/// A failure that is neither the cloud's refusal nor a changed row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StepFailure {
    /// The backing directory: the errno and where.
    Disk { errno: i32, path: PathBuf },
    /// The store.
    Store { detail: String },
    /// A change of the backing directory could not be undone after its commit was
    /// refused: the mount is taken down, and the folder starts over through the check at
    /// start (`docs/design/mount.md` §8.1).
    UndoFailed { path: PathBuf },
    /// The cloud answered what cannot be read as the item asked for.
    AnswerUnreadable { detail: String },
    /// The runner's task ended by a panic: a fault of the daemon, of no part the step
    /// went through. Answered by the plan's task for a step whose task ended so
    /// (`sync_plan_task::decide_outcome_of_ended_task`), never by a runner. Settled
    /// as a failed try for `Reason::Failed`, so that the step ends, waits and is tried
    /// again, and said in the journal. Whether the request of a step towards the cloud
    /// left is not known, and nothing holds the sending for it: its settlement asks for a
    /// listing cycle, and its next try finds out by the replay's own reads at a taken name, a
    /// changed item or a missing one (`cloud_steps::lost_answers`).
    RunnerPanicked { detail: String },
}

/// One thing a step did, with what the activity log says of it
/// (`step_settlement::make_activity_row`). Every path is relative to the folder's root, as
/// the rows said it when the step was committed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StepEvent {
    /// An item of the cloud is shown here.
    Added { path: PathBuf },
    /// A file here takes the content the cloud has.
    Updated { path: PathBuf },
    /// An item the cloud removed is shown here no more.
    Removed { path: PathBuf },
    /// An item was moved here as in the cloud; `former_path` is where it was.
    Moved { path: PathBuf, former_path: PathBuf },
    /// An item of this computer gave its name up to the cloud's: `path` is where it was,
    /// `kept_copy` where it is now.
    Conflict { path: PathBuf, kept_copy: PathBuf },
    /// A move made here was taken back (`FolderStep::TakeMoveBack`): `path` is where the
    /// item is again.
    MoveTakenBack { path: PathBuf },
    /// The content of a file kept on this device was downloaded, `size` bytes.
    Downloaded { path: PathBuf, size: u64 },
    /// The content of a file was sent to the cloud, `size` bytes.
    FileUploaded { path: PathBuf, size: u64 },
    /// A directory made here was made in the cloud.
    DirectoryUploaded { path: PathBuf },
    /// A move made here was sent to the cloud; `former_path` is where the item was.
    CloudMoved { path: PathBuf, former_path: Option<PathBuf> },
    /// A removal made here was sent to the cloud.
    CloudDeleted { path: PathBuf },
}

impl StepEvent {
    /// The kind the activity log has it under.
    pub(crate) fn kind(&self) -> ActivityKind {
        match self {
            StepEvent::Added { .. } => ActivityKind::Added,
            StepEvent::Updated { .. } => ActivityKind::Updated,
            StepEvent::Removed { .. } => ActivityKind::Removed,
            StepEvent::Moved { .. } => ActivityKind::Moved,
            StepEvent::Conflict { .. } => ActivityKind::Conflict,
            StepEvent::MoveTakenBack { .. } => ActivityKind::Restored,
            StepEvent::Downloaded { .. } => ActivityKind::Downloaded,
            StepEvent::FileUploaded { .. } | StepEvent::DirectoryUploaded { .. } => ActivityKind::Uploaded,
            StepEvent::CloudMoved { .. } => ActivityKind::CloudMoved,
            StepEvent::CloudDeleted { .. } => ActivityKind::CloudDeleted,
        }
    }
}

/// Why a part of a step did not get to its end, when it is one of the two that are no
/// refusal of the cloud: what opening or reading a local content answers, and what a step
/// turns into its outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StepTrouble {
    /// Not a failure of the daemon: an obstacle the step answers with.
    Obstacle(StepObstacle),
    Failure(StepFailure),
}
