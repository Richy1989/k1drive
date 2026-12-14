//! A file's revisions: the earlier contents OneDrive keeps of a file (`Files.Revisions`), and
//! the restore of one as its current content (`Files.RestoreRevision`). A revision is what
//! OneDrive, and every text a person reads, calls a version: `version` names a version of an
//! item in the store.
//!
//! **State owned:** none. A restore is a change in OneDrive, as one made in its web interface
//! is: nothing of it is recorded here. The next sync brings the restored content as an
//! ordinary change from OneDrive, through the guards and the plan's tables every such change
//! takes (`docs/design/writes.md` §4.2, `docs/design/sync.md` §6.3): an edit made here
//! meanwhile is kept as a conflict copy, and a file removed here meanwhile comes back.
//!
//! **Answers for:** whether a restore may be sent now ([`decide_restore`], pure), and the thin
//! steps around it: the folder's mount says which item a path is — nothing is opened, so
//! nothing is downloaded —, OneDrive is asked, and its answer becomes a refusal by name
//! (`docs/design/desktop.md` §2.4). No lock of the folder is taken: an answer OneDrive is slow
//! to give keeps nobody else waiting, and nothing of the folder's parts is held while it is
//! awaited. The request is counted in the service's `RestoreRequests` while it is in flight,
//! so that a switch to read-only waits for it before the account gives its token up, whatever
//! became of the folder's mount meanwhile.
//!
//! **Tested without the rest:** [`decide_restore`], a test per case; the steps over the
//! mount's fixture, with OneDrive in wiremock.
// test: nothing_holds_a_restore_of_a_file_the_two_sides_agree_on_or_that_is_not_downloaded
// test: what_holds_all_sending_holds_a_restore_too
// test: a_restore_is_not_held_by_an_unanswering_microsoft_or_the_first_listing
// test: a_read_only_folder_refuses_a_restore
// test: a_file_open_for_writing_refuses_a_restore
// test: a_file_changed_here_refuses_a_restore
// test: a_file_only_in_onedrive_lists_its_revisions_without_being_downloaded
// test: a_folder_and_a_file_onedrive_does_not_have_have_no_revisions
// test: a_restore_is_refused_before_anything_is_sent_when_the_case_says_so
// test: a_restore_of_a_file_changed_in_onedrive_since_its_revisions_were_read_is_never_sent
// test: a_restore_is_sent_guarded_by_the_etag_read_and_asks_for_a_sync
// test: a_throttled_restore_holds_the_folders_sending_and_is_refused_by_name
// test: a_throttle_answered_after_the_sync_was_replaced_holds_the_sync_that_runs_then
// test: an_answer_after_the_mount_was_made_again_asks_the_sync_that_runs_then_for_a_cycle
// test: an_answer_after_another_folder_was_registered_tells_it_nothing
// test: a_restored_revision_reaches_the_folder_through_the_next_sync

use std::path::Path;

use konedrive_graph::drive::{DriveError, DriveItem, FileRevision, WriteError};
use konedrive_tree::FileSyncState;

use crate::mount::{AccessMode, FilesRefusal, ItemPathStatus};
use crate::folder::root::SyncRoot;
use crate::sync_parts::sending_holds::SendingHold;

use super::{SyncError, SyncService};

/// What a restore of a revision meets, read just before it is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RestoreCase {
    /// Whether the folder takes changes now (`AccessModeSwitch`).
    pub(crate) access_mode: AccessMode,
    /// The first of what holds all sending to OneDrive now (`SendingHolds::find`).
    pub(crate) sending_hold: Option<SendingHold>,
    /// The file, as the folder shows it.
    pub(crate) sync_state: FileSyncState,
    pub(crate) is_open_for_writing: bool,
    /// Unix seconds.
    pub(crate) now: i64,
}

/// Why a restore of a revision is not sent now. Each goes out under a name of its own
/// (`dbus/fault.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RestoreRefusal {
    #[error("the folder's sync is stopping")]
    Stopping,
    #[error("the account is signed out")]
    SignedOut,
    /// The folder takes no changes, or the account's sign-in grants no writes.
    #[error("the account is read-only")]
    ReadOnly,
    #[error("the account's sync is paused")]
    Paused,
    #[error("OneDrive asked the account to wait {seconds_left} s more")]
    Throttled { seconds_left: u64 },
    #[error("the file is open for writing")]
    OpenForWriting,
    /// What the folder shows of the file is not the content the two sides agreed on: the
    /// restore would leave it as a conflict copy.
    #[error("the file was changed here and is not uploaded yet")]
    ModifiedHere,
}

