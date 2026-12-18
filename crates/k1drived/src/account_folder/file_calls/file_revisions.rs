//! A file's revisions: the earlier contents the cloud keeps of a file (`Files.Revisions`), and
//! the restore of one as its current content (`Files.RestoreRevision`). A revision is what
//! the cloud, and every text a person reads, calls a version: `version` names a version of an
//! item in the store.
//!
//! **State owned:** none. A restore is a change in the cloud, as one made in its web interface
//! is: nothing of it is recorded here. The next sync brings the restored content as an
//! ordinary change from the cloud, through the guards and the plan's tables every such change
//! takes (`docs/design/writes.md` §4.2, `docs/design/sync.md` §6.3): an edit made here
//! meanwhile is kept as a conflict copy, and a file removed here meanwhile comes back.
//!
//! **Answers for:** whether a restore may be sent now ([`decide_restore`], pure), and the thin
//! steps around it: the folder's mount says which item a path is — nothing is opened, so
//! nothing is downloaded —, the cloud is asked, and its answer becomes a refusal by name
//! (`docs/design/desktop.md` §2.4). No lock of the folder is taken: an answer the cloud is slow
//! to give keeps nobody else waiting, and nothing of the folder's parts is held while it is
//! awaited. The request is counted in `FileCalls`' `RestoreRequests` while it is in flight,
//! so that a switch to read-only waits for it before the account gives its token up, whatever
//! became of the folder's mount meanwhile.
//!
//! **Tested without the rest:** [`decide_restore`], a test per case; the steps over the
//! mount's fixture, with the cloud in wiremock.
// test: nothing_holds_a_restore_of_a_file_the_two_sides_agree_on_or_that_is_not_downloaded
// test: what_holds_all_sending_holds_a_restore_too
// test: a_restore_is_not_held_by_an_unanswering_microsoft_or_the_first_listing
// test: a_read_only_folder_refuses_a_restore
// test: a_file_open_for_writing_refuses_a_restore
// test: a_file_changed_here_refuses_a_restore
// test: a_file_only_in_cloud_lists_its_revisions_without_being_downloaded
// test: a_folder_and_a_file_cloud_does_not_have_have_no_revisions
// test: a_restore_is_refused_before_anything_is_sent_when_the_case_says_so
// test: a_restore_of_a_file_changed_in_cloud_since_its_revisions_were_read_is_never_sent
// test: a_restore_is_sent_guarded_by_the_item_tag_read_and_asks_for_a_sync
// test: a_throttled_restore_holds_the_folders_sending_and_is_refused_by_name
// test: a_throttle_answered_after_the_sync_was_replaced_holds_the_sync_that_runs_then
// test: an_answer_after_the_mount_was_made_again_asks_the_sync_that_runs_then_for_a_cycle
// test: an_answer_after_another_folder_was_registered_tells_it_nothing
// test: a_restored_revision_reaches_the_folder_through_the_next_sync

use std::path::Path;

use k1drive_cloud::{CloudError, CloudItemState, FileRevision, ItemTag, RevisionId, WritePrecondition};
use k1drive_tree::{FileSyncState, ListingRoot};

use crate::cloud_service::CloudService;
use crate::mount::{AccessMode, FilesRefusal, ItemPathStatus};
use crate::folder::root::SyncRoot;
use crate::sync_parts::sending_holds::SendingHold;

use super::FileCalls;
use crate::account_folder::SyncError;

/// What a restore of a revision meets, read just before it is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RestoreCase {
    /// Whether the folder takes changes now (`AccessModeSwitch`).
    pub(crate) access_mode: AccessMode,
    /// Whether the file is in a folder shared with the account that takes no change now
    /// (`shortcut_states::is_shortcut_writable`): shared to view only, or its changes not listed.
    pub(crate) is_in_unwritable_share: bool,
    /// The first of what holds all sending to the cloud now (`SendingHolds::find`).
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
    /// The file is in a folder shared with the account that takes no change
    /// (`docs/design/shared-folders.md` §3.7).
    #[error("the file is in a folder shared with you that takes no change here")]
    SharedFolderReadOnly,
    /// What the folder shows of the file is not the content the two sides agreed on: the
    /// restore would leave it as a conflict copy.
    #[error("the file was changed here and is not uploaded yet")]
    ModifiedHere,
}

