//! The states of the folders shared with the account that it has shortcuts to
//! (`docs/design/shared-folders.md` §3.2): per cloud file system, the person's access as last read
//! and the trouble its last listing met; the account's consent to reach all files; and the folders
//! whose access changed since the plan's task last announced them.
//!
//! **State owned:** those, in memory: a start of the sync reads every access again, and each
//! listing says its trouble again. Times are of the account's clock, which it is made with.
//! Changed by the listing of each shared folder (`set_access`, `set_trouble`, `keep_only` for those
//! the rows still have), by the account's watcher and the folder's start (`set_consent`), and by a
//! refresh or a step refused `Forbidden` (`ask_access_again`). The plan's task takes the folders
//! whose access changed (`take_access_changes`) and announces the marks of their directories:
//! Dolphin reads `user.k1drive.shared` again.
//!
//! **Answers for:** what holds what is sent into a shared folder ([`decide_shared_folder_hold`]),
//! what a refused read of one says of it ([`decide_shared_folder_trouble`]), whether the items in it
//! take changes ([`is_shared_folder_writable`]), when its access is read again ([`is_access_due`]),
//! and what the bus says of it ([`decide_shared_folder_state`]). The first listing that has not
//! ended is no state of here: the store says it (a file system with no change cursor), and the
//! plan's reading adds its hold.
//!
//! **Tested without the rest**, a test per case of each decision:
// test: a_refused_read_of_a_shared_folder_is_its_trouble_and_any_other_failure_none
// test: a_trouble_holds_before_the_access
// test: a_refused_folder_is_not_granted_while_the_account_has_not_given_its_consent
// test: a_folder_to_view_only_and_one_whose_changes_are_not_listed_take_no_change
// test: the_access_is_read_at_the_first_listing_when_asked_again_and_hourly
// test: the_states_hold_each_shared_folder_and_forget_one_the_rows_do_not_have
// test: a_shared_folder_is_said_by_its_trouble_the_consent_and_its_access

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use k1drive_cloud::{CloudError, ItemAccess, ItemShare};
use k1drive_tree::{CloudFileSystemId, SharedFolderHold};

use crate::account::all_files_consent::AllFilesConsent;

/// How long an access read is taken as it is.
pub(crate) const ACCESS_READ_EVERY_SECONDS: i64 = 3600;

/// What a refused read of a shared folder says of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SharedFolderTrouble {
    /// The shared folder answered `403` or `404`: the owner stopped sharing it or deleted it,
    /// or the token of a work or school account may not reach files shared with it.
    FolderRefused,
    /// The owner's drive does not list a folder's changes.
    ChangesNotListed,
}

/// The person's access to a shared folder and its owner's name, and when they were read (Unix
/// seconds).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AccessReading {
    pub(crate) access: ItemAccess,
    pub(crate) owner: Option<String>,
    pub(crate) read_at: i64,
}

/// What is known of one shared folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct KnownSharedFolder {
    /// `None` until read in this run.
    pub(crate) access: Option<AccessReading>,
    /// Why the cloud did not list it when last asked; `None` once it gave a page of it. A failure
    /// of another kind leaves it.
    pub(crate) trouble: Option<SharedFolderTrouble>,
    /// A refresh or a refused step asked for its access to be read again.
    pub(crate) is_access_asked: bool,
}

/// The trouble `error`, the answer to a read of a shared folder's changes or rights, says;
/// `None` for a failure of any other kind, which the listing tries again as any. Pure.
pub(crate) fn decide_shared_folder_trouble(error: &CloudError) -> Option<SharedFolderTrouble> {
    match error {
        CloudError::Forbidden | CloudError::NotFound => Some(SharedFolderTrouble::FolderRefused),
        CloudError::Unsupported => Some(SharedFolderTrouble::ChangesNotListed),
        _ => None,
    }
}

/// What the bus says of a shared folder (`Folder.SharedFolders`): it syncs, or what keeps it from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SharedFolderState {
    Syncing,
    /// The owner stopped sharing it or deleted it.
    Unreachable,
    /// A work or school account must allow access to all files.
    NotGranted,
    /// The owner's drive does not list its changes.
    ChangesNotListed,
}

