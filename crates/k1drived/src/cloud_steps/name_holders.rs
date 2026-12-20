//! Who holds a name the cloud answered is taken, for a new file: the first of the two
//! causes no listing shows (`docs/design/sync.md` §7.3, `docs/design/writes.md` §4.4) —
//! the empty file of an upload session that holds the name — and the adoption
//! of the step's own earlier upload.
//!
//! **State owned:** when a session of another item that names no end was first seen
//! holding a name, for this run of the folder's sync ([`NameHolders`], in memory, shared
//! by its copies): such a session counts as ended a day after. All else is read: the
//! holder from the cloud and, from the step memory, the upload sessions whose empty file
//! holds the place and the windows in which this folder was about to open one there.
//!
//! **Answers for:** a taken name never making a conflict copy of the folder's own empty file,
//! and never a loop: this folder's own is removed, an unknown one's is waited for, and
//! any other holder is the plan's (`StepRefusal::NameTaken`, kept as a taken name).
//!
//! **Tested without the rest**, a test per case of [`NameHolder`], then against the
//! fixture's fake OneDrive:
// test: no_holder_by_now_is_a_name_that_is_free
// test: the_holder_of_a_name_a_move_found_taken_is_answered_as_cloud_spells_it
// test: the_empty_file_of_a_session_nothing_goes_on_with_is_cancelled
// test: an_empty_unlisted_file_made_within_an_opening_window_is_this_folders_and_is_removed
// test: an_empty_unlisted_file_made_outside_every_window_is_waited_for
// test: the_sessions_at_the_place_decide_before_the_holder_is_looked_at
// test: a_holder_with_no_session_of_this_folder_is_told_by_what_it_is
// test: an_own_empty_file_cloud_does_not_remove_is_waited_for
// test: another_items_session_is_waited_for_until_it_ended_and_forgotten_then
// test: a_file_with_the_hash_sent_that_no_row_is_bound_to_is_adopted_and_any_other_holder_is_another_item
// test: where_an_unfinished_upload_holds_nothing_no_session_and_no_empty_file_holds_a_name

use std::ffi::{OsStr, OsString};
use std::sync::{Arc, Mutex};

use k1drive_cloud::transfer_pool::Class;
use k1drive_cloud::{CloudError, CloudItemKind, CloudItemState, UnfinishedUpload};
use k1drive_tree::{ConfirmedItem, ContentHash, EmptyFileSession, ItemPlace, ItemVersions, LocalItemId, CloudItemReference, OpeningWindow, UploadSessionAddress};

use super::confirmed_item::{confirm_sent_content, holds_content, is_empty_file, to_confirmed_item, to_precondition_of_answer, to_sent_name, KnownContent};
use super::cloud_refusal::{decide_read_refusal, decide_refusal, RefusedRequest};
use super::session_cancellations::SessionCancellations;
use super::CloudAccess;
use crate::sync_parts::step_outcome::{StepFailure, StepOutcome, StepRefusal};

/// How far the cloud's clock may be behind or ahead of this computer's when the time an
/// empty file was made is compared with an opening's window, in seconds.
const CLOCK_SLACK: i64 = 5 * 60;

/// How long after it was first seen holding a name a session of another item that names
/// no end counts as ended, in seconds: a day, the longest an abandoned empty file of an
/// upload session was seen to live in the cloud.
const SESSION_WITH_NO_END_KEPT: i64 = 24 * 60 * 60;