/// Whether a restore may be sent in `case`. Pure.
///
/// Whatever holds all sending to OneDrive holds a restore too, but for an unanswering
/// Microsoft and a first listing that has not ended: the restore is guarded by the eTag read
/// just before it, not by the rows, and OneDrive answers it or not right then. Then the
/// folder must take changes, and the file must be closed for writing and hold nothing of its
/// own that is not uploaded.
pub(crate) fn decide_restore(case: &RestoreCase) -> Result<(), RestoreRefusal> {
    match case.sending_hold {
        Some(SendingHold::Stopping) => return Err(RestoreRefusal::Stopping),
        Some(SendingHold::SignedOut) => return Err(RestoreRefusal::SignedOut),
        Some(SendingHold::WritesNotAllowed { .. } | SendingHold::FolderReadOnly) => return Err(RestoreRefusal::ReadOnly),
        Some(SendingHold::Paused { .. }) => return Err(RestoreRefusal::Paused),
        Some(SendingHold::Throttled { until }) => {
            return Err(RestoreRefusal::Throttled { seconds_left: until.saturating_sub(case.now).max(1).unsigned_abs() })
        }
        Some(SendingHold::Unreachable | SendingHold::FirstListingNotEnded) | None => {}
    }
    if case.access_mode == AccessMode::ReadOnly {
        return Err(RestoreRefusal::ReadOnly);
    }
    if case.is_open_for_writing {
        return Err(RestoreRefusal::OpenForWriting);
    }
    match case.sync_state {
        FileSyncState::LocalOnly | FileSyncState::ModifiedHere => Err(RestoreRefusal::ModifiedHere),
        FileSyncState::RemoteOnly | FileSyncState::Synced => Ok(()),
    }
}

impl SyncService {
    /// `Files.Revisions`: the eTag of the file at `path` as OneDrive has it now, and the
    /// revisions OneDrive keeps of the file, newest first. A restore names that eTag
    /// ([`restore_revision`](Self::restore_revision)). Two reads, with the drive client's own
    /// waits; nothing is opened, and nothing changed.
    pub(crate) async fn list_revisions(&self, path: &Path) -> Result<(String, Vec<FileRevision>), SyncError> {
        let (file, _) = self.find_onedrive_file(path).await?;
        let drive = self.drive().ok_or(SyncError::NotSignedIn)?;
        let shown = path.display().to_string();
        let id = file.onedrive_item.item_id.as_str();
        let etag = read_etag(drive.item(id).await, &shown)?;
        let revisions = drive.list_revisions(id).await.map_err(|error| read_refusal(error, &shown))?;
        Ok((etag, revisions))
    }

    /// `Files.RestoreRevision`: makes revision `revision_id` the current content of the file
    /// at `path` in OneDrive, while the file is what `etag` says was read of it
    /// ([`list_revisions`](Self::list_revisions)). [`decide_restore`] is asked before
    /// OneDrive is, and again after: a program may have saved the file meanwhile. The
    /// restore is sent once, guarded by the eTag. A throttle holds all of the folder's
    /// sending, as a step's does (`docs/design/writes.md` §6.2). Any other answer asks for a
    /// sync, which brings the restored content here. Both go to the sync of this folder
    /// that runs when OneDrive answers: the one read before may have been replaced
    /// meanwhile, and a folder registered since is told nothing.
    pub(crate) async fn restore_revision(&self, path: &Path, etag: &str, revision_id: &str) -> Result<(), SyncError> {
        if etag.is_empty() || matches!(revision_id, "" | "." | "..") {
            return Err(SyncError::InvalidArgs("a restore names a version and the eTag its list was read with".into()));
        }
        let shown = path.display().to_string();
        let changed = || SyncError::ItemChanged(format!("{shown} changed in OneDrive after its versions were read"));
        let (file, sync_state) = self.find_onedrive_file(path).await?;
        // Nothing of the folder's parts is held across the waits for OneDrive: a store or a
        // mount held there would keep a take-down from ending. The folder is known by its
        // registration, which a take-down and a mount made again leave as it is.
        let folder = self.check_restore(None, &file, sync_state, &shown)?;
        let drive = self.drive().ok_or(SyncError::NotSignedIn)?;
        let id = file.onedrive_item.item_id.as_str();
        if read_etag(drive.item(id).await, &shown)? != etag {
            return Err(changed());
        }
        let (checked, sync_state) = self.find_onedrive_file(path).await?;
        if (checked.item, &checked.onedrive_item) != (file.item, &file.onedrive_item) {
            return Err(changed());
        }
        // Counted from before the last check: a switch to read-only either waits for it, or
        // has set the hold this check refuses.
        let request = self.restore_requests.begin();
        self.check_restore(Some(&folder), &checked, sync_state, &shown)?;

        let answer = drive.restore_revision(id, revision_id, etag).await;
        drop(request);
        // The sync of this folder that runs now has the answer; a folder registered since
        // is another, and is told nothing.
        let answered = self.view();
        let (poll, holds) = match answered.record.as_ref() {
            Some(record) if is_same_folder(&record.root, &folder) => (answered.poll.as_ref(), answered.sending_holds.as_ref()),
            _ => (None, None),
        };
        if !matches!(answer, Err(WriteError::Throttled { .. })) {
            if let Some(poll) = poll {
                poll.refresh();
            }
        }
        match answer {
            Ok(()) => Ok(()),
            Err(WriteError::Changed) => Err(changed()),
            Err(WriteError::NotFound) => {
                Err(SyncError::ItemChanged(format!("{shown}, or its version {revision_id}, is not in OneDrive any more")))
            }
            Err(WriteError::Throttled { retry_after }) => {
                if let Some(holds) = holds {
                    holds.throttle(retry_after, self.wiring.clock.now());
                }
                Err(SyncError::Throttled(match retry_after {
                    Some(wait) => format!("OneDrive asked the account to wait {} s", wait.as_secs()),
                    None => "OneDrive asked the account to wait".to_owned(),
                }))
            }
            Err(WriteError::SignedOut) => Err(SyncError::NotSignedIn),
            Err(WriteError::Transient(why)) => {
                Err(SyncError::Unreachable(format!("{}; the version may have been restored all the same", why.message)))
            }
            Err(other) => Err(SyncError::Io(format!("OneDrive refused the restore of {shown}: {other}"))),
        }
    }

