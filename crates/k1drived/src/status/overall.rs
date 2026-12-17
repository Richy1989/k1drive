//! The state an account is in as a whole, and the reason for it (`Folder.Overall`), what
//! its folder's sync is doing when nothing needs the person (`Folder.SyncReason`), and the
//! sentence of the trouble published next to them (`Folder.Trouble`): decided here, by
//! functions over what the account and its folder publish, so that no client works it out
//! from the properties or reads the text of `LastError` to decide anything.
//! The spellings are `k1drive_dbus::overall`'s.
//!
//! The one state no daemon can say is "the service is not running": a client shows that
//! by itself.

use k1drive_dbus::overall::Reason;

use crate::account::state::SignInState;
use crate::status::snapshot::{published_error, published_state, running_trouble, SyncSnapshot};
use crate::status::sync_trouble::TroubleKind;

/// `Folder.Trouble`: the sentence of the trouble there is now, or empty.
///
/// - A folder that has stopped on an error: everything `LastError` says.
/// - A folder that runs: its problems that do not stop it, out of reach included
///   ([`running_trouble`]).
/// - While the first listing runs, and for a folder that is not up or not there: nothing,
///   as [`reason`] counts no trouble then.
pub fn trouble(s: &SyncSnapshot) -> String {
    match published_state(s) {
        "error" => published_error(s),
        "ready" => running_trouble(s).map(|(text, _)| text).unwrap_or_default(),
        _ => String::new(),
    }
}

/// Why the account is in its state: the first rule that holds decides, in the order
/// written. Nothing is read from a sentence: every rule is a fact of the snapshot.
pub fn reason(sign_in: SignInState, s: &SyncSnapshot, downloads: usize) -> Reason {
    match sign_in {
        SignInState::SigningIn => return Reason::SigningIn,
        SignInState::SignedOut => return Reason::SignedOut,
        SignInState::WaitingForSecretService => return Reason::WaitingForSecretService,
        SignInState::SignedIn => {}
    }
    let state = published_state(s);
    if s.folder.root_path.is_empty() || state == "none" {
        return Reason::NoFolder;
    }
    // Recorded and not up yet, with nothing known to be wrong: calm. It reads `error` once
    // something is known to be wrong.
    if state == "waiting" {
        return Reason::Starting;
    }
    if state == "error" {
        return Reason::Stopped;
    }
    // What needs the user comes first.
    if s.local.conflict_count > 0 {
        return Reason::Conflicts;
    }
    if s.upload_queue.quota_full {
        return Reason::QuotaFull;
    }
    if s.upload_queue.too_big_count > 0 {
        return Reason::TooBig;
    }
    if s.upload_queue.blocked_count > 0 {
        return Reason::Blocked;
    }
    let sync = decide_sync_reason(s, downloads);
    match sync {
        // A pause, the account's own hold and the cloud's wait rank over trouble that does
        // not stop the folder. While the first listing runs, that trouble is not counted:
        // the listing is what the account is doing.
        Reason::Paused | Reason::HeldBack | Reason::Throttled | Reason::Listing => sync,
        // Offline only when out of reach is all that is wrong: by the kind the trouble
        // carries, never by its sentence.
        _ => match running_trouble(s) {
            Some((_, TroubleKind::Unreachable)) => Reason::Unreachable,
            Some((_, TroubleKind::Other)) => Reason::Trouble,
            None => sync,
        },
    }
}

/// `Folder.SyncReason`: what the folder's sync is doing, the reason that holds when nothing
/// needs the person: under every [`reason`] of a folder that runs, what needs the person
/// and trouble included. `None` while the folder does not run: signing in, signed out,
/// waiting for the Secret Service, no folder, starting, stopped.
pub fn sync_reason(sign_in: SignInState, s: &SyncSnapshot, downloads: usize) -> Option<Reason> {
    match reason(sign_in, s, downloads) {
        Reason::SigningIn | Reason::SignedOut | Reason::WaitingForSecretService | Reason::NoFolder | Reason::Starting | Reason::Stopped => None,
        _ => Some(decide_sync_reason(s, downloads)),
    }
}

/// What the sync of a folder that runs is doing: the first rule that holds decides, in the
/// order [`reason`] has them.
fn decide_sync_reason(s: &SyncSnapshot, downloads: usize) -> Reason {
    if s.pause.paused_until.is_some() {
        return Reason::Paused;
    }
    // The account's own hold ranks as the user's pause.
    if !s.pause.held_back.is_empty() {
        return Reason::HeldBack;
    }
    // The cloud asked the account to wait: nothing is listed or moved until then, whatever
    // the account was doing, and what its uploads' hold says is this very wait.
    if s.transfers.throughput.retry_after > 0 {
        return Reason::Throttled;
    }
    if published_state(s) == "listing" {
        return Reason::Listing;
    }
    if downloads > 0 || !s.upload_queue.uploads.is_empty() || s.upload_queue.pending_count > 0 {
        return Reason::Transferring;
    }
    Reason::UpToDate
}

#[cfg(test)]
mod tests;