/// What is known of a taken name, gathered before the decision.
#[derive(Debug, Clone)]
pub(crate) struct NameHolderFacts {
    /// What the cloud has under the name now; `None` when nothing is there any more.
    pub(crate) holder: Option<CloudItemState>,
    /// What an upload session holds at the service while it is not finished
    /// (`CloudCapabilities::unfinished_upload`): where it holds nothing, no session and
    /// no empty file of one holds a name.
    pub(crate) unfinished_upload: UnfinishedUpload,
    /// The holder as a commit takes it, when it can be read as one
    /// ([`to_holder_item`]).
    pub(crate) holder_item: Option<ConfirmedItem>,
    /// Whether a row is bound to the holder: a listing told of it already.
    pub(crate) is_holder_bound: bool,
    /// The hash of the content this step sends, when it was computed.
    pub(crate) sent_hash: Option<ContentHash>,
    /// The hash of an empty content, of the cloud's kind: an empty holder the cloud gives no
    /// hash of holds it.
    pub(crate) empty_hash: ContentHash,
    /// The upload sessions whose empty file holds the place
    /// (`ItemReader::list_empty_file_sessions`).
    pub(crate) empty_file_sessions: Vec<EmptyFileSession>,
    /// The times between which this folder was about to open a session there
    /// (`ItemReader::list_opening_windows`).
    pub(crate) opening_windows: Vec<OpeningWindow>,
    /// When each session of another item that names no end was first seen holding a
    /// name, Unix seconds: what [`NameHolders`] keeps.
    pub(crate) sessions_first_seen: Vec<(UploadSessionAddress, i64)>,
}

/// Who holds the name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NameHolder {
    /// Nobody by now: the request is sent again.
    Nobody,
    /// The empty file of this item's own session (`EmptyFileSession::Continued` of this
    /// item): the upload goes on in it.
    OwnSession,
    /// The empty file of another item's live session (`EmptyFileSession::Continued` of
    /// another item, whose `expires_at` is not past at `now`; one that names no end is
    /// live for a day after it was first seen holding the name): the step
    /// waits for it, as `StepRefusal::NameHeldByUploadSession`.
    AnotherItemsSession,
    /// The empty file of another item's session whose `expires_at` is past at `now`, or
    /// which names no end and was first seen holding the name a day ago or longer: the
    /// session ended by itself, whether its item has a step or not (it may be left here,
    /// or wait for the user). This step says so
    /// (`StepMemory::forget_ended_upload_session` of that item and address), and the
    /// request is sent again.
    AnotherItemsEndedSession { item: LocalItemId, address: UploadSessionAddress },
    /// The empty file of a session nothing goes on with: cancelled, then the request sent
    /// again.
    AbandonedSession(UploadSessionAddress),
    /// An empty file no listing told of, made within a window in which this folder was
    /// about to open a session there (the clock's slack: 5 minutes, [`CLOCK_SLACK`]):
    /// provably this folder's own, removed, then the request sent again.
    OwnEmptyFile(CloudItemReference),
    /// A file no row is bound to that holds the content sent: this step's own earlier
    /// upload, adopted. Before `UnknownEmptyFile` on purpose: an empty file is sent by
    /// one request with no opening kept, so the replay of one whose answer was lost finds
    /// an empty file no listing told of, and adopts it; after the cases above, so that an empty file a
    /// session or an opening of this folder explains is never adopted — a cancel of that
    /// session would take the item.
    OwnEarlierUpload(ConfirmedItem),
    /// An empty file no listing told of, of nobody known, where the content sent is not
    /// empty: the step waits for it. Never copied, never removed.
    UnknownEmptyFile,
    /// Another item, spelt so by the cloud.
    AnotherItem { holder_name: OsString },
}

/// Who holds the name, from `facts`. Pure; the first case that holds, in the order of
/// [`NameHolder`]'s cases. `now` is the clock's, for the windows and for the end of
/// another item's session. A session is "this item's own" by `item.local_item_id`. Where
/// an unfinished upload holds nothing ([`UnfinishedUpload::HoldsNothing`]), the cases of a
/// session and of an empty file are not: the holder is the step's own earlier upload or
/// another item.
pub(crate) fn decide_name_holder(facts: &NameHolderFacts, item: &ItemVersions, now: i64) -> NameHolder {
    let Some(holder) = &facts.holder else { return NameHolder::Nobody };
    let holds_its_name = match facts.unfinished_upload {
        UnfinishedUpload::HoldsItsName => true,
        UnfinishedUpload::HoldsNothing => false,
    };
    if holds_its_name {
        if let Some(session_holder) = decide_session_holder(facts, item, now) {
            return session_holder;
        }
    }
    let holder_name = || NameHolder::AnotherItem { holder_name: holder.name.clone().into() };
    // A holder that cannot be read as an item is nobody's to adopt or to remove.
    let Some(holder_item) = &facts.holder_item else { return holder_name() };
    let is_unlisted_file = holder.kind == CloudItemKind::File && !facts.is_holder_bound;
    let is_empty = is_empty_file(holder, &facts.empty_hash);
    let is_made_within_window = holder
        .created_at
        .is_some_and(|made_at| facts.opening_windows.iter().any(|window| window.first_at - CLOCK_SLACK <= made_at && made_at <= window.last_unknown_at + CLOCK_SLACK));
    if holds_its_name && is_unlisted_file && is_empty && is_made_within_window {
        return NameHolder::OwnEmptyFile(holder_item.item.clone());
    }
    let has_sent_content = facts.sent_hash.as_ref().is_some_and(|sent_hash| holds_content(holder, sent_hash, &facts.empty_hash));
    if is_unlisted_file && has_sent_content {
        return NameHolder::OwnEarlierUpload(holder_item.clone());
    }
    if holds_its_name && is_unlisted_file && is_empty {
        return NameHolder::UnknownEmptyFile;
    }
    holder_name()
}

