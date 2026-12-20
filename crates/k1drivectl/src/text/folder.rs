//! What the commands on an account's folder say when they are done.

use k1drive_dbus::rows::Event;

use k1drive_dbus::rows::NotInFolder;

use k1drive_text::CloudService;

use super::files::{skip_reason_text, still_here_text, where_here_text};
use super::formats::local_time;
use super::status::held_text;

/// `sync register`, done.
pub fn registered_text(path: &str) -> String {
    format!("Folder registered: {path}")
}

/// A registration that went through and left the folder in `error`: `detail` is its
/// `LastError`. The command fails with this, so that a script checking only the exit status
/// sees the same trouble a person reading the output would.
pub fn not_recovered_text(path: &str, detail: &str) -> String {
    format!("the folder at {path} is registered, but was not fully recovered: {detail}")
}

/// A command that did what it was asked, in a folder (`root`; empty when it has none now)
/// whose state is `error`: `detail` is its `LastError`. The command fails with this.
pub fn needs_attention_text(root: &str, detail: &str) -> String {
    if root.is_empty() {
        format!("the sync folder needs attention: {detail}")
    } else {
        format!("the sync folder {root} needs attention: {detail}")
    }
}

/// What `sync forget` and `account remove` say first, before what they leave, of the items of
/// this computer that wait to be sent to the account's `service` (`UploadQueue.UnsentCount`):
/// `count` of them, or why the count cannot be read. `None` for none. Not "uploaded": a
/// deletion or a rename is sent, not uploaded.
pub fn unsent_warning_text(count: Result<u64, &str>, service: CloudService) -> Option<String> {
    let name = service.name();
    let kinds = "new or changed files and folders, renames, deletions";
    match count {
        Ok(0) => None,
        Ok(1) => Some(format!("1 item is waiting to be sent to {name}: {kinds}. If you go on, it is not sent.")),
        Ok(count) => Some(format!("{count} items are waiting to be sent to {name}: {kinds}. If you go on, they are not sent.")),
        Err(why) => Some(format!("Could not read how many items are waiting to be sent to {name} ({why}); if you go on, any that are waiting are not sent.")),
    }
}

/// Whether `sync forget` asks before it goes on: only where something of the folder may be on
/// this computer. `folder` is `Folder.Path` as read, `None` when it could not be read;
/// `is_gone` says nothing is at that path. No folder recorded, or none left at its path, is
/// forgotten unasked; a path that could not be read is asked about. Pure.
pub fn is_forget_asked(folder: Option<&str>, is_gone: bool) -> bool {
    match folder {
        Some("") => false,
        Some(_) => !is_gone,
        None => true,
    }
}

/// What `sync forget` says before its question, as the window's question before Use Another
/// Folder: what the folder at `folder` is left as. A forgotten folder is taken again only
/// empty (`docs/design/accounts.md` §7.1).
pub fn forget_question_text(folder: &str, service: CloudService) -> String {
    let name = service.name();
    format!(
        "K1Drive stops syncing {folder}. The files downloaded so far, and your own, stay there as local files; the rest \
         are only in {name}. To sync again, register an empty folder."
    )
}

/// What `account remove` says before its question, as the window's question before
/// Disconnect: the account `label` signed out, and what its folder at `folder` is left as;
/// `folder` is empty for an account with none.
pub fn remove_question_text(label: &str, folder: &str, service: CloudService) -> String {
    let name = service.name();
    match folder {
        "" => format!("K1Drive signs out of {label} and forgets it on this computer. Nothing in {name} is deleted."),
        folder => format!(
            "K1Drive stops syncing {folder} and signs out of {label}. The files downloaded so far, and your own, stay \
             there as local files; the rest are only in {name}. Nothing in {name} is deleted."
        ),
    }
}

/// What follows what a command says before it goes on: the question, or none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoOnQuestion {
    /// The command was given `--yes`: it goes on unasked.
    Skipped,
    /// The question is asked on the terminal.
    Asked,
    /// There is no terminal to ask on (a script, a pipe, a loop that reads a list):
    /// nothing is read from the input, and the command fails with [`NO_TERMINAL_TO_ASK`].
    NoTerminal,
}

