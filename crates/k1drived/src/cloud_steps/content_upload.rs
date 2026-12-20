//! A file's content sent to the cloud: an empty file by one request, any other through an
//! upload session, in parts, gone on with after a stop or a crash. There is no size
//! below which a file with content goes another way: one up to `Limits::part_size` is the
//! session's one part.
//!
//! **State owned:** none in memory beyond the one upload it is sending; the session is
//! the step memory's (`UploadSessionRecord`: its address, how far it got, the content being
//! sent, and for a new file the place its empty file holds).
//!
//! **The place of a new file** is said twice, as its two readers have it: to the cloud the
//! directory by its reference and the name ([`NewFilePlace`]); to the step memory an
//! `ItemPlace`, the directory by its local item id — that of the place of `item.local`,
//! whose binding the plan read `parent` off — and the name that is sent, a temporary one
//! too.
//!
//! **The order with the step memory** (its notes for the steps):
//! `remember_upload_session_opening(item, place, now)` BEFORE the request that opens a
//! new file's session — the first call of a try; on a certain answer with no session
//! `settle_answered_opening(item, opening_try)` — certain is every refusal but
//! `RefusedRequest::AnswerLost`, after which the opening stays and tells the empty file
//! that request may have left; with the address
//! `remember_upload_session(item, item.unsent_since, session)` BEFORE the first byte —
//! `Abandoned` means the row went or
//! the bytes changed, the cancel is queued already, nothing is sent, and the step
//! answers `StepOutcome::NotRun(StepObstacle::ContentChanged)`; after each
//! part `advance_upload_session` — `Abandoned` stops with the same outcome, and
//! `OfAnotherItem` (the address is another item's session: nothing was queued, the step
//! named the wrong item, which is a fault said in the journal) stops as
//! `StepOutcome::Failed(StepFailure::Store)`; a session given up (the content
//! changed between parts, a part refused for good): `abandon_upload_session`; a
//! session found gone:
//! `forget_ended_upload_session(item, &address)`, which forgets the session the item's
//! memory keeps and no other. A completed upload calls nothing: the step's commit forgets
//! the session it is told ended ([`SentContent::ended_session`]).
//!
//! **An empty file is one request, and is on record** as every request of one answer is
//! (`k1drive_tree::RequestRecord`, written before `send_empty_file` leaves): it goes when
//! the cloud refuses for certain, and with the step's commit; an answer that says nothing
//! certain is read once (`LostAnswers::read_request_outcome`), and when that read says
//! nothing certain either the step ends `Transient` with the record standing. An upload
//! through a session writes none: the opening and the session are its record.
//!
//! **The pool's slot** is taken here, not by the plan's task, which only counts
//! (`step_choice::StepLimits`): `CloudAccess::pool`, `Class::Upload`, by the content's size
//! (`Size::of`), before the first request of [`ContentUpload::send_content`] and held to
//! its end; an empty file's slot is let go with its one request. A read of `LostAnswers`
//! takes a `Class::Metadata` slot of its own.
//!
//! **Tested without the rest**, against the fixture's fake OneDrive, and a session's whole
//! content gone on with against the fake Google Drive:
// test: an_empty_file_is_sent_by_one_request_and_opens_no_session
// test: an_opening_is_kept_before_the_request_and_the_session_before_its_first_byte
// test: an_opening_whose_request_was_answered_for_certain_is_settled_and_one_whose_answer_was_lost_stays
// test: a_session_of_the_same_content_is_gone_on_with_from_where_cloud_says_it_got
// test: a_session_whose_empty_file_is_elsewhere_is_gone_on_with_and_answers_that_place
// test: a_hold_between_two_parts_keeps_the_session
// test: a_full_cloud_between_two_parts_keeps_the_session
// test: a_file_changed_between_two_parts_abandons_the_session
// test: a_session_found_gone_whose_content_is_in_cloud_is_the_upload_that_went_through
// test: an_upload_answered_with_no_valid_size_is_committed_with_the_size_sent
// test: a_session_whose_last_part_went_in_is_the_upload_that_went_through
// test: a_part_sent_again_is_not_hashed_again
// test: a_session_found_gone_otherwise_is_forgotten_and_said
// test: an_answer_with_another_hash_for_a_new_file_is_remembered_and_its_removal_asked
// test: an_answer_with_another_hash_for_an_existing_item_keeps_the_fact_of_the_own_upload
// test: an_answer_with_another_hash_and_no_valid_size_keeps_no_fact_of_the_own_upload
// test: a_changed_file_of_several_parts_goes_into_its_item
// test: a_rename_in_cloud_does_not_hold_back_the_content_sent_into_the_item
// test: a_change_of_the_content_in_cloud_during_the_session_refuses_its_last_part
// test: a_changed_item_that_holds_the_hash_sent_is_the_upload_that_went_through
// test: the_upload_slot_is_held_from_the_first_request_to_the_end
// test: an_upload_begins_by_the_size_and_the_session_the_step_memory_still_says
// test: an_upload_stops_between_parts_for_a_hold_and_for_a_full_cloud
// test: a_new_file_is_sent_in_parts_through_one_session_and_marked_when_its_commit_is_written
// test: a_file_too_big_for_the_space_left_is_its_own_refusal
// test: a_part_refused_for_good_abandons_the_session_and_one_refused_for_now_keeps_it
// test: an_answer_with_another_hash_whose_item_is_removed_at_once_is_forgotten
// test: an_item_an_earlier_upload_left_is_removed_adopted_or_left_before_the_file_is_sent_again
// test: an_existing_item_that_is_gone_or_locked_is_answered_as_its_case
// test: a_new_file_whose_name_is_taken_is_answered_by_who_holds_it
// test: a_new_file_made_and_removed_here_before_its_commit_is_removed_in_cloud
// test: a_content_the_row_no_longer_has_is_not_sent

use std::ffi::OsString;
use std::sync::Arc;

use k1drive_cloud::transfer_pool::{Class, Size, Slot};
use k1drive_cloud::{CloudCapabilities, CloudDrive, CloudError, CloudItemId, ContentHasher, ContentNotRead, UploadContent, UploadPart, UploadPartAnswer, UploadTarget, WritePrecondition};
use k1drive_tree::{
    ConfirmedItem, ContentHash, ContentVersion, ItemMemory, ItemPlace, ItemVersions, MismatchedItem, MismatchedItemStanding, CloudItemReference, OwnUploadContent, RecordedRequest, RequestRecord, TreeError, UploadSessionRecord,
    UploadSessionAddress, UploadSessionStanding,
};
use tokio_util::sync::CancellationToken;