/// `holder` as a commit takes it, `None` when it cannot be read as an item
/// (`confirmed_item::to_confirmed_item`). One the cloud gives no valid size has the size its hash
/// tells: none for the hash of no bytes (`empty_hash`), and that of the content this step sends
/// (`sent`: its hash and its size). Any other cannot be read. Pure.
fn to_holder_item(holder: &CloudItemState, drive_id: &k1drive_tree::DriveId, sent: Option<(&ContentHash, u64)>, empty_hash: &ContentHash) -> Option<ConfirmedItem> {
    let known = match sent {
        _ if is_empty_file(holder, empty_hash) => KnownContent::Sent { size: 0, hash: empty_hash },
        Some((hash, size)) => KnownContent::Sent { size, hash },
        None => KnownContent::Nothing,
    };
    to_confirmed_item(holder, drive_id, known).ok()
}

/// The session that holds the name, of the cases before the holder is looked at:
/// [`NameHolder::OwnSession`], [`NameHolder::AnotherItemsSession`],
/// [`NameHolder::AnotherItemsEndedSession`] and [`NameHolder::AbandonedSession`]; `None`
/// where no session of this folder is at the place. Pure.
fn decide_session_holder(facts: &NameHolderFacts, item: &ItemVersions, now: i64) -> Option<NameHolder> {
    let sessions = &facts.empty_file_sessions;
    if sessions.iter().any(|session| matches!(session, EmptyFileSession::Continued { item: owner, .. } if *owner == item.local_item_id)) {
        return Some(NameHolder::OwnSession);
    }
    let is_ended = |address: &UploadSessionAddress, expires_at: Option<i64>| match expires_at {
        Some(expires_at) => expires_at < now,
        None => facts.sessions_first_seen.iter().any(|(seen, first_seen_at)| seen == address && now.saturating_sub(*first_seen_at) >= SESSION_WITH_NO_END_KEPT),
    };
    let mut ended_session = None;
    for session in sessions {
        if let EmptyFileSession::Continued { item: owner, address, expires_at } = session {
            if !is_ended(address, *expires_at) {
                return Some(NameHolder::AnotherItemsSession);
            }
            ended_session.get_or_insert(NameHolder::AnotherItemsEndedSession { item: *owner, address: address.clone() });
        }
    }
    ended_session.or_else(|| sessions.iter().find_map(|session| if let EmptyFileSession::Abandoned { address } = session { Some(NameHolder::AbandonedSession(address.clone())) } else { None }))
}

/// What finds the holder of a taken name.
#[derive(Clone)]
pub(crate) struct NameHolders {
    cloud: CloudAccess,
    session_cancellations: SessionCancellations,
    /// When each session of another item that names no end was first seen holding a name.
    sessions_first_seen: Arc<Mutex<Vec<(UploadSessionAddress, i64)>>>,
}

impl NameHolders {
    pub fn new(cloud: CloudAccess, session_cancellations: SessionCancellations) -> Self {
        Self { cloud, session_cancellations, sessions_first_seen: Arc::default() }
    }