/// What follows the warning: `--yes` skips the question, whatever the input is; without
/// it the question is asked of a terminal alone. Pure.
pub fn decide_go_on_question(is_asking_skipped: bool, is_input_terminal: bool) -> GoOnQuestion {
    match (is_asking_skipped, is_input_terminal) {
        (true, _) => GoOnQuestion::Skipped,
        (false, true) => GoOnQuestion::Asked,
        (false, false) => GoOnQuestion::NoTerminal,
    }
}

/// What was answered to the question whether to go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoOnAnswer {
    /// "y" or "yes", in any case: the command goes on.
    GoOn,
    /// Anything else, the empty line among it: nothing is changed.
    Declined,
    /// The input ended with no line: the command fails with [`QUESTION_NOT_ANSWERED`].
    NotAnswered,
}

/// What `line` answers, the line read after the question; `None` when the input ended
/// before one. Pure.
pub fn decide_go_on_answer(line: Option<&str>) -> GoOnAnswer {
    match line.map(|line| line.trim().to_ascii_lowercase()).as_deref() {
        None => GoOnAnswer::NotAnswered,
        Some("y" | "yes") => GoOnAnswer::GoOn,
        Some(_) => GoOnAnswer::Declined,
    }
}

/// The question of `sync forget` and `account remove`, after what they leave.
pub const GO_ON_QUESTION: &str = "Go on? [y/N] ";

/// The question was declined.
pub const NOTHING_CHANGED: &str = "Nothing was changed.";

/// The question cannot be asked: the command fails with this.
pub const NO_TERMINAL_TO_ASK: &str = "Nothing was changed: there is no terminal to ask on. Pass --yes to go on without being asked.";

/// The input ended before the question was answered: the command fails with this.
pub const QUESTION_NOT_ANSWERED: &str = "Nothing was changed: the question was not answered. Pass --yes to go on without being asked.";

/// `sync forget`, done.
pub const FORGOTTEN: &str = "Folder forgotten. Local files were left untouched.";

/// `sync skipped` with no folder.
pub const NO_FOLDER: &str = "No folder is registered.";

/// `sync skipped` of a folder that does not show the account's `service`.
pub fn not_connected_text(service: CloudService) -> String {
    format!("This folder is not connected to {}.", service.name())
}

/// `sync skipped`: each item the account's `service` has and the folder does not, with why;
/// `listing` says that the folder was still being filled when the list was asked for.
pub fn skipped_text(skipped: &[NotInFolder], listing: bool, service: CloudService) -> String {
    let mut out = String::new();
    if listing {
        out.push_str(&format!("The folder is still being filled from {}; this list may be partial.\n", service.name()));
    }
    if skipped.is_empty() {
        out.push_str("Nothing is skipped.\n");
    }
    for NotInFolder { path, reason, waits, here } in skipped {
        out.push_str(&format!("{path}\n    {}\n", skip_reason_text(reason)));
        if let Some(still_here) = still_here_text(waits) {
            out.push_str(&format!("    {still_here}\n"));
        }
        if !here.is_empty() {
            out.push_str(&format!("    {}\n", where_here_text(here)));
        }
    }
    out
}

/// `sync refresh`, done: the account's `service` was asked.
pub fn refreshed_text(service: CloudService) -> String {
    format!("Asked {} for changes.", service.name())
}

/// What is wrong with `text` given to `sync pause --for`.
pub fn not_a_duration_text(text: &str) -> String {
    format!("`{text}` is not a duration: write it as 30m, 2h, 1d or 1h30m")
}

/// `sync pause`, done: until `until` (unix seconds) for a pause with a duration, or until
/// resumed for one without.
pub fn paused_now_text(until: Option<i64>, prefix: &str) -> String {
    match until {
        None => format!("Paused until `{prefix} sync resume`."),
        Some(until) => format!("Paused until {}.", local_time(until)),
    }
}

/// `sync resume`, done.
pub const RESUMED: &str = "Resumed.";

