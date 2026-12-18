//! The states of the folder's shortcuts, the folders shared with the account and added to its
//! files (`docs/design/shared-folders.md` §3.2): per shortcut's row, the person's access to the
//! shared folder as last read and the trouble its last listing met; the time of the folder's last
//! removal; the account's consent to reach all files; and the shortcuts whose access changed
//! since the plan's task last announced them.
//!
//! **State owned:** those, in memory: a start of the sync reads every access again, and each
//! listing says its trouble again. Times are of the account's clock, which it is made with. Changed by the listing of each shortcut (`set_access`,
//! `set_trouble`, `keep_only` for the shortcuts the rows still have), by the mount's removals
//! (`note_removal`), by the account's watcher and the folder's start (`set_consent`), and by a
//! refresh or a step refused `Forbidden` (`ask_access_again`). The plan's task takes the
//! shortcuts whose access changed (`take_access_changes`) and announces their marks: Dolphin
//! reads `user.k1drive.shared` again.
//!
//! **Answers for:** what holds the items below a shortcut ([`decide_shortcut_hold`]), until when
//! the removals below every shortcut wait ([`decide_removals_quiet`]), what a
//! refused read of a shared folder says of it ([`decide_shortcut_trouble`]), whether the items
//! below it take changes ([`is_shortcut_writable`]), when its access is read again
//! ([`is_access_due`]), and what the bus says of it ([`decide_shared_folder_state`]). The first listing that has not ended is no state of here: the store
//! says it (a shortcut with no change cursor), and the plan's reading adds its hold. Nor are the
//! shortcuts the quiet time of removals holds: the folder's, it is given once, and the plan's
//! reading holds every shortcut the rows have by it, a shortcut no listing of this run told of
//! as well.
//!
//! **Tested without the rest**, a test per case of each decision:
// test: a_refused_read_of_a_shared_folder_is_its_trouble_and_any_other_failure_none
// test: a_trouble_holds_before_the_access
// test: a_refused_folder_is_not_granted_while_the_account_has_not_given_its_consent
// test: removals_wait_two_seconds_after_the_folders_last_removal
// test: a_folder_to_view_only_and_one_whose_changes_are_not_listed_take_no_change
// test: the_access_is_read_at_the_first_listing_when_asked_again_and_hourly
// test: the_states_hold_each_shortcut_and_forget_one_whose_row_went
// test: a_shared_folder_is_said_by_its_trouble_the_consent_and_its_access

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use k1drive_cloud::{CloudError, ItemAccess, ItemShare};
use k1drive_tree::{LocalItemId, ShortcutHold};

use crate::account::all_files_consent::AllFilesConsent;

/// How long a removal in a shared folder waits after the folder's last removal: an `rm -r` of
/// the shared folder itself reaches its root first, which removes the shortcut alone
/// (`docs/design/shared-folders.md` §3.5).
pub(crate) const REMOVALS_QUIET_SECONDS: i64 = 2;

/// How long an access read is taken as it is.
pub(crate) const ACCESS_READ_EVERY_SECONDS: i64 = 3600;

/// What a refused read of a shared folder says of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShortcutTrouble {
    /// The shared folder answered `403` or `404`: the owner stopped sharing it or deleted it,
    /// or the token of a work or school account may not reach files shared with it.
    TargetRefused,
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

/// What is known of one shortcut.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ShortcutState {
    /// `None` until read in this run.
    pub(crate) access: Option<AccessReading>,
    /// What its last listing met; `None` after one that ended or failed for another cause.
    pub(crate) trouble: Option<ShortcutTrouble>,
    /// A refresh or a refused step asked for its access to be read again.
    pub(crate) is_access_asked: bool,
}