impl SharedFolderState {
    /// Its word on the bus.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            SharedFolderState::Syncing => "syncing",
            SharedFolderState::Unreachable => "unreachable",
            SharedFolderState::NotGranted => "not-granted",
            SharedFolderState::ChangesNotListed => "changes-not-listed",
        }
    }
}

/// What the bus says of a shared folder in `state`, the account's consent being `consent`: its trouble, as [`decide_shared_folder_hold`] reads it, else that it syncs. Pure.
pub(crate) fn decide_shared_folder_state(state: &KnownSharedFolder, consent: AllFilesConsent) -> SharedFolderState {
    match state.trouble {
        Some(SharedFolderTrouble::FolderRefused) if consent == AllFilesConsent::NotGiven => SharedFolderState::NotGranted,
        Some(SharedFolderTrouble::FolderRefused) => SharedFolderState::Unreachable,
        Some(SharedFolderTrouble::ChangesNotListed) => SharedFolderState::ChangesNotListed,
        None => SharedFolderState::Syncing,
    }
}

/// What holds what is sent into a shared folder in `state`, the account's consent being `consent`;
/// `None` when nothing does. A trouble first: a refused folder is `NotGranted` while the account
/// has not given its consent to reach all files, and `Unreachable` otherwise; then a folder to
/// view only. Pure.
pub(crate) fn decide_shared_folder_hold(state: &KnownSharedFolder, consent: AllFilesConsent) -> Option<SharedFolderHold> {
    match state.trouble {
        Some(SharedFolderTrouble::FolderRefused) if consent == AllFilesConsent::NotGiven => Some(SharedFolderHold::NotGranted),
        Some(SharedFolderTrouble::FolderRefused) => Some(SharedFolderHold::Unreachable),
        Some(SharedFolderTrouble::ChangesNotListed) => Some(SharedFolderHold::ChangesNotListed),
        None if state.access.as_ref().map(|reading| reading.access) == Some(ItemAccess::Read) => Some(SharedFolderHold::ReadOnly),
        None => None,
    }
}

/// Whether the items in a shared folder in `state` take changes: not in a folder shared to view
/// only, nor in one whose changes are not listed, where a file written would meet names it
/// cannot see. An access not known is taken as `Write`: the cloud's `403` then answers. Pure.
pub(crate) fn is_shared_folder_writable(state: &KnownSharedFolder) -> bool {
    state.trouble != Some(SharedFolderTrouble::ChangesNotListed) && state.access.as_ref().map(|reading| reading.access) != Some(ItemAccess::Read)
}

/// Whether the access to a shared folder in `state` is read before its listing at `now`: never read
/// in this run, asked for again, or read [`ACCESS_READ_EVERY_SECONDS`] ago. Pure.
pub(crate) fn is_access_due(state: &KnownSharedFolder, now: i64) -> bool {
    match &state.access {
        None => true,
        Some(_) if state.is_access_asked => true,
        Some(reading) => now - reading.read_at >= ACCESS_READ_EVERY_SECONDS,
    }
}

/// The states of the folders shared with one account.
pub(crate) struct SharedFolderStates {
    inner: Mutex<Inner>,
    /// Unix seconds: the account's clock.
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
}

#[derive(Debug, Default)]
struct Inner {
    shared_folders: BTreeMap<CloudFileSystemId, KnownSharedFolder>,
    consent: AllFilesConsent,
    /// Those whose access, as the mount answers it, changed since the last `take_access_changes`.
    access_changed: BTreeSet<CloudFileSystemId>,
}

impl SharedFolderStates {
    /// Made by the folder's first start, before the mount: kept with the mount.
    pub(crate) fn new(clock: Arc<dyn Fn() -> i64 + Send + Sync>) -> Self {
        Self { inner: Mutex::default(), clock }
    }

    /// What is known of `shared`: nothing yet for one no listing ran for.
    pub(crate) fn find(&self, shared: CloudFileSystemId) -> KnownSharedFolder {
        crate::panic::lock(&self.inner).shared_folders.get(&shared).cloned().unwrap_or_default()
    }