use super::confirmed_item::{confirm_sent_content, to_confirmed_item, to_precondition_of_answer, to_sent_name, KnownContent};
use super::cloud_refusal::{decide_plain_refusal, decide_read_refusal, decide_refusal, RefusedRequest};
use super::lost_answers::{FailedRead, LostAnswerFate, LostAnswers, SentRequest};
use super::upload_content_file::UploadContentFile;
use super::{fail_store, CloudAccess};
use crate::mount::LocalContentFile;
use crate::sync_parts::cloud_space::CloudSpace;
use crate::sync_parts::running_steps::{RunningSteps, StepClass};
use crate::sync_parts::sending_holds::SendingHolds;
use crate::sync_parts::step_outcome::{StepFailure, StepObstacle, StepOutcome, StepRefusal, StepTrouble};

/// Where in the cloud a new file is sent: the directory, by its reference, and the name
/// there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NewFilePlace {
    pub(crate) parent: CloudItemReference,
    pub(crate) name: OsString,
}

/// What a content is sent to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ContentTarget {
    /// A new file at this place, refused when the name is taken there
    /// (`UploadTarget::NewFile`).
    NewFile(NewFilePlace),
    /// The item the cloud has (`item.cloud_item`), guarded (`UploadTarget::Existing`).
    ExistingItem { precondition: WritePrecondition },
}

/// A content the cloud has by now, as the step's commit takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SentContent {
    /// The item as the cloud answered the last request, or as it was read when the upload
    /// was found to have gone through before.
    pub(crate) item: ConfirmedItem,
    /// The cloud's hash of the bytes that were read here for it.
    pub(crate) sent_hash: ContentHash,
    /// The upload session that ended with the upload: what the commit forgets. None for
    /// an empty file, and for an upload found in the cloud with no session of the item
    /// kept.
    pub(crate) ended_session: Option<UploadSessionAddress>,
    /// For a new file: the place the request that made it named — the target's, or, for
    /// a session that was gone on with, the place of its empty file, whatever the file is
    /// called here by now. What `commit_send_new_file` takes as `parent` and `name`.
    /// None for an existing item.
    pub(crate) new_file_place: Option<NewFilePlace>,
}

/// How an upload of a content begins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UploadStart {
    /// The content is empty: one request, no session.
    Empty,
    /// The step memory holds a session of this very content: it is asked how far it got
    /// and gone on with.
    Resume(UploadSessionRecord),
    /// No session of this content: one is opened.
    Open,
}

/// How the upload of a content of `size` bytes begins, from what the step memory still
/// says of the item. Pure. A session is resumed only for the full content version, change
/// count included: the step memory answers no other. Wherever the file
/// is by now: a session of a new file is gone on with at the place of its empty file.
pub(crate) fn decide_upload_start(memory: &ItemMemory, size: u64) -> UploadStart {
    match (&memory.upload_session, size) {
        (_, 0) => UploadStart::Empty,
        (Some(session), _) => UploadStart::Resume(session.clone()),
        (None, _) => UploadStart::Open,
    }
}

/// Whether an upload stops before its next part, and as what. Pure. While content is
/// held (`SendingHolds::is_held(StepClass::Content, now)`: a pause, a stop, the sign-out,
/// writes that are not allowed, a throttle, no answer from Microsoft): `StepOutcome::NotRun(StepObstacle::SendingStopped)`. For a
/// full cloud (`CloudSpace::is_full`), when nothing holds:
/// `StepOutcome::Refused(StepRefusal::NoSpace { free_space: None })`, which the settlement
/// writes nothing for. Either way the session is kept.
pub(crate) fn decide_stop_between_parts(is_content_held: bool, is_cloud_full: bool) -> Option<StepOutcome> {
    match (is_content_held, is_cloud_full) {
        (true, _) => Some(StepOutcome::NotRun(StepObstacle::SendingStopped)),
        (false, true) => Some(StepOutcome::Refused(StepRefusal::NoSpace { free_space: None })),
        (false, false) => None,
    }
}

/// Why a content was not sent to its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SendContentError {
    /// `CloudError::NameTaken` on the request that makes a new file or opens its session, and on a
    /// part of a new file's session, which was given up then (`abandon_upload_session`): the
    /// runner asks who holds the name (`NameHolders::find_name_holder`) and, for the answers that
    /// say so, calls `send_content` once more — for `NameHolder::OwnSession` with the session the
    /// step memory holds, which it goes on in.
    NameExists,
    /// Anything else: the step's outcome.
    Outcome(StepOutcome),
}

impl From<StepOutcome> for SendContentError {
    fn from(outcome: StepOutcome) -> Self {
        SendContentError::Outcome(outcome)
    }
}

fn to_outcome(trouble: StepTrouble) -> StepOutcome {
    match trouble {
        StepTrouble::Obstacle(obstacle) => StepOutcome::NotRun(obstacle),
        StepTrouble::Failure(failure) => StepOutcome::Failed(failure),
    }
}

/// `read` of `file`, run off the runtime, given a token that the caller's drop cancels — the
/// step aborted at a stop —, which a hash asks between its reads
/// (`LocalContentFile::hash_range`); a read whose task ended before it answered says so as the
/// file's other reads do (`ContentNotRead::Ended`).
async fn read_off_runtime<T: Send + 'static>(file: &Arc<LocalContentFile>, read: impl FnOnce(&LocalContentFile, &CancellationToken) -> Result<T, StepTrouble> + Send + 'static) -> Result<T, StepTrouble> {
    let (read_file, stop) = (Arc::clone(file), CancellationToken::new());
    let reading = stop.clone();
    let _stop_when_dropped = stop.drop_guard();
    crate::task_start::blocking(move || read(&read_file, &reading)).await.unwrap_or_else(|_| Err(file.to_trouble(ContentNotRead::Ended)))
}

/// The hash of the whole of `file` by `hasher`, the cloud's, read off the runtime.
pub(super) async fn hash_content(file: &Arc<LocalContentFile>, hasher: Box<dyn ContentHasher>) -> Result<ContentHash, StepOutcome> {
    read_off_runtime(file, move |file, stop| file.hash(hasher, stop)).await.map_err(to_outcome)
}

/// The session the cloud is asked about, of the session the step memory keeps.
fn to_cloud_session(session: &UploadSessionRecord) -> k1drive_cloud::UploadSession {
    k1drive_cloud::UploadSession { address: session.address.as_str().to_owned(), expires_at: session.expires_at, size: session.content.size() }
}

/// The place of a new file, when `target` is one.
fn find_new_file_place(target: &ContentTarget) -> Option<&NewFilePlace> {
    match target {
        ContentTarget::NewFile(place) => Some(place),
        ContentTarget::ExistingItem { .. } => None,
    }
}

/// What sends a file's content.
#[derive(Clone)]
pub(crate) struct ContentUpload {
    cloud: CloudAccess,
    lost_answers: LostAnswers,
    /// Asked between two parts and before a session is opened.
    sending_holds: Arc<SendingHolds>,
    cloud_space: Arc<CloudSpace>,
    /// Told how far each upload got.
    running_steps: Arc<RunningSteps>,
    limits: Limits,
}

