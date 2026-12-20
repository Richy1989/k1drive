//! What became of a request whose answer was lost, or refused in a way its own earlier
//! try explains: the second of the two causes no listing shows (`docs/design/sync.md`
//! §7.3, `docs/design/writes.md` §4.5). The step adopts what it finds.
//!
//! **State owned:** none. The record of a request that changes the cloud is the store's
//! (`k1drive_tree::RequestRecord`, the table `request_records`): written by the step
//! BEFORE its request leaves, and gone when the answer was committed, when the cloud
//! refused the request for certain, or when what became of it was read here. While a
//! record stands, its item is busy to the plan and the directory it was sent into is a
//! destination no removal is sent for: the plan's input takes both from the running steps
//! AND from the records (`k1drive_tree::CallerFacts::items_with_running_step`, read by
//! the plan's reading with `ItemReader::list_request_records`), and so does the question a directory's removal
//! asks before it leaves.
//!
//! **Who settles a record.** The step itself, in the run that wrote it: after an answer
//! that says nothing certain it reads the cloud once
//! ([`LostAnswers::read_request_outcome`]) and goes on as the fate says; when that read
//! says nothing certain either, the step ends `StepRefusal::Transient` and the record
//! stands. A record that stands — left so, or left by a stop or a kill of the daemon
//! between a request and its commit — is settled by
//! [`LostAnswers::settle_lost_answer`] — a read the cloud refuses for certain ends it too,
//! and a listing cycle is asked for —, asked for each record by the cleaning the plan's
//! task runs, with what else is left to clean in the cloud (`SessionCancellations::clean`):
//! after a start as soon as sending is not held, which is after the first listing ended,
//! and before any step of that item or into that directory is planned, since the record
//! keeps both busy until then.
//!
//! **What is on record.** Every request of one answer: a directory made, a move, a
//! removal, and an empty file sent (`send_empty_file`). An upload through a session writes
//! none: its record is the opening and the session the step memory keeps, and an answer
//! lost to the opening or to a part, the last too, is `Transient` at once
//! (`content_upload`); the file and the directory it is sent into are then not busy, and
//! nothing is lost by that: a file removed here meanwhile may come back once from
//! the cloud, and a removal of the directory takes only the upload's own file.
//!
//! **Answers for:** a daemon that died, or was stopped, between a request and its commit,
//! and an answer that never came while it runs.
//!
//! **Tested without the rest**, a test per case of [`SentRequest`] and of
//! [`LostAnswerFate`], then against the fixture's fake OneDrive:
// test: a_record_whose_item_cannot_be_read_now_stands
// test: a_record_whose_row_went_or_lost_its_binding_goes
// test: a_record_whose_read_is_refused_for_certain_goes_and_is_left_to_a_listing
// test: a_record_a_step_wrote_since_the_settling_began_is_not_forgotten
// test: an_empty_file_found_where_a_session_or_an_opening_is_kept_is_not_the_steps_own
// test: a_directory_of_the_name_is_the_steps_own_only_when_it_is_empty_and_no_row_is_bound_to_it
// test: a_file_of_the_name_is_the_steps_own_only_with_the_hash_sent_unbound_and_no_sessions_empty_file
// test: a_new_item_made_with_a_requested_id_is_told_by_that_id
// test: a_request_about_an_item_is_told_by_what_the_item_is_now
// test: a_request_that_went_through_is_confirmed_though_the_file_has_no_valid_size
// test: an_item_that_went_through_and_cannot_be_read_as_one_is_the_failure
// test: a_failed_read_is_certain_when_the_cloud_answered_so
// test: the_request_of_a_record_is_the_request_that_was_sent
// test: a_content_that_arrived_damaged_is_not_the_one_sent_whatever_hash_the_server_was_told
// test: the_settled_removal_of_a_directory_with_a_notebook_in_it_takes_the_notebooks_inside

use std::ffi::{OsStr, OsString};
use std::sync::Arc;

use k1drive_cloud::transfer_pool::Class;
use k1drive_cloud::{CloudDrive, CloudError, CloudItemId, CloudItemKind, CloudItemState, WriteKind};
use k1drive_tree::{ConfirmedItem, ContentHash, ContentVersion, DriveId, ItemKind, ItemPlace, ItemVersions, CloudItemReference, RecordedRequest, RequestRecord, StepCommitOutcome, TreeError, TreeStore};