    /// What the cloud has under `name` in `parent` now; none when nothing is there. One
    /// read, with a slot of the pool for itself.
    /// One that seems to hold the content of `sent_hash` is confirmed (`confirm_sent_content`).
    async fn read_holder(&self, parent: &CloudItemReference, name: &OsStr, sent_hash: Option<&ContentHash>) -> Result<Option<CloudItemState>, StepOutcome> {
        let name = to_sent_name(name).map_err(StepOutcome::Refused)?;
        let _slot = self.cloud.pool.acquire(Class::Metadata).await;
        let drive = self.cloud.drive_of(parent);
        let read = match (drive.read_child(&parent.item_id, name).await, sent_hash) {
            (Ok(Some(holder)), Some(sent_hash)) => confirm_sent_content(drive.as_ref(), holder, sent_hash).await.map(Some),
            (read, _) => read,
        };
        read.map_err(|error| StepOutcome::Refused(decide_read_refusal(error)))
    }

    /// Notes the sessions of `sessions` that name no end as first seen at `now`, those
    /// that were not seen before; all that were seen, each with its time. One that ended
    /// goes from here when this part says so, and the rest with the run.
    fn note_sessions_seen(&self, sessions: &[EmptyFileSession], now: i64) -> Vec<(UploadSessionAddress, i64)> {
        let mut seen = crate::panic::lock(&self.sessions_first_seen);
        for session in sessions {
            if let EmptyFileSession::Continued { address, expires_at: None, .. } = session {
                if !seen.iter().any(|(known, _)| known == address) {
                    seen.push((address.clone(), now));
                }
            }
        }
        seen.clone()
    }