/// Whether a restore may be sent in `case`. Pure.
///
/// Whatever holds all sending to the cloud holds a restore too, but for an unanswering
/// Microsoft and a first listing that has not ended: the restore is guarded by the item tag read
/// just before it, not by the rows, and the cloud answers it or not right then. Then the
/// folder must take changes, and the file must be closed for writing and hold nothing of its
/// own that is not uploaded, and must not be in a folder shared with the account that takes no
/// change.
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
    if case.is_in_unwritable_share {
        return Err(RestoreRefusal::SharedFolderReadOnly);
    }
    if case.is_open_for_writing {
        return Err(RestoreRefusal::OpenForWriting);
    }
    match case.sync_state {
        FileSyncState::LocalOnly | FileSyncState::ModifiedHere => Err(RestoreRefusal::ModifiedHere),
        FileSyncState::RemoteOnly | FileSyncState::Synced => Ok(()),
    }
}

impl FileCalls {
    /// `Files.Revisions`: the item tag of the file at `path` as the cloud has it now (the
    /// bus calls it `etag`), and the revisions the cloud keeps of the file, newest first. A
    /// restore names that tag ([`restore_revision`](Self::restore_revision)). Two reads, with
    /// the drive's own waits; nothing is opened, and nothing changed.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn list_revisions(&self, path: &Path) -> Result<(String, Vec<FileRevision>), SyncError> {
        let (file, _) = self.find_cloud_file(path).await?;
        let drive = self.drive_of(&file.cloud_item)?;
        let shown = path.display().to_string();
        let id = &file.cloud_item.item_id;
        let item_tag = read_item_tag(drive.read_item(id).await, &shown)?;
        let revisions = drive.list_revisions(id).await.map_err(|error| read_refusal(error, &shown))?;
        Ok((item_tag, revisions))
    }

    /// `Files.RestoreRevision`: makes revision `revision_id` the current content of the file
    /// at `path` in the cloud, while the file is what `item_tag` says was read of it
    /// ([`list_revisions`](Self::list_revisions)). [`decide_restore`] is asked before
    /// the cloud is, and again after: a program may have saved the file meanwhile. The
    /// restore is sent once, guarded by the tag. A throttle holds all of the folder's
    /// sending, as a step's does (`docs/design/writes.md` §6.2). Any other answer asks for a
    /// sync, which brings the restored content here. Both go to the sync of this folder
    /// that runs when the cloud answers: the one read before may have been replaced
    /// meanwhile, and a folder registered since is told nothing.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn restore_revision(&self, path: &Path, item_tag: &str, revision_id: &str) -> Result<(), SyncError> {
        if item_tag.is_empty() || matches!(revision_id, "" | "." | "..") {
            return Err(SyncError::InvalidArgs("a restore names a version and the eTag its list was read with".into()));
        }
        let shown = path.display().to_string();
        let changed = || SyncError::ItemChanged(format!("{shown} changed in OneDrive after its versions were read"));
        let (file, sync_state) = self.find_cloud_file(path).await?;
        // Nothing of the folder's parts is held across the waits for the cloud: a store or a
        // mount held there would keep a take-down from ending. The folder is known by its
        // registration, which a take-down and a mount made again leave as it is.
        let folder = self.check_restore(None, &file, sync_state, &shown).await?;
        let drive = self.drive_of(&file.cloud_item)?;
        let id = &file.cloud_item.item_id;
        if read_item_tag(drive.read_item(id).await, &shown)? != item_tag {
            return Err(changed());
        }
        let (checked, sync_state) = self.find_cloud_file(path).await?;
        if (checked.item, &checked.cloud_item) != (file.item, &file.cloud_item) {
            return Err(changed());
        }
        // Counted from before the last check: a switch to read-only either waits for it, or
        // has set the hold this check refuses.
        let request = self.restore_requests.begin();
        self.check_restore(Some(&folder), &checked, sync_state, &shown).await?;

        let precondition = WritePrecondition { item_tag: Some(ItemTag::from(item_tag)), ..WritePrecondition::default() };
        let answer = drive.restore_revision(id, &RevisionId::new(revision_id), &precondition).await;
        drop(request);
        // The sync of this folder that runs now has the answer; a folder registered since
        // is another, and is told nothing.
        let answered = self.read_published_folder();
        let (poll, holds) = match answered.record.as_ref() {
            Some(record) if is_same_folder(&record.root, &folder) => (answered.poll.as_ref(), answered.sending_holds.as_ref()),
            _ => (None, None),
        };
        if !matches!(answer, Err(CloudError::Throttled { .. })) {
            if let Some(poll) = poll {
                poll.refresh();
            }
        }
        match answer {
            Ok(()) => Ok(()),
            Err(CloudError::ItemChanged) => Err(changed()),
            Err(CloudError::NotFound) => {
                Err(SyncError::ItemChanged(format!("{shown}, or its version {revision_id}, is not in OneDrive any more")))
            }
            Err(CloudError::Throttled { retry_after }) => {
                if let Some(holds) = holds {
                    holds.throttle(retry_after, self.clock.now());
                }
                Err(SyncError::Throttled(match retry_after {
                    Some(wait) => format!("OneDrive asked the account to wait {} s", wait.as_secs()),
                    None => "OneDrive asked the account to wait".to_owned(),
                }))
            }
            Err(CloudError::SignedOut) => Err(SyncError::NotSignedIn),
            Err(CloudError::Transient(why)) => Err(SyncError::Unreachable(format!("{why}; the version may have been restored all the same"))),
            Err(other) => Err(SyncError::Io(format!("OneDrive refused the restore of {shown}: {other}"))),
        }
    }

    /// The file at `path`, as the folder's mount shows it, and its sync state: refused for
    /// what the cloud does not have, for a folder, of which the cloud keeps no revisions, and
    /// for an account of Google Drive, whose revisions are not shown yet
    /// (`docs/design/google-drive.md` §14, decision 6).
    async fn find_cloud_file(&self, path: &Path) -> Result<(ItemPathStatus, FileSyncState), SyncError> {
        let service = self.account_section.service();
        if service != CloudService::OneDrive {
            return Err(SyncError::Unsupported { path: None, why: format!("{}: K1Drive does not show the versions {} keeps yet", path.display(), service.name()) });
        }
        let status = match self.require_mount()?.files_interface().find_path_status(path).await {
            Ok(status) => status,
            Err(FilesRefusal::NotInCloud) => return Err(SyncError::NotInCloud(path.display().to_string())),
            Err(refused) => return Err(refused.into()),
        };
        match status.sync_state {
            Some(sync_state) => Ok((status, sync_state)),
            None => Err(SyncError::Unsupported { path: None, why: format!("{} is a folder: OneDrive keeps versions of files alone", path.display()) }),
        }
    }

    /// [`decide_restore`] of `file` now, over the folder as last published, read for it, and dropped
    /// with it: the folder's registration. At the last check `first` is what the first
    /// answered: a folder registered since is another, and its file is not the one that was
    /// checked. `shown` is the file's path, as a refusal says it. The shared folder the file is
    /// in, if any, is read from the store: its listing root.
    async fn check_restore(&self, first: Option<&SyncRoot>, file: &ItemPathStatus, sync_state: FileSyncState, shown: &str) -> Result<SyncRoot, SyncError> {
        let published = self.read_published_folder();
        let (Some(record), Some(parts), Some(holds), Some(_)) = (published.record.as_ref(), published.parts.as_ref(), published.sending_holds.as_ref(), published.running()) else {
            return Err(published.refuse_without_sync(self.account_section.service()));
        };
        if first.is_some_and(|first| !is_same_folder(first, &record.root)) {
            return Err(SyncError::ItemChanged(format!("{shown} is in another folder now, registered after its versions were read")));
        }
        let unwritable = parts.shortcut_states.list_unwritable();
        let item = file.item;
        let is_in_unwritable_share = !unwritable.is_empty()
            && match parts.store.read_items(move |reader| reader.find_listing_root(item)).await.map_err(|e| SyncError::Store(e.to_string()))? {
                ListingRoot::Shortcut(shortcut) => unwritable.contains(&shortcut),
                ListingRoot::Drive => false,
            };
        let now = self.clock.now();
        let case = RestoreCase {
            access_mode: parts.mount.access_mode_switch().access_mode(),
            is_in_unwritable_share,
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
/// same root in the cloud. A take-down and a mount made again keep it; registering another
/// folder does not.
fn is_same_folder(a: &SyncRoot, b: &SyncRoot) -> bool {
    a.path == b.path && a.root_id == b.root_id
}

/// The item tag out of the cloud's answer about the file shown as `shown`: a removed item
/// is answered as not found.
fn read_item_tag(answer: Result<CloudItemState, CloudError>, shown: &str) -> Result<String, SyncError> {
    let item = answer.map_err(|error| read_refusal(error, shown))?;
    item.item_tag.map(|tag| tag.as_str().to_owned()).filter(|item_tag| !item_tag.is_empty()).ok_or_else(|| SyncError::Io(format!("OneDrive gave no eTag for {shown}")))
}

/// What a read about the file shown as `shown` failed with, as the folder refuses.
fn read_refusal(error: CloudError, shown: &str) -> SyncError {
    match error {
        CloudError::SignedOut => SyncError::NotSignedIn,
        CloudError::Transient(why) => SyncError::Unreachable(why),
        CloudError::NotFound => SyncError::ItemChanged(format!("{shown} is not in OneDrive any more")),
        other => SyncError::Io(format!("asking OneDrive about the versions of {shown}: {other}")),
    }
}

#[cfg(test)]
mod tests;