use super::confirmed_item::{confirm_sent_content, decide_precondition, holds_content, is_empty_file, to_confirmed_item, to_sent_name, KnownContent};
use super::cloud_refusal::decide_read_refusal;
use super::CloudAccess;
use crate::sync_parts::step_outcome::{StepFailure, StepOutcome, StepRefusal};

/// A request that changes the cloud, by what it asked: what is compared with the cloud to
/// tell whether it went through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SentRequest<'a> {
    /// A directory made in `parent` under `name`, with the id `requested_id` where one was
    /// asked for. Read: `read_item` of that id; without one, `read_child` of that place.
    MakeDirectory { parent: &'a CloudItemReference, name: &'a OsStr, requested_id: Option<&'a CloudItemId> },
    /// A file with the content of `sent_hash` made in `parent` under `name`, with the id
    /// `requested_id` where one was asked for. Read: as a directory made.
    SendNewFile { parent: &'a CloudItemReference, name: &'a OsStr, sent_hash: &'a ContentHash, sent_size: u64, requested_id: Option<&'a CloudItemId> },
    /// The content of `sent_hash` sent into the item. Read: `read_item`.
    SendContent { sent_hash: &'a ContentHash, sent_size: u64 },
    /// The item sent into `parent` under `name`. Read: `read_item`.
    SendMove { parent: &'a CloudItemReference, name: &'a OsStr },
    /// The removal of the item, a file or a directory. Read: `read_item`.
    SendRemoval,
}

impl<'a> SentRequest<'a> {
    /// What the read of the request's outcome asks about, whose drive it is asked of: the
    /// directory a new item was made in, else the item itself (`item`'s binding).
    fn read_reference(&self, item: &'a ItemVersions) -> Option<&'a CloudItemReference> {
        match self {
            SentRequest::MakeDirectory { parent, .. } | SentRequest::SendNewFile { parent, .. } => Some(parent),
            SentRequest::SendContent { .. } | SentRequest::SendMove { .. } | SentRequest::SendRemoval => item.cloud_item.as_ref(),
        }
    }

    /// What the step that sent the request, of `item`, knows of the content it is answered with.
    fn known_content(&self, item: &'a ItemVersions) -> KnownContent<'a> {
        match *self {
            SentRequest::SendNewFile { sent_hash, sent_size, .. } | SentRequest::SendContent { sent_hash, sent_size } => KnownContent::Sent { size: sent_size, hash: sent_hash },
            SentRequest::SendMove { .. } => KnownContent::of_moved(item),
            SentRequest::MakeDirectory { .. } | SentRequest::SendRemoval => KnownContent::Nothing,
        }
    }

    /// The request `recorded` says was sent. A content on record is an empty one: any other is sent
    /// through an upload session, which is its record (`content_upload`).
    pub(crate) fn of_record(recorded: &'a RecordedRequest) -> Self {
        match recorded {
            RecordedRequest::MakeDirectory { parent, name, requested_id } => SentRequest::MakeDirectory { parent, name, requested_id: requested_id.as_ref() },
            RecordedRequest::SendNewFile { parent, name, sent_hash, requested_id } => SentRequest::SendNewFile { parent, name, sent_hash, sent_size: 0, requested_id: requested_id.as_ref() },
            RecordedRequest::SendContent { sent_hash } => SentRequest::SendContent { sent_hash, sent_size: 0 },
            RecordedRequest::SendMove { parent, name } => SentRequest::SendMove { parent, name },
            RecordedRequest::SendFileRemoval | RecordedRequest::SendDirectoryRemoval | RecordedRequest::SendShortcutRemoval => SentRequest::SendRemoval,
        }
    }
}

/// What became of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LostAnswerFate {
    /// The cloud has what the request asked: the item as it is now, for the step's commit;
    /// none for a removal, whose item is gone.
    WentThrough(Option<ConfirmedItem>),
    /// The cloud has the item as the step was planned from it — it meets the precondition
    /// the request was guarded with (`confirmed_item::decide_precondition`,
    /// `CloudDrive::meets_precondition`) —, or nothing at the place a new item was sent to:
    /// the request changed nothing.
    DidNotGoThrough,
    /// The cloud has the item neither as planned nor as asked, or does not have an item
    /// that was to be moved or filled: another change, which a listing brings.
    ItemChanged,
    /// Another item holds the place a new item was sent to — one a row is bound to, of
    /// another kind or content, or a directory that is not empty —, spelt so by the cloud.
    NameHeld { holder_name: OsString },
}

/// What the cloud has where a request names, with what the store says of it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FoundItem {
    pub(crate) item: CloudItemState,
    /// Whether a row is bound to it: a listing told of it already.
    pub(crate) is_bound: bool,
    /// Whether it is an empty file at a place where the step memory names an upload
    /// session or an opening of this folder (`ItemReader::list_empty_file_sessions`,
    /// `list_opening_windows`): the empty file of that session, which no step adopts — a
    /// cancel of the session would take the item.
    pub(crate) is_held_by_upload_session: bool,
}

/// What a read of the cloud that gave no fate leaves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FailedRead {
    /// Nothing certain was answered — the network, a timeout, a throttle, a fault of the
    /// service, a sign-out, a token the service rejects, the store —: asked again later,
    /// the read may say what became of the request.
    NothingCertain(StepOutcome),
    /// The cloud answered for certain, and not with the item nor with "nothing is there"
    /// (`CloudError::Failed`), an item that cannot be read as one, a request that names
    /// nothing to read. Asked again it answers the same: what
    /// became of the request is not learnt by reading, and a listing is what is left.
    RefusedForCertain(StepOutcome),
}

