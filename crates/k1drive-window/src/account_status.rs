//! What the window and the tray say of one account, from its record and the time:
//! [`AccountStatus`]. The daemon decides the state and its reason (`Folder.Overall`), and what
//! the folder's sync is doing when nothing needs the person (`Folder.SyncReason`); here they
//! choose the words, and what the daemon publishes beside them fills the words in: counts,
//! times, the trouble's sentence. The window decides one thing only: that the service is not
//! running.

use k1drive_dbus::overall::{Reason, State};

use crate::account_record::{AccountRecord, UploadQueueProperties, READ_ONLY};
use crate::time_text;

/// What the head of Status offers to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Action {
    /// Nothing: the folder syncs, or waits by itself.
    #[default]
    None,
    /// The service is not running: start it.
    StartService,
    /// A sign-in waits in the browser: it can be given up.
    CancelSignIn,
    /// Signed out: sign in again.
    SignIn,
    /// No folder yet: choose where the OneDrive appears.
    ChooseFolder,
    /// The folder's syncing stopped on an error: a Refresh brings it up again.
    TryAgain,
    /// Paused by the user: resume.
    Resume,
    /// Holding back by itself: sync anyway.
    SyncAnyway,
}

/// What is said of one account now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountStatus {
    pub state: State,
    /// The tray's line.
    pub text: String,
    /// Why the account needs attention, where the line does not say it.
    pub attention: String,
    /// The head of Status: its headline, the sentence under it and its button.
    pub headline: String,
    pub detail: String,
    pub action: Action,
    /// The trouble that does not stop the folder, under the head.
    pub trouble_line: String,
    /// What Issues lists, in one line.
    pub issues_line: String,
    /// The check of the folder on disk while it runs.
    pub scan_line: String,
    /// The words say how long ago: they change with the clock.
    pub ages: bool,
}

/// The Fluent icon of a state, in the window.
pub fn icon(state: State) -> &'static str {
    match state {
        State::Ok => "cloud_checkmark",
        State::Syncing => "arrow_sync",
        State::Warning => "cloud_error",
        State::Paused => "pause",
        State::Offline => "cloud_off",
    }
}

/// "40 s", "2 min", "1 h": how long something takes.
fn duration_text(seconds: u32) -> String {
    match seconds {
        0..=59 => format!("{seconds} s"),
        60..=3_599 => format!("{} min", seconds / 60),
        _ => format!("{} h", seconds / 3_600),
    }
}

/// A sentence of the daemon's, which starts in lower case, as a sentence of its own.
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Why the account holds back by itself (`Folder.HeldBack`), in words.
pub fn held_back_text(reason: &str) -> &'static str {
    match reason {
        "metered" => "Paused: metered connection",
        "on-battery" => "Paused: on battery",
        "power-saver" => "Paused: power-saver mode",
        _ => "Paused by itself",
    }
}

/// `one` for 1, else `many` with the count in place of `%1`.
pub fn plural(count: u64, one: &str, many: &str) -> String {
    if count == 1 {
        one.to_owned()
    } else {
        many.replace("%1", &count.to_string())
    }
}

/// "what · when".
fn joined(first: &str, second: &str) -> String {
    format!("{first} · {second}")
}

/// What needs the user of the changes made here: those that can't upload, and the removals in
/// shared folders that wait for an answer.
fn blocked_texts(queue: &UploadQueueProperties) -> Vec<String> {
    let mut texts = Vec::new();
    if queue.cant_upload_count() > 0 {
        texts.push(plural(u64::from(queue.cant_upload_count()), "1 change can't upload", "%1 changes can't upload"));
    }
    if queue.removal_count() > 0 {
        texts.push(plural(
            u64::from(queue.removal_count()),
            "1 item removed in a shared folder waits for your answer",
            "%1 items removed in shared folders wait for your answer",
        ));
    }
    texts
}

/// The words of what the sync is doing (`Folder.SyncReason`).
struct SyncWords {
    /// The head's, with no count.
    head: String,
    /// The tray's, which counts what moves, since nothing else there does.
    counted: String,
    /// Whether the time of the last check goes with them: not while the cloud asked to wait
    /// or the first listing runs, which say how long or how far themselves.
    checked: bool,
}