/// `sync anyway`, done: `held` is why the account held back by itself (`Folder.HeldBack`),
/// empty when it did not.
pub fn anyway_text(held: &str) -> String {
    match held {
        "" => "Not paused by itself: nothing to lift.".to_owned(),
        reason => {
            format!("Syncing anyway ({}) until the connection, the battery or the power profile changes.", held_text(reason))
        }
    }
}

/// `sync anyway --all` when no account held back by itself.
pub const NOTHING_TO_LIFT: &str = "No account is paused by itself: nothing to lift.";

/// `sync thumbnails`' answer, for an account of `service`.
pub fn thumbnails_text(on: bool, service: CloudService) -> String {
    if on {
        format!("Thumbnails: on — {}'s previews of images, videos, PDFs and office documents are downloaded.", service.name())
    } else {
        "Thumbnails: off — Dolphin downloads a cloud-only file in full to show its preview while its previews are on.".to_owned()
    }
}

/// `sync free-space`' answer.
pub fn free_space_text(gigabytes: u64) -> String {
    match gigabytes {
        0 => "Free space: nothing is kept free — files kept on this device are downloaded until the disk is full.".to_owned(),
        _ => format!("Free space: {gigabytes} GiB stay free — a file kept on this device is not downloaded while its download would leave less."),
    }
}

/// `sync ignore add` of a pattern that is on the list.
pub fn ignored_already_text(pattern: &str) -> String {
    format!("`{pattern}` is on the list already.")
}

/// `sync ignore add`, done.
pub fn ignore_added_text(pattern: &str) -> String {
    format!("Added `{pattern}`: local files named so are not uploaded.")
}

/// `sync ignore remove`, done.
pub fn ignore_removed_text(pattern: &str) -> String {
    format!("Removed `{pattern}`: local files named so are uploaded from now on.")
}

/// `sync ignore remove` of a pattern that is not on the list.
pub fn not_ignored_text(pattern: &str, prefix: &str) -> String {
    format!("`{pattern}` is not on the list (`{prefix} sync ignore list`)")
}

/// `sync dismiss`, done.
pub const DISMISSED: &str = "Dismissed. The file was left where it is.";

/// After `sync free-up-space` in a folder with pins.
pub const PINS_LEFT: &str = "Files kept on this device (`k1drivectl sync pin`) were left as they are.";

/// What `sync activity` says in the place of the detail for a kind whose events need a
/// sentence, from the event's detail; `None` for every other kind. A name taken in the cloud, a
/// directory not removed and a download that failed carry the code of why, whose sentence is the
/// window's too (`k1drive-text`); a move, where the item was. `service` is the account's.
fn activity_kind_sentence(kind: &str, detail: &str, service: CloudService) -> Option<String> {
    match kind {
        "not-removed-here" => Some(format!("cannot be removed here. {}", k1drive_text::removal_obstacle::text(detail, service))),
        "name-taken-in-onedrive" => Some(format!("cannot be used here. {}", k1drive_text::name_obstacle::text(detail, service))),
        "failed" => Some(k1drive_text::download_failures::text(detail, service)),
        "moved" | "cloud-moved" if !detail.is_empty() => Some(format!("was {detail}")),
        _ => None,
    }
}

/// `sync activity`: one line per event, newest first — time, kind, full
/// path, and the detail in parentheses when there is one; for a name the cloud holds with an
/// item not shown under it, for a directory that could not be removed here and for a download
/// that failed, why, in the catalogue's sentence of its code (`k1drive-text`), as the window says
/// it: each in the words of the account's `service`; for a move, where the item was.
pub fn activity_text(events: &[Event], service: CloudService) -> String {
    if events.is_empty() {
        return "Nothing has happened yet.\n".to_owned();
    }
    let mut out = String::new();
    for Event { at, kind, path, detail } in events {
        let detail = match activity_kind_sentence(kind, detail, service) {
            Some(sentence) => format!("  ({sentence})"),
            None if detail.is_empty() => String::new(),
            None => format!("  ({detail})"),
        };
        out.push_str(&format!("{}  {kind:<10}  {path}{detail}\n", local_time(*at)));
    }
    out
}

#[cfg(test)]
mod tests;