impl FailedRead {
    /// The outcome of a step that ends with this read.
    pub(crate) fn into_outcome(self) -> StepOutcome {
        match self {
            FailedRead::NothingCertain(outcome) | FailedRead::RefusedForCertain(outcome) => outcome,
        }
    }
}

/// What a read that failed with `error` leaves: certain when the cloud answered so
/// (`CloudError::Failed`). Trouble of the sign-in passes, and says nothing of the item.
/// Pure.
fn decide_failed_read(error: CloudError) -> FailedRead {
    let is_certain = matches!(error, CloudError::Failed(_));
    let outcome = StepOutcome::Refused(decide_read_refusal(error));
    match is_certain {
        true => FailedRead::RefusedForCertain(outcome),
        false => FailedRead::NothingCertain(outcome),
    }
}

/// What became of `request` about `item`, from what the cloud has now at the place the
/// request names (`found`: the item read, none when the cloud has none there) and what the
/// store says of what was found. Pure. A new item made with an id the step asked for is
/// read by that id: found, the request went through, as nothing else has the id; not
/// found, it did not (`docs/design/google-drive.md` §3.2). A file found so with another
/// content than was sent was changed since by another client: never committed as what was
/// sent, it is `NameHeld`, as a file of the name with another content is. Without one, a new item is the
/// step's own only when no row is bound to it, a file only when it is not the empty file of
/// an upload session of this folder besides, and a directory only when it is empty besides
/// (`child_count` is 0; a count that is not given counts as not empty): the step's own
/// request made an empty directory, and one with something in it is another client's of
/// the same name that no listing brought yet, whose content no row knows — adopted, an
/// unguarded removal would take it. Such a directory is `NameHeld`, and the plan merges
/// the two rows once a listing brought it with what is in it. A move went through when the
/// item is in `parent` under `name` as the cloud spells both, a web link's name with the
/// extension the folder shows it under; a content when the item holds `sent_hash`
/// (`confirmed_item::holds_content`). Whether the item is as planned, and the hash of an
/// empty content, are the drive's to say (`CloudDrive::meets_precondition`,
/// `CloudDrive::content_hasher`), which is not asked over the network. An answer that
/// cannot be read as an item (`confirmed_item::to_confirmed_item`) is the failure.
pub(crate) fn decide_lost_answer_fate(request: &SentRequest<'_>, item: &ItemVersions, found: Option<&FoundItem>, drive_id: &DriveId, drive: &dyn CloudDrive) -> Result<LostAnswerFate, StepFailure> {
    let empty_hash = drive.content_hasher().finish();
    let went_through = |found: &CloudItemState| Ok(LostAnswerFate::WentThrough(Some(to_confirmed_item(found, drive_id, request.known_content(item))?)));
    let name_held = |found: &CloudItemState, sent_name: &OsStr| LostAnswerFate::NameHeld { holder_name: if found.name.is_empty() { sent_name.to_owned() } else { OsString::from(&found.name) } };
    let has_sent_content = |found: &CloudItemState, sent_hash: &ContentHash| holds_content(found, sent_hash, &empty_hash);
    let Some(FoundItem { item: found, is_bound, is_held_by_upload_session }) = found else {
        return Ok(match request {
            SentRequest::MakeDirectory { .. } | SentRequest::SendNewFile { .. } => LostAnswerFate::DidNotGoThrough,
            SentRequest::SendRemoval => LostAnswerFate::WentThrough(None),
            SentRequest::SendContent { .. } | SentRequest::SendMove { .. } => LostAnswerFate::ItemChanged,
        });
    };
    match request {
        SentRequest::MakeDirectory { requested_id: Some(_), .. } => went_through(found),
        SentRequest::SendNewFile { requested_id: Some(_), name, sent_hash, .. } => match has_sent_content(found, sent_hash) {
            true => went_through(found),
            false => Ok(name_held(found, name)),
        },
        SentRequest::MakeDirectory { name, .. } => {
            let is_empty_directory = found.kind == CloudItemKind::Directory && found.child_count == Some(0);
            match is_empty_directory && !is_bound {
                true => went_through(found),
                false => Ok(name_held(found, name)),
            }
        }
        SentRequest::SendNewFile { name, sent_hash, .. } => match has_sent_content(found, sent_hash) && !is_bound && !is_held_by_upload_session {
            true => went_through(found),
            false => Ok(name_held(found, name)),
        },
        SentRequest::SendContent { sent_hash, .. } if has_sent_content(found, sent_hash) => went_through(found),
        SentRequest::SendMove { parent, name } if found.parent.as_ref().is_some_and(|at| at.item_id.as_str().eq_ignore_ascii_case(parent.item_id.as_str())) && k1drive_tree::name_in_store_of(found) == *name => {
            went_through(found)
        }
        SentRequest::SendContent { .. } | SentRequest::SendMove { .. } | SentRequest::SendRemoval => {
            let kind = match request {
                SentRequest::SendContent { .. } => WriteKind::Content,
                _ => WriteKind::Item,
            };
            // Never as planned for an item with nothing to be guarded by.
            let is_as_planned = decide_precondition(item, kind).is_some_and(|precondition| drive.meets_precondition(found, &precondition, kind));
            match is_as_planned {
                true => Ok(LostAnswerFate::DidNotGoThrough),
                false => Ok(LostAnswerFate::ItemChanged),
            }
        }
    }
}