    /// Whether the access to `shared` is read before its listing now ([`is_access_due`]).
    pub(crate) fn is_access_due(&self, shared: CloudFileSystemId) -> bool {
        is_access_due(&self.find(shared), (self.clock)())
    }

    /// The access to `shared` was read now, as `share`: it is not asked for again until it is
    /// due.
    pub(crate) fn set_access(&self, shared: CloudFileSystemId, share: ItemShare) {
        let read_at = (self.clock)();
        let mut inner = crate::panic::lock(&self.inner);
        let state = inner.shared_folders.entry(shared).or_default();
        // The mount answers `unknown` until the access is read: a first read of it is no change.
        let was = state.access.as_ref().map_or(ItemAccess::Unknown, |reading| reading.access);
        let is_changed = was != share.access;
        state.access = Some(AccessReading { access: share.access, owner: share.owner, read_at });
        state.is_access_asked = false;
        if is_changed {
            inner.access_changed.insert(shared);
        }
    }

    /// The shared folders whose access changed since the last call, taken: the plan's task
    /// announces the marks of their directories after its round.
    pub(crate) fn take_access_changes(&self) -> Vec<CloudFileSystemId> {
        std::mem::take(&mut crate::panic::lock(&self.inner).access_changed).into_iter().collect()
    }

    /// What the cloud said of the listing of `shared` last: a page, or why not.
    pub(crate) fn set_trouble(&self, shared: CloudFileSystemId, trouble: Option<SharedFolderTrouble>) {
        crate::panic::lock(&self.inner).shared_folders.entry(shared).or_default().trouble = trouble;
    }

    /// Every access is read again at the folder's next listing: a refresh, or a step refused
    /// `Forbidden`.
    pub(crate) fn ask_access_again(&self) {
        for state in crate::panic::lock(&self.inner).shared_folders.values_mut() {
            state.is_access_asked = true;
        }
    }

    /// Forgets every shared folder but `present`, those the rows have: called by the listing.
    pub(crate) fn keep_only(&self, present: &BTreeSet<CloudFileSystemId>) {
        crate::panic::lock(&self.inner).shared_folders.retain(|shared, _| present.contains(shared));
    }

    /// The account's consent to reach all files is `consent`; answers whether it changed.
    pub(crate) fn set_consent(&self, consent: AllFilesConsent) -> bool {
        let mut inner = crate::panic::lock(&self.inner);
        std::mem::replace(&mut inner.consent, consent) != consent
    }

    /// What holds each shared folder a listing told of ([`decide_shared_folder_hold`]): the plan's
    /// `CallerFacts::shared_folder_holds`.
    pub(crate) fn list_holds(&self) -> BTreeMap<CloudFileSystemId, SharedFolderHold> {
        let inner = crate::panic::lock(&self.inner);
        inner.shared_folders.iter().filter_map(|(&shared, state)| Some((shared, decide_shared_folder_hold(state, inner.consent)?))).collect()
    }

    /// What the bus says of `shared`: its owner's name, the access and
    /// the state ([`decide_shared_folder_state`]).
    pub(crate) fn describe(&self, shared: CloudFileSystemId) -> (Option<String>, Option<ItemAccess>, SharedFolderState) {
        let inner = crate::panic::lock(&self.inner);
        let state = inner.shared_folders.get(&shared).cloned().unwrap_or_default();
        let reading = state.access.as_ref();
        (reading.and_then(|reading| reading.owner.clone()), reading.map(|reading| reading.access), decide_shared_folder_state(&state, inner.consent))
    }

    /// The shared folders whose items take no change ([`is_shared_folder_writable`]): the mount's.
    pub(crate) fn list_unwritable(&self) -> BTreeSet<CloudFileSystemId> {
        crate::panic::lock(&self.inner).shared_folders.iter().filter(|(_, state)| !is_shared_folder_writable(state)).map(|(&shared, _)| shared).collect()
    }
}

#[cfg(test)]
mod tests;