impl SyncWords {
    /// The words of `sync` for `record` at `now`.
    fn of(sync: Option<Reason>, record: &AccountRecord, now: i64) -> Self {
        let both = |text: String| Self { head: text.clone(), counted: text, checked: true };
        let folder = &record.folder;
        let cloud = record.account.service.name();
        match sync {
            Some(Reason::Paused) if folder.paused_until > 0 => both(format!("Paused until {}", time_text::text(folder.paused_until, now))),
            Some(Reason::Paused) => both("Paused until you resume".to_owned()),
            Some(Reason::HeldBack) => both(held_back_text(&folder.held_back).to_owned()),
            Some(Reason::Throttled) => {
                let retry_after = record.transfers.retry_after;
                let counted = if retry_after > 0 {
                    format!("{cloud} asked to wait: {} left", duration_text(retry_after))
                } else {
                    format!("{cloud} asked to wait")
                };
                Self { head: format!("{cloud} asked to wait"), counted, checked: false }
            }
            Some(Reason::Listing) => Self {
                head: format!("Getting your {cloud} ready"),
                counted: format!("Getting your {cloud} ready: {} items so far", folder.items_listed),
                checked: false,
            },
            Some(Reason::Transferring) => {
                // What moves, or else the changes that wait to upload.
                let moving = (record.transfers.downloads.len() + record.transfers.uploads.len()) as u64;
                let pending = u64::from(record.queue.pending_count);
                if moving == 0 && pending > 0 {
                    Self {
                        head: "Changes will upload shortly".to_owned(),
                        counted: plural(pending, "1 change will upload shortly", "%1 changes will upload shortly"),
                        checked: true,
                    }
                } else {
                    let counted = if moving > 0 { plural(moving, "Syncing 1 file", "Syncing %1 files") } else { "Syncing".to_owned() };
                    Self { head: "Syncing".to_owned(), counted, checked: true }
                }
            }
            Some(Reason::UpToDate) => both("Up to date".to_owned()),
            // A reason of another build: nothing to say.
            _ => Self { head: String::new(), counted: String::new(), checked: false },
        }
    }
}