/// The item of the cloud `item_id`; `None` when the cloud has none of that id.
async fn read_by_id(drive: &dyn CloudDrive, item_id: &CloudItemId) -> Result<Option<CloudItemState>, CloudError> {
    match drive.read_item(item_id).await {
        Ok(found) => Ok(Some(found)),
        Err(CloudError::NotFound) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Commits the answer of the request `record` says was sent, which went through, as its
/// step would have: `versions` are those of the row as it is now, `confirmed` the item as
/// the cloud has it (none for a removal). In the caller's job of the store, under the
/// tree lock. A file is confirmed with no session: a request on record sent an empty
/// file by one request.
fn commit_settled_request(store: &mut TreeStore, record: &RequestRecord, versions: &ItemVersions, confirmed: Option<&ConfirmedItem>) -> Result<StepCommitOutcome, TreeError> {
    match (&record.request, confirmed) {
        (RecordedRequest::MakeDirectory { parent, name, .. }, Some(made)) => store.item_store().commit_make_directory(versions, parent, name, made),
        (RecordedRequest::SendNewFile { parent, name, .. }, Some(made)) => store.item_store().commit_send_new_file(versions, parent, name, made, None),
        (RecordedRequest::SendContent { .. }, Some(sent)) => store.item_store().commit_send_content(versions, sent, None),
        (RecordedRequest::SendMove { parent, name }, Some(moved)) => store.item_store().commit_send_move(versions, parent, name, moved),
        (RecordedRequest::SendFileRemoval, None) => store.item_store().commit_send_file_removal(versions),
        (RecordedRequest::SendDirectoryRemoval, None) => {
            // Of all the rows say the cloud has below the directory, as they are now, what the two sides agreed on: the commit asks that it is what was removed here, and that there is nothing else.
            let below = store.item_store().list_below_in_cloud(versions.local_item_id)?;
            let below: Vec<ItemVersions> = below.iter().filter(|row| row.synced_place.is_some() || row.synced_content.is_some()).map(ItemVersions::of).collect();
            store.item_store().commit_send_directory_removal(versions, &below)
        }
        (RecordedRequest::SendShortcutRemoval, None) => store.item_store().commit_send_shortcut_removal(versions),
        // A fate that does not fit its request writes nothing.
        (RecordedRequest::MakeDirectory { .. } | RecordedRequest::SendNewFile { .. } | RecordedRequest::SendContent { .. } | RecordedRequest::SendMove { .. }, None) | (RecordedRequest::SendFileRemoval | RecordedRequest::SendDirectoryRemoval | RecordedRequest::SendShortcutRemoval, Some(_)) => {
            Ok(StepCommitOutcome::RowsChanged)
        }
    }
}

/// `versions`, as the row is now, as the commit of `request` is given them: the commit takes
/// the local content of the versions for the one that was sent, and a program may have
/// written the file since. A content sent is known by its hash (`sent_hash`), and a local
/// content that is not known to be that one is left out: what was confirmed is then what
/// the two sides agreed on, and the local content stays to be sent.
fn as_sent(mut versions: ItemVersions, request: &RecordedRequest, empty_hash: &ContentHash) -> ItemVersions {
    let (RecordedRequest::SendNewFile { sent_hash, .. } | RecordedRequest::SendContent { sent_hash }) = request else { return versions };
    let is_sent = |content: &ContentVersion| match content {
        ContentVersion::Hashed { hash: Some(hash), .. } => hash == sent_hash,
        // Empty is empty, whatever else the version says.
        _ => content.size() == 0 && sent_hash == empty_hash,
    };
    if let Some(local) = versions.local.as_mut().filter(|local| !local.content.as_ref().is_some_and(is_sent)) {
        local.content = None;
    }
    versions
}

/// What reads the cloud for what became of a step's request.
#[derive(Clone)]
pub(crate) struct LostAnswers {
    cloud: CloudAccess,
    /// Held across the commit of a record whose request went through, and nothing else.
    tree_lock: Arc<tokio::sync::Mutex<()>>,
}

impl LostAnswers {
    /// Made by the folder's start, with the folder's tree lock.
    pub fn new(cloud: CloudAccess, tree_lock: Arc<tokio::sync::Mutex<()>>) -> Self {
        Self { cloud, tree_lock }
    }

    /// What the cloud has now where `request` names: one read, with a `Class::Metadata`
    /// slot of the pool for itself. `Ok(None)` when nothing is there.
    async fn read_requested_item(&self, item: &ItemVersions, request: &SentRequest<'_>) -> Result<Option<CloudItemState>, FailedRead> {
        let drive = self.asked_drive(item, request);
        let _slot = self.cloud.pool.acquire(Class::Metadata).await;
        let read = match request {
            SentRequest::MakeDirectory { requested_id: Some(requested_id), .. } | SentRequest::SendNewFile { requested_id: Some(requested_id), .. } => read_by_id(drive.as_ref(), requested_id).await,
            SentRequest::MakeDirectory { parent, name, .. } | SentRequest::SendNewFile { parent, name, .. } => {
                let name = to_sent_name(name).map_err(|refusal| FailedRead::RefusedForCertain(StepOutcome::Refused(refusal)))?;
                drive.read_child(&parent.item_id, name).await
            }
            SentRequest::SendContent { .. } | SentRequest::SendMove { .. } | SentRequest::SendRemoval => {
                let Some(cloud_item) = &item.cloud_item else {
                    return Err(FailedRead::RefusedForCertain(StepOutcome::Failed(StepFailure::AnswerUnreadable { detail: format!("item {} has no item of the cloud to read", item.local_item_id) })));
                };
                read_by_id(drive.as_ref(), &cloud_item.item_id).await
            }
        };
        let read = match (read, request) {
            (Ok(Some(found)), SentRequest::SendNewFile { sent_hash, .. } | SentRequest::SendContent { sent_hash, .. }) => confirm_sent_content(drive.as_ref(), found, sent_hash).await.map(Some),
            (read, _) => read,
        };
        read.map_err(decide_failed_read)
    }

    /// The drive the outcome of `request` about `item` is read of (`SentRequest::read_reference`);
    /// the account's own for a request with nothing to read by, which the read refuses.
    fn asked_drive(&self, item: &ItemVersions, request: &SentRequest<'_>) -> Arc<dyn CloudDrive> {
        match request.read_reference(item) {
            Some(reference) => self.cloud.drive_of(reference),
            None => Arc::clone(self.cloud.own_drive()),
        }
    }

    /// What the store says of `found`, read for `request` about `item`: whether a row is
    /// bound to it, and, for an empty file found where a new file was sent, whether the
    /// step memory names an upload session or an opening at that place.
    async fn describe_found_item(&self, item: &ItemVersions, request: &SentRequest<'_>, found: CloudItemState) -> Result<FoundItem, TreeError> {
        // In the drive it was read of, as that drive's id is spelt in the store.
        let drive_id = request.read_reference(item).map_or_else(|| self.cloud.drive_id.clone(), |reference| reference.drive_id.clone());
        let reference = CloudItemReference { drive_id, item_id: found.item.item_id.clone() };
        let local_directory = item.local.as_ref().and_then(|local| local.place.as_ref()).map(|place| place.parent_local_item_id);
        let is_empty = is_empty_file(&found, &self.asked_drive(item, request).content_hasher().finish());
        let empty_file_place = match (request, local_directory) {
            (SentRequest::SendNewFile { name, .. }, Some(parent_local_item_id)) if is_empty => Some(ItemPlace { parent_local_item_id, name: (*name).to_owned() }),
            _ => None,
        };
        let (is_bound, is_held_by_upload_session) = self
            .cloud
            .store
            .read_items(move |items| {
                let is_held = match &empty_file_place {
                    Some(place) => !items.list_empty_file_sessions(place)?.is_empty() || !items.list_opening_windows(place)?.is_empty(),
                    None => false,
                };
                Ok((items.find_bound_item(&reference)?.is_some(), is_held))
            })
            .await?;
        Ok(FoundItem { item: found, is_bound, is_held_by_upload_session })
    }

    /// What became of `request`, by ONE read of the cloud (`read_item`, or `read_child`, as
    /// the case of [`SentRequest`] says), what the store says
    /// of what was found (`ItemReader::find_bound_item`; the sessions and openings at the
    /// place of an empty file), and
    /// [`decide_lost_answer_fate`]. Nothing there is no failed read: it is
    /// `found: None`. Any other `CloudError` is a [`FailedRead`], its outcome read by
    /// `cloud_refusal::decide_read_refusal` (a lost answer of a read is
    /// `StepRefusal::Transient`), and certain or not as the cloud answered. Each read takes a
    /// `Class::Metadata` slot of the pool for itself and lets it go with its answer.
    ///
    /// Called for a request that was certainly refused and whose refusal an earlier try
    /// of the same step may explain — a taken name of `MakeDirectory`, a changed item of
    /// `SendMove` and of `SendContent`, an upload session found gone —, and
    /// for a request whose answer said nothing certain.
    pub(crate) async fn read_request_outcome(&self, item: &ItemVersions, request: SentRequest<'_>) -> Result<LostAnswerFate, FailedRead> {
        let found = match self.read_requested_item(item, &request).await? {
            Some(found) => Some(self.describe_found_item(item, &request, found).await.map_err(|error| FailedRead::NothingCertain(StepOutcome::Failed(StepFailure::Store { detail: error.to_string() })))?),
            None => None,
        };
        decide_lost_answer_fate(&request, item, found.as_ref(), &self.cloud.drive_id, self.asked_drive(item, &request).as_ref()).map_err(|failure| FailedRead::RefusedForCertain(StepOutcome::Failed(failure)))
    }

    /// Settles `record`, a request that left and whose answer was never committed: reads
    /// what became of it as [`read_request_outcome`](Self::read_request_outcome) does,
    /// with the versions of the row as it is now — the row of the record's item, or, for
    /// a request about an item of the cloud, the row that has that binding now.
    /// `WentThrough`: the answer is committed as the step would have, under the tree
    /// lock, in one job of the store with the record's end; a commit that finds the rows
    /// changed, or that the store refuses, writes nothing, and the record goes all the
    /// same: a listing brings what the cloud has. Any other fate: the record goes, and the
    /// next plan sends what is unsent. A record whose row went, or whose item of
    /// the cloud no row is bound to any more, goes with nothing read. A read the cloud
    /// refuses for certain (`FailedRead::RefusedForCertain`) ends the record too, as
    /// [`SettledRecord::LeftToListing`]: reading will never say what became of the
    /// request, and the caller asks for a listing cycle.
    ///
    /// The record that goes is the one that was given and no later one
    /// (`StepMemory::forget_request_record_as_read`): a step of the item that ran
    /// meanwhile committed and forgot it, and may have written its own; then nothing is
    /// committed here.
    ///
    /// `Err` when nothing certain could be read — the network, a throttle, a sign-out,
    /// the store: the record stands, and with it its item and its destination
    /// stay busy; the refusal says why, and when the cloud named a time. Nothing is
    /// marked on disk and no event is answered for a record committed here. A directory
    /// made in the cloud so has no item id on disk: after a lost store it is sent as new,
    /// its taken name finds a directory that is not empty, and the plan merges the two rows.
    pub(crate) async fn settle_lost_answer(&self, record: &RequestRecord) -> Result<SettledRecord, StepRefusal> {
        let store_failure = |error: TreeError| StepRefusal::Transient { detail: format!("the store: {error}") };
        let (item, cloud_item) = (record.item, record.cloud_item.clone());
        let row = self
            .cloud
            .store
            .read_items(move |items| match &cloud_item {
                Some(cloud_item) => items.find_bound_item(cloud_item),
                None => items.find_item(item),
            })
            .await
            .map_err(store_failure)?;
        let forget = |settled: SettledRecord| {
            let read = record.clone();
            async move { self.cloud.store.call(move |store| store.step_memory().forget_request_record_as_read(&read)).await.map(|_| settled).map_err(store_failure) }
        };
        let Some(row) = row else { return forget(SettledRecord::Settled).await };
        let versions = ItemVersions::of(&row);
        let fate = match self.read_request_outcome(&versions, SentRequest::of_record(&record.request)).await {
            Ok(fate) => fate,
            Err(FailedRead::RefusedForCertain(outcome)) => {
                tracing::warn!("what became of the request of item {} cannot be read from the cloud ({outcome:?}): a listing is what is left", record.item);
                return forget(SettledRecord::LeftToListing).await;
            }
            Err(FailedRead::NothingCertain(StepOutcome::Refused(refusal))) => return Err(refusal),
            Err(FailedRead::NothingCertain(outcome)) => return Err(StepRefusal::Transient { detail: format!("{outcome:?}") }),
        };
        let LostAnswerFate::WentThrough(confirmed) = fate else { return forget(SettledRecord::Settled).await };
        let empty_hash = self.asked_drive(&versions, &SentRequest::of_record(&record.request)).content_hasher().finish();
        let versions = as_sent(versions, &record.request, &empty_hash);
        // A file and a directory are told apart by the request; a kind that is not the row's writes nothing.
        let is_of_kind = match &record.request {
            RecordedRequest::MakeDirectory { .. } | RecordedRequest::SendDirectoryRemoval | RecordedRequest::SendShortcutRemoval => row.kind == ItemKind::Directory,
            RecordedRequest::SendNewFile { .. } | RecordedRequest::SendContent { .. } | RecordedRequest::SendFileRemoval => row.kind == ItemKind::File,
            RecordedRequest::SendMove { .. } => true,
        };
        let record = record.clone();
        let _tree = self.tree_lock.lock().await;
        self.cloud
            .store
            .call(move |store| {
                // A step of the item ran since the record was read: the record is gone, or is that step's.
                let is_standing = store.read_items(|items| Ok(items.list_request_records(usize::MAX)?.contains(&record)))?;
                if !is_standing {
                    return Ok(SettledRecord::Settled);
                }
                if is_of_kind {
                    match commit_settled_request(store, &record, &versions, confirmed.as_ref()) {
                        Ok(StepCommitOutcome::Written) => tracing::info!("the request of item {} whose answer was lost went through: its answer is written", record.item),
                        Ok(StepCommitOutcome::RowsChanged) => {}
                        Err(error) => tracing::warn!("the answer of the request of item {} that went through is not written: {error}", record.item),
                    }
                }
                store.step_memory().forget_request_record_as_read(&record)?;
                Ok(SettledRecord::Settled)
            })
            .await
            .map_err(store_failure)
    }
}

/// How a record that stood ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettledRecord {
    /// What became of its request is known, and written where it went through.
    Settled,
    /// The cloud refuses the read for certain: the record went with nothing learnt, and a
    /// listing cycle is to be asked for, which brings what the cloud has.
    LeftToListing,
}

#[cfg(test)]
mod tests;
