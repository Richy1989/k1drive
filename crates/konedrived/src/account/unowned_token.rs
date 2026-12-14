//! Which refresh tokens in the wallet no account owns any more, and what is done with each
//! (`docs/design/accounts.md` §4.4): what an adding that failed after storing its token left
//! there, and the token of an account taken out of `config.toml` by hand, each with the
//! account's folder and directory. Nothing here asks the wallet or the disk; the daemon's start
//! does what this decides (`daemon::manager::unowned_tokens`).
//!
//! The wallet is the user's, and another configuration's daemon may keep its accounts' tokens
//! in it too (the trial of `tests/fuse-probe/try-on-host.sh` beside the installed one), so a
//! token is looked for only where this configuration records having made it: account `<id>`'s
//! where `accounts/<id>/` is in its state directory, version 1's where its `config.toml` was
//! migrated from version 1 (`config.toml.v1`).

use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::account::secret::Slot;
use crate::config::{AccountId, RootConfig};

/// Whose version 1's item is, by what this configuration records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Version1Owner {
    /// This `config.toml` was never migrated from version 1 (there is no `config.toml.v1`):
    /// the item, if there is one, is another configuration's.
    OtherConfiguration,
    /// An account's `legacy_token` is set: the item moves into that account at its first load.
    MigratedAccount,
    /// This `config.toml` was migrated, and no account waits for the item any more.
    Nobody,
}

/// The wallet's items no account owns: account `<id>`'s for each of `directories` — the ids of
/// the `accounts/<id>/` this configuration has — that is not one of `accounts`, the accounts
/// `config.toml` has and those the daemon runs; and version 1's when `version_1` says it is
/// nobody's. In the order of `directories`, version 1's last.
pub(crate) fn unowned_slots(directories: &[AccountId], accounts: &BTreeSet<AccountId>, version_1: Version1Owner) -> Vec<Slot> {
    let mut unowned: Vec<Slot> = directories.iter().filter(|id| !accounts.contains(*id)).cloned().map(Slot::Account).collect();
    if version_1 == Version1Owner::Nobody {
        unowned.push(Slot::V1);
    }
    unowned
}

/// What the wallet says of an item no account owns, asked without unlocking it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ItemPresence {
    Present,
    Absent,
    /// The wallet gave no answer, or an error.
    Unknown,
}

/// What the start does with an item no account owns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cleanup {
    /// The token is deleted while the wallet is open; then an account's folder is seen to
    /// ([`decide_folder`]) and its directory goes. A token the wallet keeps keeps the
    /// directory too: it is the record by which the next start finds the token.
    DeleteToken,
    /// No token is left of the account: its folder is seen to, and its directory goes.
    RemoveDirectory,
    /// No token is left of version 1, which has no directory.
    Nothing,
    /// The wallet did not say: everything stays for the next start.
    Wait,
}

/// What is done with `slot`'s item, which no account owns, when the wallet says `item` of it.
pub(crate) fn decide(slot: &Slot, item: ItemPresence) -> Cleanup {
    match (item, slot) {
        (ItemPresence::Present, _) => Cleanup::DeleteToken,
        (ItemPresence::Absent, Slot::Account(_)) => Cleanup::RemoveDirectory,
        // A proxy's password is never one: no account owns it.
        (ItemPresence::Absent, Slot::V1 | Slot::ProxyPassword { .. }) => Cleanup::Nothing,
        (ItemPresence::Unknown, _) => Cleanup::Wait,
    }
}

/// What the account's own record of its folder says (`crate::config::folder_record`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Recorded<'a> {
    /// There is no record: the account had no folder, or went before its folder was recorded
    /// there.
    Nothing,
    /// The record cannot be read now.
    Unreadable,
    Folder(&'a RootConfig),
}

/// What stands at the path of the folder recorded, once a stale mount is taken off it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AtPath {
    /// The folder recorded: the directory that carries its root id.
    TheFolder,
    /// Not the folder: nothing, no directory, or a directory that is another.
    NotIt,
    /// What is there cannot be read now.
    Unreadable,
}

/// What is done with the folder of an account gone from `config.toml`, once no token of it is
/// left and before its directory goes: what a Forget of it would have done, as far as the
/// account's own record of its folder tells. The directory goes once that is done; until then
/// it is the record by which the next start tries again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FolderCleanup {
    /// No folder is recorded: nothing is known to give back.
    Unknown,
    /// The record, or what is at the folder's path, cannot be read now: nothing is touched,
    /// and the directory stays.
    Unreachable,
    /// The folder is, holds or lies in one an account `config.toml` has, or the daemon runs:
    /// that account's now, and not touched.
    InUse,
    /// The folder is the gone account's alone: what stands at its path is looked at, a stale
    /// mount taken off it first, and [`decide_at_path`] says the rest.
    LookAtPath { baloo: bool },
    /// The folder is not at its path any more — nothing is, or a directory that is another: no
    /// mode is touched, and Baloo's exclusion of the path is taken off where this daemon added
    /// it (`baloo`).
    Elsewhere { baloo: bool },
    /// Given back as a Forget leaves it: a stale mount taken off, the write bits given back, and
    /// Baloo's exclusion taken off where this daemon added it (`baloo`).
    GiveBack { baloo: bool },
}

/// Whose the folder `recorded` says is, the record of an account gone from `config.toml`, before
/// anything at its path is touched: `folders` are the folders of the accounts `config.toml` has
/// and of those the daemon runs, compared with the record's as their paths resolve.
pub(crate) fn decide_folder(recorded: Recorded<'_>, folders: &[PathBuf]) -> FolderCleanup {
    let record = match recorded {
        Recorded::Nothing => return FolderCleanup::Unknown,
        Recorded::Unreadable => return FolderCleanup::Unreachable,
        Recorded::Folder(record) => record,
    };
    if folders.iter().any(|folder| folder.starts_with(&record.path) || record.path.starts_with(folder)) {
        return FolderCleanup::InUse;
    }
    FolderCleanup::LookAtPath { baloo: record.baloo_excluded }
}

/// What is done with the gone account's own folder ([`FolderCleanup::LookAtPath`]) when
/// `at_path` stands at its path; `baloo`: whether this daemon excluded the path from Baloo.
pub(crate) fn decide_at_path(at_path: AtPath, baloo: bool) -> FolderCleanup {
    match at_path {
        AtPath::TheFolder => FolderCleanup::GiveBack { baloo },
        AtPath::NotIt => FolderCleanup::Elsewhere { baloo },
        AtPath::Unreadable => FolderCleanup::Unreachable,
    }
}

#[cfg(test)]
mod tests;
