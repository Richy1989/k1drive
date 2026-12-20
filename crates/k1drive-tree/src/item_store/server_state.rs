//! Which state of the server the rows are of: a server that was put back from a backup says so by
//! another mark (Nextcloud's data fingerprint). What it lacks then nobody deleted, and what is older
//! there nobody changed.
//!
//! **State owned:** two keys of `meta`: the mark of the server the rows were listed from, and
//! whether another one, or none any more, was seen since the last fresh listing began.
//!
//! **Answers for:** the mark is kept before the first row is written, by whoever lists, so no rows
//! are without the mark of their server; an empty mark is one too. While the server says another, or says none any more, no
//! copy on disk is freed (`is_server_restored`, asked in the transaction that would free it): it may
//! be the only one of its content. The mark is never replaced here: the older state is not taken over
//! by itself.
//!
//! **Tested without the rest:**
// test: the_first_mark_is_kept_and_another_is_told_until_the_first_is_back
// test: an_empty_mark_is_one_and_a_mark_not_said_is_told
// test: a_restore_hold_survives_a_restart_and_late_folder_answers
// test: a_mark_that_is_not_said_any_more_holds_like_another_one

use k1drive_cloud::ServerState;
use rusqlite::Connection;

use crate::{meta, TreeError};

/// Compares `mark`, as the server says it now, with the one the rows are of, and keeps the first.
pub(super) fn compare_server_state(conn: &Connection, mark: Option<&str>, starts_listing: bool) -> Result<ServerState, TreeError> {
    let state = match (meta::get(conn, meta::SERVER_MARK)?, mark) {
        (None, None) => ServerState::Same,
        (None, Some(mark)) => {
            meta::set(conn, meta::SERVER_MARK, Some(mark))?;
            ServerState::Same
        }
        (Some(kept), Some(mark)) if kept == mark => ServerState::Same,
        (Some(_), Some(_)) => ServerState::Another,
        (Some(_), None) => {
            meta::set(conn, meta::SERVER_RESTORED, Some("1"))?;
            return Ok(ServerState::NotSaid);
        }
    };
    let is_restored = state == ServerState::Another;
    // A folder or item requested before the restore can answer afterwards. Only
    // the serialized root request starting a fresh listing can lift the hold.
    let held = is_server_restored(conn)?;
    if held && !starts_listing {
        return Ok(ServerState::Another);
    }
    if held != is_restored {
        meta::set(conn, meta::SERVER_RESTORED, is_restored.then_some("1"))?;
    }
    Ok(state)
}

/// Whether the server last said that it is at another state than the rows, or said nothing of it any
/// more.
pub(super) fn is_server_restored(conn: &Connection) -> Result<bool, TreeError> {
    Ok(meta::get(conn, meta::SERVER_RESTORED)?.is_some())
}

#[cfg(test)]
mod tests;