impl ContentUpload {
    pub fn new(cloud: CloudAccess, lost_answers: LostAnswers, sending_holds: Arc<SendingHolds>, cloud_space: Arc<CloudSpace>, running_steps: Arc<RunningSteps>, limits: Limits) -> Self {
        Self { cloud, lost_answers, sending_holds, cloud_space, running_steps, limits }
    }

    /// Whether the upload stops now ([`decide_stop_between_parts`]).
    fn find_stop(&self) -> Option<StepOutcome> {
        decide_stop_between_parts(self.sending_holds.is_held(StepClass::Content, (self.cloud.clock)()), self.cloud_space.is_full())
    }

    /// One job of the store's writer about the step memory, a failure of it the step's.
    async fn write_memory<T: Send + 'static>(&self, write: impl FnOnce(&mut k1drive_tree::StepMemory<'_>) -> Result<T, TreeError> + Send + 'static) -> Result<T, StepOutcome> {
        self.cloud.store.call(move |store| write(&mut store.step_memory())).await.map_err(fail_store)
    }

    /// The session of `item` is given up before it ended.
    async fn abandon_session(&self, item: &ItemVersions) -> Result<(), StepOutcome> {
        let id = item.local_item_id;
        self.write_memory(move |memory| memory.abandon_upload_session(id)).await
    }

    /// The record of the one request of `item` goes: the cloud answered for certain.
    async fn forget_request_record(&self, item: &ItemVersions) -> Result<(), StepOutcome> {
        let id = item.local_item_id;
        self.write_memory(move |memory| memory.forget_request_record(id)).await
    }

    /// The id of the item of the cloud `item` is sent into, in a drive the folder reaches.
    fn find_existing_item_id(&self, item: &ItemVersions) -> Result<k1drive_tree::CloudItemId, StepOutcome> {
        match &item.cloud_item {
            Some(cloud_item) if self.cloud.is_reached(&cloud_item.drive_id) => Ok(cloud_item.item_id.clone()),
            Some(_) => Err(StepOutcome::Failed(StepFailure::AnswerUnreadable { detail: format!("item {} is in a drive the folder does not reach", item.local_item_id) })),
            None => Err(StepOutcome::Failed(StepFailure::AnswerUnreadable { detail: format!("item {} has no item of the cloud to send its content into", item.local_item_id) })),
        }
    }

    /// What the step answers to a `CloudError::NotFound`: the item for an existing one, the
    /// directory for a new file.
    fn decide_not_found(target: &ContentTarget) -> StepOutcome {
        StepOutcome::Refused(match target {
            ContentTarget::NewFile(_) => StepRefusal::DirectoryGone,
            ContentTarget::ExistingItem { .. } => StepRefusal::ItemGone,
        })
    }

    /// What the step does about a `CloudError::NameTaken`: the runner's for a new file, a changed
    /// item for an existing one, which names no place.
    fn decide_name_exists(target: &ContentTarget) -> SendContentError {
        match target {
            ContentTarget::NewFile(_) => SendContentError::NameExists,
            ContentTarget::ExistingItem { .. } => SendContentError::Outcome(StepOutcome::Refused(StepRefusal::ItemChanged)),
        }
    }

    /// The drive the content goes to: the new file's directory's, the existing item's own.
    fn drive_of_target(&self, item: &ItemVersions, target: &ContentTarget) -> Arc<dyn CloudDrive> {
        self.cloud.drives.of(self.find_target_drive(item, target))
    }

    /// The drive the content of `item` is sent into: the new file's parent's, or the item's own.
    fn find_target_drive<'a>(&'a self, item: &'a ItemVersions, target: &'a ContentTarget) -> &'a k1drive_tree::DriveId {
        match (target, &item.cloud_item) {
            (ContentTarget::NewFile(place), _) => &place.parent.drive_id,
            (ContentTarget::ExistingItem { .. }, Some(cloud_item)) => &cloud_item.drive_id,
            (ContentTarget::ExistingItem { .. }, None) => &self.cloud.drive_id,
        }
    }

    /// The content of `sent_hash` found in the cloud with no session to forget.
    fn describe_found_content(target: &ContentTarget, found: ConfirmedItem, sent_hash: ContentHash) -> SentContent {
        SentContent { item: found, sent_hash, ended_session: None, new_file_place: find_new_file_place(target).cloned() }
    }

    /// A `CloudError::ItemChanged` of an existing item: one read of the item. The hash of the whole
    /// file, there already, is this step's own earlier upload; anything else is `ItemChanged`.
    async fn follow_changed_item(&self, item: &ItemVersions, target: &ContentTarget, file: &Arc<LocalContentFile>) -> Result<SentContent, StepOutcome> {
        // A new file has no version that could have changed: nothing to read, and tried again.
        if let ContentTarget::NewFile(_) = target {
            return Err(StepOutcome::Refused(StepRefusal::Transient { detail: "the cloud answered that a new file changed".to_owned() }));
        }
        let sent_hash = hash_content(file, self.drive_of_target(item, target).content_hasher()).await?;
        match self.lost_answers.read_request_outcome(item, SentRequest::SendContent { sent_hash: &sent_hash, sent_size: file.size() }).await.map_err(FailedRead::into_outcome)? {
            LostAnswerFate::WentThrough(Some(found)) => Ok(Self::describe_found_content(target, found, sent_hash)),
            LostAnswerFate::WentThrough(None) | LostAnswerFate::DidNotGoThrough | LostAnswerFate::ItemChanged | LostAnswerFate::NameHeld { .. } => Err(StepOutcome::Refused(StepRefusal::ItemChanged)),
        }
    }

    /// Sends the content of `file` to `target` and answers what the cloud has of it, as
    /// the step's commit takes it; or why not: a taken name, which the runner decides, or
    /// the step's outcome.
    ///
    /// Takes the pool's upload slot (the module's doc). Nothing is sent while the cloud is
    /// full ([`decide_stop_between_parts`], asked before the first request too).
    /// Reads the item's memory (`ItemReader::find_item_memory`), then
    /// [`decide_upload_start`]: `send_empty_file`, with the content's time; or
    /// `read_upload_progress`; or `open_upload` — and then the
    /// parts ([`send_parts`](Self::send_parts)). The step memory is written
    /// in the order the module says.
    ///
    /// A session of a new file that is gone on with names its own place
    /// (`UploadSessionRecord::empty_file_place`), not the target's: the directory's reference
    /// is read off the row of that place (`ItemReader::find_item`); a directory with no
    /// binding any more gives the session up (`abandon_upload_session`) and a new one is
    /// opened at the target.
    ///
    /// A refusal is read by `cloud_refusal::decide_refusal`, and decided HERE, so that
    /// the runner is answered an outcome: a `NoSpace` by `CloudSpace::refuse_for_space`
    /// (with `file.size()`); an `ItemChanged` of an existing item by one read of the item
    /// (`LostAnswers::read_request_outcome` with `SentRequest::SendContent`): the hash
    /// sent, there already, is this step's own earlier upload and is answered as sent,
    /// anything else is `StepRefusal::ItemChanged`; a `NotFound`
    /// is `ItemGone` for an existing item and `DirectoryGone` for a new file; a `NameTaken` of
    /// an existing item, which names no place, is `ItemChanged`; a gone
    /// session by [`follow_gone_session`](Self::follow_gone_session); an answer lost to
    /// `send_empty_file` by one read of what became of it
    /// (`LostAnswers::read_request_outcome`), its record standing when that read says
    /// nothing certain either; an answer lost to the opening
    /// or to a part is `StepRefusal::Transient`, with the opening or the session
    /// kept, which the next try goes on from.
    ///
    /// Before it answers, the hash of the answer is asked
    /// ([`check_sent_content`](Self::check_sent_content)) — but for an upload found in
    /// the cloud by its hash.
    ///
    /// Called by the runner's `run_send_new_file` and `run_send_content`.
    pub(crate) async fn send_content(&self, item: &ItemVersions, target: &ContentTarget, file: &Arc<LocalContentFile>) -> Result<SentContent, SendContentError> {
        let id = item.local_item_id;
        let size = file.size();
        if let ContentTarget::NewFile(place) = target {
            if !self.cloud.is_reached(&place.parent.drive_id) {
                return Err(StepOutcome::Failed(StepFailure::AnswerUnreadable { detail: format!("item {id} is sent into a drive the folder does not reach") }).into());
            }
        }
        let mut slot = self.cloud.pool.acquire_sized(Class::Upload, Size::of(size)).await;
        if let Some(outcome) = self.find_stop() {
            return Err(outcome.into());
        }
        let memory = self.cloud.store.read_items(move |items| items.find_item_memory(id)).await.map_err(fail_store)?;
        self.running_steps.tell_progress(id, 0, size);
        let sent = match decide_upload_start(&memory, size) {
            UploadStart::Empty => return self.send_empty_content(item, target, file, slot).await,
            UploadStart::Resume(session) => match self.find_session_target(target, &session).await? {
                Some(session_target) => self.go_on_with_session(item, &session_target, file, session).await?,
                None => {
                    self.abandon_session(item).await?;
                    self.open_session(item, target, file).await?
                }
            },
            UploadStart::Open => self.open_session(item, target, file).await?,
        };
        // An upload found in the cloud by its hash holds the hash sent: nothing to ask.
        if sent.ended_session.is_some() {
            self.check_sent_content(item, target, &sent).await?;
        }
        slot.succeeded();
        Ok(sent)
    }

    /// What the session `session` sends to: `target` for an existing item; for
    /// a new file the place of the session's empty file, the directory by the binding its
    /// row has now, a shortcut's by the folder shown there
    /// (`CloudFileSystems::find_contents_binding`). None when that
    /// directory has no binding any more, or the session names no place: the session cannot
    /// be gone on with.
    async fn find_session_target(&self, target: &ContentTarget, session: &UploadSessionRecord) -> Result<Option<ContentTarget>, StepOutcome> {
        let ContentTarget::NewFile(_) = target else { return Ok(Some(target.clone())) };
        let Some(empty_file_place) = session.empty_file_place.clone() else { return Ok(None) };
        let directory = empty_file_place.parent_local_item_id;
        let read = self.cloud.store.read_items(move |items| Ok((items.find_item(directory)?, items.read_cloud_file_systems()?)));
        let (row, file_systems) = read.await.map_err(fail_store)?;
        let parent = row.as_ref().and_then(|row| file_systems.find_contents_binding(row)).cloned();
        Ok(parent.filter(|parent| self.cloud.is_reached(&parent.drive_id)).map(|parent| ContentTarget::NewFile(NewFilePlace { parent, name: empty_file_place.name })))
    }

    /// Where the cloud is told the content goes.
    fn to_upload_target(&self, item: &ItemVersions, target: &ContentTarget, requested_id: Option<CloudItemId>) -> Result<UploadTarget, StepOutcome> {
        match target {
            ContentTarget::NewFile(place) => Ok(UploadTarget::NewFile { parent: place.parent.item_id.clone(), name: to_sent_name(&place.name).map_err(StepOutcome::Refused)?.to_owned(), requested_id }),
            ContentTarget::ExistingItem { precondition } => Ok(UploadTarget::Existing { item: self.find_existing_item_id(item)?, precondition: precondition.clone() }),
        }
    }

    /// The whole-seconds time of the content `item` sends.
    fn find_content_time(item: &ItemVersions) -> i64 {
        item.local.as_ref().and_then(|local| local.content.as_ref()).map_or(0, |content| content.mtime().0)
    }

    /// An empty content: one request, on record before it leaves.
    async fn send_empty_content(&self, item: &ItemVersions, target: &ContentTarget, file: &Arc<LocalContentFile>, mut slot: Slot) -> Result<SentContent, SendContentError> {
        let id = item.local_item_id;
        // Still empty and still the planned content: as for any read.
        read_off_runtime(file, |file, _| file.check_content()).await.map_err(to_outcome)?;
        let drive = self.drive_of_target(item, target);
        let sent_hash = drive.content_hasher().finish();
        // A new file is made with an id asked for first, where the service takes one: the record keeps it.
        let requested_id = match target {
            ContentTarget::NewFile(_) => super::request_item_id(drive.as_ref()).await?,
            ContentTarget::ExistingItem { .. } => None,
        };
        let recorded = match target {
            ContentTarget::NewFile(place) => RecordedRequest::SendNewFile { parent: place.parent.clone(), name: place.name.clone(), sent_hash: sent_hash.clone(), requested_id: requested_id.clone() },
            ContentTarget::ExistingItem { .. } => RecordedRequest::SendContent { sent_hash: sent_hash.clone() },
        };
        let upload_target = self.to_upload_target(item, target, requested_id.clone())?;
        let record = RequestRecord { item: id, cloud_item: item.cloud_item.clone(), request: recorded, sent_at: (self.cloud.clock)() };
        self.write_memory(move |memory| memory.remember_request_record(&record)).await?;
        let request = match target {
            ContentTarget::NewFile(place) => SentRequest::SendNewFile { parent: &place.parent, name: &place.name, sent_hash: &sent_hash, sent_size: 0, requested_id: requested_id.as_ref() },
            ContentTarget::ExistingItem { .. } => SentRequest::SendContent { sent_hash: &sent_hash, sent_size: 0 },
        };
        let lost_detail = match drive.send_empty_file(&upload_target, Self::find_content_time(item)).await {
            Ok(answer) => match to_confirmed_item(&answer, &self.cloud.drive_id, KnownContent::Sent { size: 0, hash: &sent_hash }) {
                Ok(made) => {
                    slot.succeeded();
                    return Ok(SentContent { item: made, sent_hash: sent_hash.clone(), ended_session: None, new_file_place: find_new_file_place(target).cloned() });
                }
                // The request went through and nothing readable says as what: read as a lost answer.
                Err(failure) => format!("{failure:?}"),
            },
            Err(error) => match decide_refusal(&error) {
                RefusedRequest::AnswerLost { detail } => detail,
                refused => {
                    drop(slot);
                    // A changed item may be this step's own earlier request: the record stays until the item was read.
                    if refused == RefusedRequest::Changed {
                        let followed = self.follow_changed_item(item, target, file).await;
                        if followed.is_err() {
                            self.forget_request_record(item).await?;
                        }
                        return Ok(followed?);
                    }
                    self.forget_request_record(item).await?;
                    return Err(match refused {
                        RefusedRequest::NameExists => Self::decide_name_exists(target),
                        RefusedRequest::NotFound => Self::decide_not_found(target).into(),
                        RefusedRequest::NoSpace => StepOutcome::Refused(self.cloud.refuse_for_space(&self.cloud_space, self.find_target_drive(item, target), file.size()).await).into(),
                        RefusedRequest::Settled(refusal) => StepOutcome::Refused(refusal).into(),
                        RefusedRequest::SessionGone | RefusedRequest::Changed | RefusedRequest::AnswerLost { .. } | RefusedRequest::ContentNotRead(_) => StepOutcome::Refused(decide_plain_refusal(&error)).into(),
                    });
                }
            },
        };
        drop(slot);
        // Nothing certain was answered: what became of the request is read once.
        let transient = || StepOutcome::Refused(StepRefusal::Transient { detail: lost_detail.clone() });
        let fate = match self.lost_answers.read_request_outcome(item, request).await {
            Ok(fate) => fate,
            // The record stands: its item stays busy until it is settled.
            Err(FailedRead::NothingCertain(_)) => return Err(transient().into()),
            // Reading will never say what became of the request: the record goes, and a listing brings what the cloud has.
            Err(FailedRead::RefusedForCertain(outcome)) => {
                tracing::warn!("what became of the empty file sent for item {id} cannot be read from the cloud ({outcome:?}): a listing is what is left");
                self.forget_request_record(item).await?;
                return Err(StepOutcome::Refused(StepRefusal::ItemChanged).into());
            }
        };
        match fate {
            LostAnswerFate::WentThrough(Some(found)) => Ok(Self::describe_found_content(target, found, sent_hash.clone())),
            LostAnswerFate::WentThrough(None) | LostAnswerFate::DidNotGoThrough => {
                self.forget_request_record(item).await?;
                Err(transient().into())
            }
            LostAnswerFate::ItemChanged => {
                self.forget_request_record(item).await?;
                Err(StepOutcome::Refused(StepRefusal::ItemChanged).into())
            }
            LostAnswerFate::NameHeld { .. } => {
                self.forget_request_record(item).await?;
                Err(Self::decide_name_exists(target))
            }
        }
    }

    /// Asks the cloud how far `session` got and goes on with it. A session that holds the whole
    /// content already — its last part went in, and the answer was lost — answers the item,
    /// which is taken as that part's answer: sent with the hash of the whole file, the
    /// session ended; a read of the file that fails for that hash is followed as in
    /// [`send_parts`](Self::send_parts).
    async fn go_on_with_session(&self, item: &ItemVersions, target: &ContentTarget, file: &Arc<LocalContentFile>, mut session: UploadSessionRecord) -> Result<SentContent, SendContentError> {
        let drive = self.drive_of_target(item, target);
        match drive.read_upload_progress(&to_cloud_session(&session)).await {
            Ok(UploadPartAnswer::More(progress)) => {
                session.next_offset = progress.next_offset;
                session.expires_at = progress.expires_at.or(session.expires_at);
                self.send_parts(item, target, file, session).await
            }
            Ok(UploadPartAnswer::Done(answer)) => {
                self.running_steps.tell_progress(item.local_item_id, file.size(), file.size());
                let hasher = drive.content_hasher();
                let sent_hash = match read_off_runtime(file, move |file, stop| file.hash(hasher, stop)).await {
                    Ok(hash) => hash,
                    // A file changed since gives the session up, as on every path ([`follow_read_trouble`](Self::follow_read_trouble)).
                    Err(trouble) => return Err(self.follow_read_trouble(item, trouble).await.into()),
                };
                match to_confirmed_item(&answer, &self.cloud.drive_id, KnownContent::Sent { size: file.size(), hash: &sent_hash }) {
                    Ok(made) => Ok(SentContent { item: made, sent_hash, ended_session: Some(session.address), new_file_place: find_new_file_place(target).cloned() }),
                    // The session ended and nothing readable says as what: the item is read.
                    Err(_) => Ok(self.follow_gone_session(item, target, file, &session).await?),
                }
            }
            Err(CloudError::UploadSessionEnded) => Ok(self.follow_gone_session(item, target, file, &session).await?),
            Err(error) => {
                let refusal = decide_plain_refusal(&error);
                // Refused for good: nothing goes on with this session. Any other refusal keeps it.
                if matches!(refusal, StepRefusal::RefusedForGood { .. } | StepRefusal::TooLarge) {
                    self.abandon_session(item).await?;
                }
                Err(StepOutcome::Refused(refusal).into())
            }
        }
    }

    /// Opens a session for the content at `target`, keeps it before its first byte, and
    /// sends the parts.
    async fn open_session(&self, item: &ItemVersions, target: &ContentTarget, file: &Arc<LocalContentFile>) -> Result<SentContent, SendContentError> {
        let id = item.local_item_id;
        let Some(content) = item.local.as_ref().and_then(|local| local.content.clone()) else { return Err(StepOutcome::NotRun(StepObstacle::ContentChanged).into()) };
        // Google makes the file of a session at its last part, whose lost answer the session
        // kept answers (`read_upload_progress`, `go_on_with_session`): no id is asked for it.
        let upload_target = self.to_upload_target(item, target, None)?;
        // The place as the step memory names it: the directory of the item's local place, under the name sent.
        let empty_file_place = match target {
            ContentTarget::NewFile(place) => {
                let Some(local_place) = item.local.as_ref().and_then(|local| local.place.as_ref()) else {
                    return Err(StepOutcome::Failed(StepFailure::Store { detail: format!("item {id} was planned to be sent with no local place") }).into());
                };
                Some(ItemPlace { parent_local_item_id: local_place.parent_local_item_id, name: place.name.clone() })
            }
            ContentTarget::ExistingItem { .. } => None,
        };
        let opening_try = match empty_file_place.clone() {
            Some(place) => {
                let now = (self.cloud.clock)();
                Some(self.write_memory(move |memory| memory.remember_upload_session_opening(id, &place, now)).await?)
            }
            None => None,
        };
        let opened = match self.drive_of_target(item, target).open_upload(&upload_target, file.size(), content.mtime().0).await {
            Ok(opened) => opened,
            Err(error) => {
                let refused = decide_refusal(&error);
                // A certain answer: this request left no empty file.
                if let (Some(opening_try), false) = (opening_try, matches!(refused, RefusedRequest::AnswerLost { .. })) {
                    self.write_memory(move |memory| memory.settle_answered_opening(id, opening_try)).await?;
                }
                return match refused {
                    RefusedRequest::NameExists => Err(Self::decide_name_exists(target)),
                    RefusedRequest::Changed => Ok(self.follow_changed_item(item, target, file).await?),
                    RefusedRequest::NotFound => Err(Self::decide_not_found(target).into()),
                    RefusedRequest::NoSpace => Err(StepOutcome::Refused(self.cloud.refuse_for_space(&self.cloud_space, self.find_target_drive(item, target), file.size()).await).into()),
                    RefusedRequest::Settled(refusal) => Err(StepOutcome::Refused(refusal).into()),
                    RefusedRequest::SessionGone | RefusedRequest::AnswerLost { .. } | RefusedRequest::ContentNotRead(_) => Err(StepOutcome::Refused(decide_plain_refusal(&error)).into()),
                };
            }
        };
        let session = UploadSessionRecord { address: UploadSessionAddress::new(opened.address), expires_at: opened.expires_at, next_offset: 0, content, empty_file_place };
        let (kept, unsent_since) = (session.clone(), item.unsent_since);
        match self.write_memory(move |memory| memory.remember_upload_session(id, unsent_since, &kept)).await? {
            UploadSessionStanding::Continued => self.send_parts(item, target, file, session).await,
            // The row went or the bytes changed: the cancel is queued already.
            UploadSessionStanding::Abandoned => Err(StepOutcome::NotRun(StepObstacle::ContentChanged).into()),
            UploadSessionStanding::OfAnotherItem => {
                tracing::error!("the upload session opened for item {id} is kept as another item's");
                Err(StepOutcome::Failed(StepFailure::Store { detail: format!("the upload session opened for item {id} is another item's") }).into())
            }
        }
    }

    /// Sends the parts of `file` from `session.next_offset` on: `send_upload_part`, each of at
    /// most `Limits::part_size` bytes, its bytes read from the file while they go
    /// (`UploadContentFile`), each followed by `StepMemory::advance_upload_session` and the
    /// progress told (`RunningSteps::tell_progress`). Between two parts, the first too:
    /// [`decide_stop_between_parts`] with `SendingHolds::is_held` of content and
    /// `CloudSpace::is_full`. Each part is sent with the target the session was opened for
    /// ([`to_upload_target`](Self::to_upload_target)), after a restart too, and the service holds
    /// the last one to it: OneDrive refuses that part itself when the item's content changed
    /// since the session was opened, as a session gone (`UploadSessionEnded`), and takes it after
    /// a rename or a move (measured on OneDrive personal, 2026-10-14); Google Drive reads the item
    /// just before it and refuses it `ItemChanged` (`docs/design/google-drive.md` §3.2).
    ///
    /// The hash sent is that of the bytes read here, taken before each part over the bytes up to
    /// its end not hashed yet (`LocalContentFile::hash_range`): a byte is hashed before it is
    /// sent, so whatever the cloud kept of a part, the hash has it. A session gone on with
    /// hashes from byte 0, the bytes the cloud has already too; a part sent again is not hashed
    /// again.
    ///
    /// What ends it otherwise: a read that says the file changed, failed or ended — before a part,
    /// for its hash, or while it goes (`RefusedRequest::ContentNotRead`) — gives the session up for
    /// a changed file and keeps it otherwise, and the read's trouble is the outcome; a part
    /// refused `NameTaken`, `ItemChanged`, `NotFound` or for good gives the session up, and is
    /// `Err(NameExists)` for a new file's `NameTaken`, `ItemChanged` for an existing item's, and
    /// the refusal's outcome otherwise; a session that expects bytes at or past the file's end
    /// is given up and is `StepFailure::AnswerUnreadable`; an answer that takes nothing (the cloud
    /// still expects the same offset) is `StepRefusal::Transient`, the session kept; a session
    /// answered gone: [`follow_gone_session`](Self::follow_gone_session); any other refusal keeps
    /// the session for the next try.
    async fn send_parts(&self, item: &ItemVersions, target: &ContentTarget, file: &Arc<LocalContentFile>, session: UploadSessionRecord) -> Result<SentContent, SendContentError> {
        let id = item.local_item_id;
        let (size, part_size) = (file.size(), self.limits.part_size);
        let (address, cloud_session) = (session.address.clone(), to_cloud_session(&session));
        let upload_target = self.to_upload_target(item, target, None)?;
        let content: Arc<dyn UploadContent> = Arc::new(UploadContentFile::new(Arc::clone(file)));
        let drive = self.drive_of_target(item, target);
        let (mut hasher, mut hashed, mut next) = (drive.content_hasher(), 0u64, session.next_offset);
        loop {
            self.running_steps.tell_progress(id, next, size);
            if let Some(outcome) = self.find_stop() {
                tracing::debug!("the upload of item {id} stops at {next} of {size} bytes; its session is kept");
                return Err(outcome.into());
            }
            // No part is left where the session expects bytes at or past the file's end.
            let Some(part) = UploadPart::new(Arc::clone(&content), next, size.saturating_sub(next).min(part_size)) else {
                self.abandon_session(item).await?;
                return Err(StepOutcome::Failed(StepFailure::AnswerUnreadable { detail: format!("the upload session expects bytes from {next} of {size}") }).into());
            };
            if part.end() > hashed {
                let (from, to) = (hashed, part.end());
                hasher = match read_off_runtime(file, move |file, stop| file.hash_range(hasher, from, to, stop)).await {
                    Ok(hasher) => hasher,
                    Err(trouble) => return Err(self.follow_read_trouble(item, trouble).await.into()),
                };
                hashed = to;
            }
            match drive.send_upload_part(&upload_target, &cloud_session, &part).await {
                // An answer that takes nothing: the session stays, to be gone on with.
                Ok(UploadPartAnswer::More(progress)) if progress.next_offset <= next => {
                    return Err(StepOutcome::Refused(StepRefusal::Transient { detail: format!("the upload session still expects bytes from {} of {size}", progress.next_offset) }).into());
                }
                Ok(UploadPartAnswer::More(progress)) => {
                    let (advanced, next_offset, expires_at) = (address.clone(), progress.next_offset, progress.expires_at);
                    match self.write_memory(move |memory| memory.advance_upload_session(id, &advanced, next_offset, expires_at)).await? {
                        UploadSessionStanding::Continued => {}
                        UploadSessionStanding::Abandoned => return Err(StepOutcome::NotRun(StepObstacle::ContentChanged).into()),
                        UploadSessionStanding::OfAnotherItem => {
                            tracing::error!("the upload session item {id} sends to is kept as another item's");
                            return Err(StepOutcome::Failed(StepFailure::Store { detail: format!("the upload session of item {id} is another item's") }).into());
                        }
                    }
                    next = progress.next_offset;
                }
                Ok(UploadPartAnswer::Done(answer)) => {
                    self.running_steps.tell_progress(id, size, size);
                    let sent_hash = hasher.finish();
                    return match to_confirmed_item(&answer, &self.cloud.drive_id, KnownContent::Sent { size, hash: &sent_hash }) {
                        Ok(made) => Ok(SentContent { item: made, sent_hash, ended_session: Some(address), new_file_place: find_new_file_place(target).cloned() }),
                        // The session ended and nothing readable says as what: the item is read.
                        Err(_) => Ok(self.follow_gone_session(item, target, file, &session).await?),
                    };
                }
                Err(CloudError::UploadSessionEnded) => return Ok(self.follow_gone_session(item, target, file, &session).await?),
                Err(error) => {
                    return match decide_refusal(&error) {
                        RefusedRequest::NameExists => {
                            self.abandon_session(item).await?;
                            Err(Self::decide_name_exists(target))
                        }
                        RefusedRequest::Changed => {
                            self.abandon_session(item).await?;
                            Ok(self.follow_changed_item(item, target, file).await?)
                        }
                        RefusedRequest::NotFound => {
                            self.abandon_session(item).await?;
                            Err(Self::decide_not_found(target).into())
                        }
                        RefusedRequest::ContentNotRead(why) => Err(self.follow_read_trouble(item, file.to_trouble(why)).await.into()),
                        // Refused for good: the session is given up with the part, so that its empty file holds no name.
                        RefusedRequest::Settled(refusal @ (StepRefusal::RefusedForGood { .. } | StepRefusal::TooLarge)) => {
                            self.abandon_session(item).await?;
                            Err(StepOutcome::Refused(refusal).into())
                        }
                        // The session stays, to be gone on with.
                        RefusedRequest::NoSpace => Err(StepOutcome::Refused(self.cloud.refuse_for_space(&self.cloud_space, self.find_target_drive(item, target), size).await).into()),
                        RefusedRequest::Settled(refusal) => Err(StepOutcome::Refused(refusal).into()),
                        RefusedRequest::SessionGone | RefusedRequest::AnswerLost { .. } => Err(StepOutcome::Refused(decide_plain_refusal(&error)).into()),
                    };
                }
            }
        }
    }

    /// What a read of the file that failed makes of the session, and the step's outcome: a
    /// changed file gives the session up; a read that failed or ended keeps it for the next try.
    async fn follow_read_trouble(&self, item: &ItemVersions, trouble: StepTrouble) -> StepOutcome {
        if matches!(trouble, StepTrouble::Obstacle(StepObstacle::ContentChanged)) {
            if let Err(outcome) = self.abandon_session(item).await {
                return outcome;
            }
        }
        to_outcome(trouble)
    }

    /// The session is gone in the cloud: it is forgotten
    /// (`forget_ended_upload_session`); when the content sent is there already — the
    /// item for an existing one, the file at the session's own place for a new one,
    /// compared by the hash of the whole file (`LocalContentFile::hash`) —, it is the
    /// upload that went through (`LostAnswers::read_request_outcome`), answered with no
    /// session to forget; an existing
    /// item that is not as the step was planned from it — its content changed in the cloud,
    /// which ends its session, or it is gone — is `StepRefusal::ItemChanged`; otherwise
    /// the step answers `StepRefusal::UploadSessionGone`, and its next try opens a new
    /// session.
    async fn follow_gone_session(&self, item: &ItemVersions, target: &ContentTarget, file: &Arc<LocalContentFile>, session: &UploadSessionRecord) -> Result<SentContent, StepOutcome> {
        let (id, ended) = (item.local_item_id, session.address.clone());
        self.write_memory(move |memory| memory.forget_ended_upload_session(id, &ended)).await?;
        let sent_hash = hash_content(file, self.drive_of_target(item, target).content_hasher()).await?;
        let request = match target {
            ContentTarget::NewFile(place) => SentRequest::SendNewFile { parent: &place.parent, name: &place.name, sent_hash: &sent_hash, sent_size: file.size(), requested_id: None },
            ContentTarget::ExistingItem { .. } => SentRequest::SendContent { sent_hash: &sent_hash, sent_size: file.size() },
        };
        match self.lost_answers.read_request_outcome(item, request).await.map_err(FailedRead::into_outcome)? {
            LostAnswerFate::WentThrough(Some(found)) => Ok(Self::describe_found_content(target, found, sent_hash)),
            // The cloud ends an existing item's session when the item's content changes meanwhile.
            LostAnswerFate::ItemChanged if matches!(target, ContentTarget::ExistingItem { .. }) => {
                tracing::info!("the upload session of item {id} ended with the item changed in the cloud");
                Err(StepOutcome::Refused(StepRefusal::ItemChanged))
            }
            LostAnswerFate::WentThrough(None) | LostAnswerFate::DidNotGoThrough | LostAnswerFate::ItemChanged | LostAnswerFate::NameHeld { .. } => {
                tracing::info!("the upload session of item {id} ended with its content not in the cloud: the upload starts over");
                Err(StepOutcome::Refused(StepRefusal::UploadSessionGone))
            }
        }
    }

    /// Asks that `sent.item` holds the hash of the content sent; an answer that carries no
    /// hash is taken as sent. When it
    /// holds another, nothing is committed and the step answers
    /// `StepRefusal::ContentMismatch`, after: for a new file the made item
    /// remembered (`StepMemory::remember_mismatched_item`, with
    /// `MismatchedItem::of_answer` of the answer's content tag and item tag) BEFORE its
    /// removal is asked (`remove_item`, guarded by the answer's item tag) — and its
    /// removal is asked only when the store
    /// answers `MismatchedItemStanding::LeftToRemove`: `OfFolder` says the folder has
    /// that item by now, and nothing is removed; removed or found gone, it is forgotten
    /// with the cloud version of a row a listing made of it
    /// (`StepMemory::forget_removed_mismatched_item`); a removal that fails leaves it
    /// remembered, and the plan is told of it (`SyncPlanInput::items_left_by_uploads`).
    /// For an existing item the fact is kept
    /// (`ItemStore::remember_own_upload_content`: the cloud's content of the answer, the
    /// local content sent). The content is then sent again (`docs/design/writes.md` §4.3). The session that
    /// ended is forgotten here (`forget_ended_upload_session`): no commit will.
    async fn check_sent_content(&self, item: &ItemVersions, target: &ContentTarget, sent: &SentContent) -> Result<(), StepOutcome> {
        let id = item.local_item_id;
        let (answered_hash, answered_content_tag) = match &sent.item.content {
            Some(ContentVersion::Hashed { hash, content_tag, .. }) => (hash.as_ref(), content_tag.as_ref()),
            Some(ContentVersion::ChangedHere { .. }) | None => (None, None),
        };
        if answered_hash.is_none_or(|answered| *answered == sent.sent_hash) {
            return Ok(());
        }
        tracing::warn!("the cloud holds other content than was sent for item {id}: it is sent again");
        if let Some(ended) = sent.ended_session.clone() {
            self.write_memory(move |memory| memory.forget_ended_upload_session(id, &ended)).await?;
        }
        match target {
            ContentTarget::NewFile(_) => {
                let left = MismatchedItem::of_answer(sent.item.item.clone(), answered_content_tag, Some(&sent.item.item_tag));
                // The removal is asked also when the store fails: what cannot be remembered must not stay there.
                let standing = self.write_memory(move |memory| memory.remember_mismatched_item(id, &left)).await;
                if let Err(outcome) = &standing {
                    tracing::warn!("what the cloud holds for item {id} with other content is not remembered: {outcome:?}");
                }
                if !matches!(standing, Ok(MismatchedItemStanding::OfFolder)) {
                    let precondition = WritePrecondition { item_tag: Some(sent.item.item_tag.clone()), ..WritePrecondition::default() };
                    match self.cloud.drive_of(&sent.item.item).remove_item(&sent.item.item.item_id, &precondition).await {
                        Ok(()) | Err(CloudError::NotFound) => {
                            let removed = sent.item.item.clone();
                            self.write_memory(move |memory| memory.forget_removed_mismatched_item(&removed)).await?;
                        }
                        Err(error) => {
                            tracing::warn!("what the cloud holds for item {id} with other content is not removed ({error}): it is removed before the file is sent again");
                            // Neither removed nor remembered: the store's failure is the step's.
                            standing.map(|_| ())?;
                        }
                    }
                }
            }
            ContentTarget::ExistingItem { .. } => {
                let contents = (sent.item.content.clone(), item.local.as_ref().and_then(|local| local.content.clone()));
                if let (Some(cloud_content), Some(local_content)) = contents {
                    let upload = OwnUploadContent { cloud_content, local_content };
                    // The content is sent again. The fact is the plan's to read (`SyncPlanInput::own_upload_contents`, filled from `ItemReader::find_own_upload_content`): with it the listing that brings what this upload left is no change of the cloud's, and the content is sent again with no conflict copy.
                    self.cloud.store.call(move |store| store.item_store().remember_own_upload_content(id, &upload)).await.map_err(fail_store)?;
                }
            }
        }
        Err(StepOutcome::Refused(StepRefusal::ContentMismatch))
    }

    /// Before a new file is sent: the item an earlier upload of this item left with other content
    /// (`memory.mismatched_item`; nothing to do with none) is read (`read_item`) and: adopted —
    /// answered as sent, with no session and at the place the cloud has it — when it holds the hash
    /// of `file` after all and no row is bound to it (`ItemReader::find_bound_item`); removed
    /// (`remove_item`, guarded by the tags just read) when it is unchanged since that upload
    /// (`MismatchedItem::is_unchanged_since_upload`); left where it is when another changed it
    /// since, or the removal is answered that the item changed. Forgotten in each of these cases
    /// and when it is found gone — removed or gone by `StepMemory::forget_removed_mismatched_item`,
    /// which takes the cloud version of a row a listing made of it; adopted or another's by
    /// `forget_mismatched_item`, by the item's reference, drive and id —; a read or a removal that
    /// fails otherwise leaves it remembered and is the step's outcome.
    pub(crate) async fn remove_mismatched_item(&self, item: &ItemVersions, memory: &ItemMemory, file: &Arc<LocalContentFile>) -> Result<Option<SentContent>, StepOutcome> {
        let Some(left) = memory.mismatched_item.clone() else { return Ok(None) };
        // Removed or gone: the row a listing made of it loses its cloud version with it. Another's by now, or adopted: the cloud has it still.
        let forget = |is_gone: bool| {
            let forgotten = left.item.clone();
            self.write_memory(move |memory| if is_gone { memory.forget_removed_mismatched_item(&forgotten) } else { memory.forget_mismatched_item(&forgotten) })
        };
        if !self.cloud.is_reached(&left.item.drive_id) {
            return Err(StepOutcome::Failed(StepFailure::AnswerUnreadable { detail: format!("what an upload of item {} left is in a drive the folder does not reach", item.local_item_id) }));
        }
        let (left_id, drive) = (&left.item.item_id, self.cloud.drive_of(&left.item));
        // A slot around each request only: the hash between them reads the whole file.
        let read = {
            let _slot = self.cloud.pool.acquire(Class::Metadata).await;
            drive.read_item(left_id).await
        };
        let found = match read {
            Ok(found) => found,
            Err(CloudError::NotFound) => {
                forget(true).await?;
                return Ok(None);
            }
            Err(error) => return Err(StepOutcome::Refused(decide_read_refusal(error))),
        };
        let sent_hash = hash_content(file, drive.content_hasher()).await?;
        let found = {
            let _slot = self.cloud.pool.acquire(Class::Metadata).await;
            confirm_sent_content(drive.as_ref(), found, &sent_hash).await.map_err(|error| StepOutcome::Refused(decide_read_refusal(error)))?
        };
        if found.content.as_ref().and_then(|content| content.hash.as_ref()) == Some(&sent_hash) {
            let bound = left.item.clone();
            let is_bound = self.cloud.store.read_items(move |items| Ok(items.find_bound_item(&bound)?.is_some())).await.map_err(fail_store)?;
            if !is_bound {
                let adopted = to_confirmed_item(&found, &self.cloud.drive_id, KnownContent::Sent { size: file.size(), hash: &sent_hash }).map_err(StepOutcome::Failed)?;
                forget(false).await?;
                let new_file_place = Some(NewFilePlace { parent: adopted.parent.clone(), name: adopted.name.clone() });
                return Ok(Some(SentContent { item: adopted, sent_hash, ended_session: None, new_file_place }));
            }
        }
        let found_content_tag = found.content.as_ref().and_then(|content| content.content_tag.as_ref());
        if !left.is_unchanged_since_upload(found_content_tag, found.item_tag.as_ref()) {
            tracing::info!("what the cloud holds for item {} with other content was changed there since: it is left", item.local_item_id);
            forget(false).await?;
            return Ok(None);
        }
        let removed = {
            let _slot = self.cloud.pool.acquire(Class::Metadata).await;
            drive.remove_item(left_id, &to_precondition_of_answer(&found)).await
        };
        match removed {
            Ok(()) | Err(CloudError::NotFound) => {
                forget(true).await?;
                Ok(None)
            }
            // Another changed it between the read and the removal, and it is left.
            Err(CloudError::ItemChanged) => {
                forget(false).await?;
                Ok(None)
            }
            Err(error) => Err(StepOutcome::Refused(decide_plain_refusal(&error))),
        }
    }
}

/// How files are cut (the tests make them small). How many run at once is the account's
/// transfer pool's (`k1drive_cloud::transfer_pool`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    /// The part a file goes up in: a file up to this size is one part.
    pub(crate) part_size: u64,
}

impl Limits {
    /// The limits of a drive of `capabilities`: its service's part size.
    pub(crate) fn of(capabilities: &CloudCapabilities) -> Self {
        Self { part_size: capabilities.upload_part_size }
    }
}

#[cfg(test)]
mod tests;