    /// After a taken name on `SendNewFile`: reads the holder (`read_child`), whether a
    /// row is bound to it (`ItemReader::find_bound_item`), and the step memory's sessions
    /// and windows at the place (`ItemReader::list_empty_file_sessions`,
    /// `list_opening_windows`; the place as the step memory names it: the directory of
    /// the place of `item.local`, under `name`), and
    /// decides ([`decide_name_holder`]). Then acts on what is the folder's own: cancels
    /// an abandoned session (`SessionCancellations::cancel_session`), removes its own
    /// empty file (`remove_item`, guarded by the tags just read),
    /// forgets another item's session that ended
    /// (`StepMemory::forget_ended_upload_session`), and once the place is resolved — the
    /// empty file removed, the name found free, or the holder not this folder's — calls
    /// `StepMemory::forget_upload_session_openings_at`. Answers what the step does next:
    /// for `Nobody`, `AbandonedSession`, `OwnEmptyFile` and `AnotherItemsEndedSession`
    /// the step sends its request once more, and a second taken name in the same step is
    /// `StepRefusal::NameHeldByUploadSession`: no step asks a third time. A cancel or a
    /// removal the cloud does not carry out answers `Err` with
    /// `StepRefusal::NameHeldByUploadSession` too; a read that fails, its refusal.
    /// `sent_hash` is the hash of the whole file (`LocalContentFile::hash`), which the
    /// runner reads for this call, and `sent_size` its length: that of an own earlier upload, which
    /// is known by the hash, where the cloud gives it no valid size.
    pub(crate) async fn find_name_holder(&self, item: &ItemVersions, parent: &CloudItemReference, name: &OsStr, sent_hash: Option<&ContentHash>, sent_size: u64) -> Result<NameHolder, StepOutcome> {
        let store_failure = |error: k1drive_tree::TreeError| StepOutcome::Failed(StepFailure::Store { detail: error.to_string() });
        let Some(local_place) = item.local.as_ref().and_then(|local| local.place.as_ref()) else {
            return Err(StepOutcome::Failed(StepFailure::Store { detail: format!("item {} was planned to be sent with no local place", item.local_item_id) }));
        };
        let place = ItemPlace { parent_local_item_id: local_place.parent_local_item_id, name: name.to_owned() };
        let holder = self.read_holder(parent, name, sent_hash).await?;
        // In the directory's drive, as that drive's id is spelt in the store.
        let holder_reference = holder.as_ref().map(|holder| CloudItemReference { drive_id: parent.drive_id.clone(), item_id: holder.item.item_id.clone() });
        let read_place = place.clone();
        let (is_holder_bound, empty_file_sessions, opening_windows) = self
            .cloud
            .store
            .read_items(move |items| {
                let is_holder_bound = match &holder_reference {
                    Some(reference) => items.find_bound_item(reference)?.is_some(),
                    None => false,
                };
                Ok((is_holder_bound, items.list_empty_file_sessions(&read_place)?, items.list_opening_windows(&read_place)?))
            })
            .await
            .map_err(store_failure)?;
        let now = (self.cloud.clock)();
        let sessions_first_seen = self.note_sessions_seen(&empty_file_sessions, now);
        let drive = self.cloud.drive_of(parent);
        let empty_hash = drive.content_hasher().finish();
        let holder_item = holder.as_ref().and_then(|holder| to_holder_item(holder, &self.cloud.drive_id, sent_hash.map(|hash| (hash, sent_size)), &empty_hash));
        let unfinished_upload = drive.capabilities().unfinished_upload;
        let facts = NameHolderFacts { holder, unfinished_upload, holder_item, is_holder_bound, sent_hash: sent_hash.cloned(), empty_hash, empty_file_sessions, opening_windows, sessions_first_seen };
        let name_holder = decide_name_holder(&facts, item, now);
        let is_place_resolved = match &name_holder {
            NameHolder::Nobody | NameHolder::OwnEarlierUpload(_) | NameHolder::UnknownEmptyFile | NameHolder::AnotherItem { .. } => true,
            NameHolder::OwnSession | NameHolder::AnotherItemsSession => false,
            NameHolder::AnotherItemsEndedSession { item: owner, address } => {
                let (owner, address) = (*owner, address.clone());
                crate::panic::lock(&self.sessions_first_seen).retain(|(seen, _)| *seen != address);
                self.cloud.store.call(move |store| store.step_memory().forget_ended_upload_session(owner, &address)).await.map_err(store_failure)?;
                false
            }
            NameHolder::AbandonedSession(address) => {
                if !self.session_cancellations.cancel_session(address).await {
                    return Err(StepOutcome::Refused(StepRefusal::NameHeldByUploadSession));
                }
                false
            }
            NameHolder::OwnEmptyFile(empty_file) => {
                let precondition = facts.holder.as_ref().map(to_precondition_of_answer).unwrap_or_default();
                let removed = {
                    let _slot = self.cloud.pool.acquire(Class::Metadata).await;
                    drive.remove_item(&empty_file.item_id, &precondition).await
                };
                match removed {
                    Ok(()) | Err(CloudError::NotFound) => {
                        tracing::info!("the name of item {} was held in the cloud by the empty file of an upload session this folder opened: removed", item.local_item_id);
                        true
                    }
                    Err(error) => {
                        return Err(StepOutcome::Refused(match decide_refusal(&error) {
                            // Refused for now: said as it is, and the openings stay.
                            RefusedRequest::Settled(refusal @ (StepRefusal::Throttled { .. } | StepRefusal::SignedOut)) => refusal,
                            RefusedRequest::AnswerLost { detail } => StepRefusal::Transient { detail },
                            // Not carried out: the step waits for the session to end by itself.
                            _ => StepRefusal::NameHeldByUploadSession,
                        }));
                    }
                }
            }
        };
        if is_place_resolved {
            self.cloud.store.call(move |store| store.step_memory().forget_upload_session_openings_at(&place)).await.map_err(store_failure)?;
        }
        Ok(name_holder)
    }

    /// After a taken name on `SendMove`: the name of the item that holds `name` in `parent`,
    /// as the cloud spells it (`read_child`), for `StepRefusal::NameTaken`.
    /// `None` when nothing holds it by now: the step answers `StepRefusal::Transient`,
    /// and its next try sends the move again. A read that fails is the step's outcome.
    /// Nothing is adopted here: a move that went through before is answered as a changed
    /// item, not as a taken name, and is `LostAnswers`'.
    pub(crate) async fn find_holder_name(&self, parent: &CloudItemReference, name: &OsStr) -> Result<Option<OsString>, StepOutcome> {
        Ok(self.read_holder(parent, name, None).await?.map(|holder| if holder.name.is_empty() { name.to_owned() } else { OsString::from(holder.name) }))
    }
}

#[cfg(test)]
mod tests;