impl AccountStatus {
    /// What is said of `record` at `now` (unix seconds).
    pub fn of(record: &AccountRecord, now: i64) -> Self {
        let folder = &record.folder;
        let queue = &record.queue;
        let cloud = record.account.service.name();
        let mut status = Self {
            state: folder.overall_state.unwrap_or(State::Offline),
            text: String::new(),
            attention: String::new(),
            headline: String::new(),
            detail: String::new(),
            action: Action::None,
            trouble_line: String::new(),
            issues_line: String::new(),
            scan_line: String::new(),
            ages: false,
        };
        // While the notification socket is up, changes arrive as they happen: "live" says more
        // than when the last poll ran, and nothing on the line ages.
        let live = folder.live_changes == "connected";
        let (checked_text, freshness) = if live {
            ("live".to_owned(), format!("Changes from {cloud} arrive as they happen"))
        } else if folder.last_checked > 0 {
            let ago = time_text::ago(folder.last_checked, now);
            (format!("checked {ago}"), format!("Checked {ago}"))
        } else {
            (String::new(), String::new())
        };
        let trouble = sentence(&folder.trouble);
        let reason = folder.overall_reason;

        if !record.available() {
            // The one state that is the window's to say: no daemon can say it is not running.
            status.state = State::Offline;
            status.headline = k1drive_text::service::NOT_RUNNING.to_owned();
            status.text = status.headline.clone();
            status.detail = "Until it runs, the folder shows only the files already downloaded, and nothing syncs.".to_owned();
            status.action = Action::StartService;
        } else if reason == Some(Reason::SigningIn) {
            status.headline = "Signing in…".to_owned();
            status.text = status.headline.clone();
            status.detail = "Finish signing in in your browser.".to_owned();
            status.action = Action::CancelSignIn;
        } else if reason == Some(Reason::SignedOut) {
            status.headline = format!("Signed out of {cloud}");
            status.text = status.headline.clone();
            status.detail = "Sign in again to go on syncing. The files already on this device stay.".to_owned();
            status.action = Action::SignIn;
        } else if reason == Some(Reason::WaitingForSecretService) {
            // Signed in all along: the sign-in comes back by itself, and there is nothing to press.
            status.headline = "Waiting for the wallet".to_owned();
            status.text = status.headline.clone();
            status.detail = "This account's sign-in is kept in the system's wallet, which is not running yet. Syncing goes on by \
                             itself once the wallet is open. Or keep the secrets in files: k1drivectl settings secret-store files, \
                             then sign in again."
                .to_owned();
        } else if reason == Some(Reason::NoFolder) {
            status.headline = format!("No {cloud} folder yet");
            status.text = status.headline.clone();
            status.detail = format!("Choose an empty folder: your {cloud} shows up in it, and files download when you open them.");
            status.action = Action::ChooseFolder;
        } else if reason == Some(Reason::Starting) {
            status.headline = "Starting…".to_owned();
            status.text = status.headline.clone();
        } else if reason == Some(Reason::Stopped) {
            // Folder.Trouble is then everything the folder stopped on, shown as it is.
            status.text = if folder.trouble.is_empty() { "Syncing has stopped".to_owned() } else { folder.trouble.clone() };
            status.headline = "Syncing stopped".to_owned();
            status.detail = trouble.clone();
            status.action = Action::TryAgain;
        } else {
            let sync = folder.sync_reason;
            let words = SyncWords::of(sync, record, now);
            let with_checked = |text: &str| if checked_text.is_empty() { text.to_owned() } else { joined(text, &checked_text) };

            // The tray's line: the cloud's wait and the first listing say how long and how far;
            // else the trouble that does not stop the folder, whatever the reason is; else what
            // the sync is doing.
            status.text = if !words.checked {
                words.counted.clone()
            } else if !trouble.is_empty() {
                with_checked(&trouble)
            } else {
                with_checked(&words.counted)
            };
            if words.checked && !checked_text.is_empty() {
                status.ages = !live;
            }

            // The head of Status, by the reason.
            if reason == Some(Reason::Throttled) {
                let retry_after = record.transfers.retry_after;
                status.headline = words.head;
                status.detail = if retry_after > 0 { format!("{} left", duration_text(retry_after)) } else { String::new() };
            } else if reason == Some(Reason::Listing) {
                status.headline = words.head;
                status.detail = plural(folder.items_listed, "1 item so far", "%1 items so far");
            } else if reason == Some(Reason::Unreachable) {
                status.headline = format!("Can't reach {cloud}");
                status.detail = if trouble.is_empty() { freshness.clone() } else { trouble.clone() };
            } else if status.state == State::Warning {
                // What needs the user is the line under the head; the button is what ends a
                // pause, which the folder may be in too.
                status.headline = "Needs your attention".to_owned();
                status.detail = if words.checked { with_checked(&words.head) } else { words.head };
                status.action = match sync {
                    Some(Reason::Paused) => Action::Resume,
                    Some(Reason::HeldBack) => Action::SyncAnyway,
                    _ => Action::None,
                };
            } else if reason == Some(Reason::Paused) {
                status.headline = words.head;
                status.detail = "Nothing syncs in the background. Files still download when you open them, and changes made \
                                 here wait."
                    .to_owned();
                status.action = Action::Resume;
            } else if reason == Some(Reason::HeldBack) {
                status.headline = words.head;
                status.detail =
                    "Nothing syncs in the background, as set in Settings. Files still download when you open them.".to_owned();
                status.action = Action::SyncAnyway;
            } else {
                status.headline = words.head;
                status.detail = freshness;
            }
            // Unreachable says its trouble under the headline already.
            if reason != Some(Reason::Unreachable) {
                status.trouble_line = trouble;
            }
            // Changes made here are not uploaded: the account is read-only, or two-way with a
            // folder that runs read-only for now.
            let read_only = if record.account.mode == READ_ONLY {
                "Read-only"
            } else if !folder.writable {
                "Read-only for now"
            } else {
                ""
            };
            if !read_only.is_empty() {
                status.detail = if status.detail.is_empty() { read_only.to_owned() } else { joined(read_only, &status.detail) };
            }

            // Why the account needs attention, where the line does not say it.
            status.attention = match reason {
                Some(Reason::Conflicts) => plural(
                    u64::from(record.conflict_count),
                    &format!("Kept both versions of 1 file changed here and in {cloud}"),
                    &format!("Kept both versions of %1 files changed here and in {cloud}"),
                ),
                Some(Reason::QuotaFull) => {
                    plural(u64::from(queue.space_waiting_count), &format!("{cloud} is full: 1 file waits for space"), &format!("{cloud} is full: %1 files wait for space"))
                }
                Some(Reason::TooBig) => plural(
                    u64::from(queue.too_big_count),
                    &format!("1 file is too big for the space left in {cloud}"),
                    &format!("%1 files are too big for the space left in {cloud}"),
                ),
                Some(Reason::Blocked) => blocked_texts(queue).join(" · "),
                _ => String::new(),
            };
        }

        // What Issues lists that needs the user, for a folder there is.
        if record.available() && !folder.path.is_empty() {
            let mut issues = Vec::new();
            if queue.quota_full {
                issues.push(plural(
                    u64::from(queue.space_waiting_count),
                    &format!("{cloud} is full: 1 file waits for space"),
                    &format!("{cloud} is full: %1 files wait for space"),
                ));
            }
            if queue.too_big_count > 0 {
                issues.push(plural(
                    u64::from(queue.too_big_count),
                    &format!("1 file is too big for the space left in {cloud}"),
                    &format!("%1 files are too big for the space left in {cloud}"),
                ));
            }
            issues.extend(blocked_texts(queue));
            if record.conflict_count > 0 {
                issues.push(plural(u64::from(record.conflict_count), "Kept both versions of 1 file", "Kept both versions of %1 files"));
            }
            status.issues_line = issues.join(" · ");
        }

        // The check of the folder on disk at the start of its sync, while it runs.
        if record.scan.state == "running" {
            let why = if record.scan.reason == "start" { "as syncing started".to_owned() } else { record.scan.reason.clone() };
            status.scan_line = format!("Checking local files — started {}, {why}", time_text::ago(record.scan.started, now));
            status.ages = true;
        }
        status
    }
}

#[cfg(test)]
mod tests;