    /// The file at `path`, as the folder's mount shows it, and its sync state: refused for
    /// what OneDrive does not have, and for a folder, of which OneDrive keeps no revisions.
    async fn find_onedrive_file(&self, path: &Path) -> Result<(ItemPathStatus, FileSyncState), SyncError> {
        let status = match self.require_mount()?.files_interface().find_path_status(path).await {
            Ok(status) => status,
            Err(FilesRefusal::NotInOneDrive) => return Err(SyncError::NotInOneDrive(path.display().to_string())),
            Err(refused) => return Err(refused.into()),
        };
        match status.sync_state {
            Some(sync_state) => Ok((status, sync_state)),
            None => Err(SyncError::Unsupported { path: None, why: format!("{} is a folder: OneDrive keeps versions of files alone", path.display()) }),
        }
    }

    /// [`decide_restore`] of `file` now, over the folder's view read for it, and dropped
    /// with it: the folder's registration. At the last check `first` is what the first
    /// answered: a folder registered since is another, and its file is not the one that was
    /// checked. `shown` is the file's path, as a refusal says it.
    fn check_restore(&self, first: Option<&SyncRoot>, file: &ItemPathStatus, sync_state: FileSyncState, shown: &str) -> Result<SyncRoot, SyncError> {
        let view = self.view();
        let (Some(record), Some(parts), Some(holds), Some(_)) = (view.record.as_ref(), view.parts.as_ref(), view.sending_holds.as_ref(), view.running()) else {
            return Err(self.sync_not_running());
        };
        if first.is_some_and(|first| !is_same_folder(first, &record.root)) {
            return Err(SyncError::ItemChanged(format!("{shown} is in another folder now, registered after its versions were read")));
        }
        let now = self.wiring.clock.now();
        let case = RestoreCase {
            access_mode: parts.mount.access_mode_switch().access_mode(),
            sending_hold: holds.find(now),
            sync_state,
            is_open_for_writing: file.is_open_for_writing,
            now,
        };
        decide_restore(&case).map_err(SyncError::RestoreRefused)?;
        Ok(record.root.clone())
    }
}

/// Whether `a` and `b` are one registration of the folder: the same place here, over the
/// same root in OneDrive. A take-down and a mount made again keep it; registering another
/// folder does not.
fn is_same_folder(a: &SyncRoot, b: &SyncRoot) -> bool {
    a.path == b.path && a.root_id == b.root_id
}

/// The eTag out of OneDrive's answer about the file shown as `shown`.
fn read_etag(answer: Result<DriveItem, DriveError>, shown: &str) -> Result<String, SyncError> {
    let item = answer.map_err(|error| read_refusal(error, shown))?;
    if item.deleted.is_some() {
        return Err(SyncError::ItemChanged(format!("{shown} is not in OneDrive any more")));
    }
    item.e_tag.filter(|etag| !etag.is_empty()).ok_or_else(|| SyncError::Io(format!("OneDrive gave no eTag for {shown}")))
}

/// What a read about the file shown as `shown` failed with, as the folder refuses.
fn read_refusal(error: DriveError, shown: &str) -> SyncError {
    match error {
        DriveError::SignedOut => SyncError::NotSignedIn,
        DriveError::Transient(why) => SyncError::Unreachable(why.message),
        DriveError::NotFound => SyncError::ItemChanged(format!("{shown} is not in OneDrive any more")),
        other => SyncError::Io(format!("asking OneDrive about the versions of {shown}: {other}")),
    }
}

#[cfg(test)]
mod tests;