/// The trouble `error`, the answer to a read of a shared folder's changes or rights, says;
/// `None` for a failure of any other kind, which the listing tries again as any. Pure.
pub(crate) fn decide_shortcut_trouble(error: &CloudError) -> Option<ShortcutTrouble> {
    match error {
        CloudError::Forbidden | CloudError::NotFound => Some(ShortcutTrouble::TargetRefused),
        CloudError::Unsupported => Some(ShortcutTrouble::ChangesNotListed),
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

/// What the bus says of the shared folder of a shortcut in `state`, the account's consent being
/// `consent`: its trouble, as [`decide_shortcut_hold`] reads it, else that it syncs. Pure.
pub(crate) fn decide_shared_folder_state(state: &ShortcutState, consent: AllFilesConsent) -> SharedFolderState {
    match state.trouble {
        Some(ShortcutTrouble::TargetRefused) if consent == AllFilesConsent::NotGiven => SharedFolderState::NotGranted,
        Some(ShortcutTrouble::TargetRefused) => SharedFolderState::Unreachable,
        Some(ShortcutTrouble::ChangesNotListed) => SharedFolderState::ChangesNotListed,
        None => SharedFolderState::Syncing,
    }
}

/// What holds the items below a shortcut in `state`, the account's consent being `consent`;
/// `None` when nothing does. A trouble first: a refused folder is `NotGranted` while the account
/// has not given its consent to reach all files, and `Unreachable` otherwise; then a folder to
/// view only. Pure.
pub(crate) fn decide_shortcut_hold(state: &ShortcutState, consent: AllFilesConsent) -> Option<ShortcutHold> {
    match state.trouble {
        Some(ShortcutTrouble::TargetRefused) if consent == AllFilesConsent::NotGiven => Some(ShortcutHold::NotGranted),
        Some(ShortcutTrouble::TargetRefused) => Some(ShortcutHold::Unreachable),
        Some(ShortcutTrouble::ChangesNotListed) => Some(ShortcutHold::ChangesNotListed),
        None if state.access.as_ref().map(|reading| reading.access) == Some(ItemAccess::Read) => Some(ShortcutHold::ReadOnly),
        None => None,
    }
}

/// Until when the removals below every shortcut wait at `now` (Unix seconds), the folder's last
/// removal made at `last_removal_at`: [`REMOVALS_QUIET_SECONDS`] after it; `None` once that
/// passed, or with no removal. Pure.
pub(crate) fn decide_removals_quiet(last_removal_at: Option<i64>, now: i64) -> Option<i64> {
    last_removal_at.map(|at| at + REMOVALS_QUIET_SECONDS).filter(|&until| until > now)
}

/// Whether the items below a shortcut in `state` take changes: not in a folder shared to view
/// only, nor in one whose changes are not listed, where a file written would meet names it
/// cannot see. An access not known is taken as `Write`: the cloud's `403` then answers. Pure.
pub(crate) fn is_shortcut_writable(state: &ShortcutState) -> bool {
    state.trouble != Some(ShortcutTrouble::ChangesNotListed) && state.access.as_ref().map(|reading| reading.access) != Some(ItemAccess::Read)
}

/// Whether the access of a shortcut in `state` is read before its listing at `now`: never read
/// in this run, asked for again, or read [`ACCESS_READ_EVERY_SECONDS`] ago. Pure.
pub(crate) fn is_access_due(state: &ShortcutState, now: i64) -> bool {
    match &state.access {
        None => true,
        Some(_) if state.is_access_asked => true,
        Some(reading) => now - reading.read_at >= ACCESS_READ_EVERY_SECONDS,
    }
}

/// The states of one folder's shortcuts.
pub(crate) struct ShortcutStates {
    inner: Mutex<Inner>,
    /// Unix seconds: the account's clock.
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
}

#[derive(Debug, Default)]
struct Inner {
    shortcuts: BTreeMap<LocalItemId, ShortcutState>,
    last_removal_at: Option<i64>,
    consent: AllFilesConsent,
    /// The shortcuts whose access, as the mount answers it, changed since the last
    /// `take_access_changes`.
    access_changed: BTreeSet<LocalItemId>,
}

impl ShortcutStates {
    /// Made by the folder's first start, before the mount: kept with the mount.
    pub(crate) fn new(clock: Arc<dyn Fn() -> i64 + Send + Sync>) -> Self {
        Self { inner: Mutex::default(), clock }
    }

    /// What is known of `shortcut`: nothing yet for one no listing ran for.
    pub(crate) fn find(&self, shortcut: LocalItemId) -> ShortcutState {
        crate::panic::lock(&self.inner).shortcuts.get(&shortcut).cloned().unwrap_or_default()
    }

    /// Whether the access of `shortcut` is read before its listing now ([`is_access_due`]).
    pub(crate) fn is_access_due(&self, shortcut: LocalItemId) -> bool {
        is_access_due(&self.find(shortcut), (self.clock)())
    }

    /// The access of `shortcut` was read now, as `share`: it is not asked for again until it is
    /// due.
    pub(crate) fn set_access(&self, shortcut: LocalItemId, share: ItemShare) {
        let read_at = (self.clock)();
        let mut inner = crate::panic::lock(&self.inner);
        let state = inner.shortcuts.entry(shortcut).or_default();
        // The mount answers `unknown` until the access is read: a first read of it is no change.
        let was = state.access.as_ref().map_or(ItemAccess::Unknown, |reading| reading.access);
        let is_changed = was != share.access;
        state.access = Some(AccessReading { access: share.access, owner: share.owner, read_at });
        state.is_access_asked = false;
        if is_changed {
            inner.access_changed.insert(shortcut);
        }
    }

    /// The shortcuts whose access changed since the last call, taken: the plan's task
    /// announces their marks after its round.
    pub(crate) fn take_access_changes(&self) -> Vec<LocalItemId> {
        std::mem::take(&mut crate::panic::lock(&self.inner).access_changed).into_iter().collect()
    }

    /// What the last listing of `shortcut` met.
    pub(crate) fn set_trouble(&self, shortcut: LocalItemId, trouble: Option<ShortcutTrouble>) {
        crate::panic::lock(&self.inner).shortcuts.entry(shortcut).or_default().trouble = trouble;
    }

    /// Every shortcut's access is read again at its next listing: a refresh, or a step refused
    /// `Forbidden`.
    pub(crate) fn ask_access_again(&self) {
        for state in crate::panic::lock(&self.inner).shortcuts.values_mut() {
            state.is_access_asked = true;
        }
    }

    /// Forgets every shortcut but `shortcuts`, those the rows have: called by the listing.
    pub(crate) fn keep_only(&self, shortcuts: &BTreeSet<LocalItemId>) {
        crate::panic::lock(&self.inner).shortcuts.retain(|shortcut, _| shortcuts.contains(shortcut));
    }

    /// A removal is made in the folder now: by the mount, before its row wakes the plan.
    pub(crate) fn note_removal(&self) {
        let at = (self.clock)();
        let mut inner = crate::panic::lock(&self.inner);
        inner.last_removal_at = Some(inner.last_removal_at.map_or(at, |last| last.max(at)));
    }

    /// The account's consent to reach all files is `consent`; answers whether it changed.
    pub(crate) fn set_consent(&self, consent: AllFilesConsent) -> bool {
        let mut inner = crate::panic::lock(&self.inner);
        std::mem::replace(&mut inner.consent, consent) != consent
    }

    /// What holds each shortcut a listing told of ([`decide_shortcut_hold`]): the plan's
    /// `CallerFacts::shortcut_holds`.
    pub(crate) fn list_holds(&self) -> BTreeMap<LocalItemId, ShortcutHold> {
        let inner = crate::panic::lock(&self.inner);
        inner.shortcuts.iter().filter_map(|(&shortcut, state)| Some((shortcut, decide_shortcut_hold(state, inner.consent)?))).collect()
    }

    /// Until when the removals below every shortcut wait at `now` ([`decide_removals_quiet`]):
    /// the plan's `CallerFacts::removals_quiet_until`.
    pub(crate) fn find_removals_quiet(&self, now: i64) -> Option<i64> {
        decide_removals_quiet(crate::panic::lock(&self.inner).last_removal_at, now)
    }

    /// What the bus says of the shared folder of `shortcut`: its owner's name, the access and
    /// the state ([`decide_shared_folder_state`]).
    pub(crate) fn describe(&self, shortcut: LocalItemId) -> (Option<String>, Option<ItemAccess>, SharedFolderState) {
        let inner = crate::panic::lock(&self.inner);
        let state = inner.shortcuts.get(&shortcut).cloned().unwrap_or_default();
        let reading = state.access.as_ref();
        (reading.and_then(|reading| reading.owner.clone()), reading.map(|reading| reading.access), decide_shared_folder_state(&state, inner.consent))
    }

    /// The shortcuts whose items take no change ([`is_shortcut_writable`]): the mount's.
    pub(crate) fn list_unwritable(&self) -> BTreeSet<LocalItemId> {
        crate::panic::lock(&self.inner).shortcuts.iter().filter(|(_, state)| !is_shortcut_writable(state)).map(|(&shortcut, _)| shortcut).collect()
    }
}

#[cfg(test)]
mod tests;
