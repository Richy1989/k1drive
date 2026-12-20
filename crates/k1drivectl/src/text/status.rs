//! `status` and `sync status`: what was read of an account and of its folder, and how it is
//! printed.

use k1drive_dbus::overall::{Overall, Reason};
use k1drive_dbus::rows::RemovalsToConfirm;
use k1drive_text::CloudService;

use super::formats::{checked_text, human_bytes, local_time, seconds_text};
use super::transfers::waiting_download_text;
use super::uploads::{removals_to_confirm_text, space_waiting_text, waiting_text};

/// `status`'s `Problem:` line: trouble that belongs to no account (`Accounts.LastError`);
/// nothing when there is none.
pub fn problem_line(trouble: &str) -> String {
    if trouble.is_empty() {
        String::new()
    } else {
        format!("{:<12}{trouble}\n", "Problem:")
    }
}

/// `status`'s line on a newer release (`Accounts.NewerRelease`: its version and its page);
/// nothing when there is none.
pub fn newer_release_line((version, page): &(String, String)) -> String {
    if version.is_empty() {
        String::new()
    } else {
        format!("{:<12}K1Drive {version} is out: {page}\n", "Release:")
    }
}

/// `status`'s `Accounts:` line when there is no account yet.
pub fn no_account_line() -> String {
    format!("{:<12}none yet: `k1drivectl account add` signs in to OneDrive, Google Drive or Nextcloud and adds one\n", "Accounts:")
}

/// One account's block under its label, in `status` and `sync status` when they show several.
pub fn account_block(label: &str, block: &str) -> String {
    format!("\n{label}\n{}", super::formats::indented(block))
}

/// One account as `Account`'s properties say it: what `status` shows. A value is `None`
/// when the daemon has no such property (an older build, not restarted): its line is left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountStatus {
    /// The account's service (`Account.Service`).
    pub service: CloudService,
    pub label: Option<String>,
    /// `signed-out`, `signing-in` or `signed-in`.
    pub state: Option<String>,
    pub mode: Option<String>,
    pub display_name: Option<String>,
    pub email: String,
    /// Bytes used and in all; 0 in all where there is no limit.
    pub quota: Option<(u64, u64)>,
    pub last_error: String,
    /// `Account.ReadOnlyWanted` with `Account.UnsentBeforeReadOnly`: how many changes an
    /// account that waits to switch to read-only has still to send; `None` with no such wish.
    pub read_only_wish: Option<u64>,
    /// `Folder.Overall` of the account's folder: the state the account is in as a whole,
    /// and the reason.
    pub overall: Option<Overall>,
    /// `Folder.Trouble`: the sentence of the trouble there is now, or empty.
    pub trouble: String,
    /// `Transfers.RetryAfter`: seconds left of the wait the cloud asked for; 0 with none.
    pub retry_after: u32,
    /// `Account.ClientId` and `Account.Tenant`: the account's own app registration, an empty
    /// client ID for K1Drive's.
    pub registration: Option<(String, String)>,
}

/// The lines of an account's own app registration, in `status` and `account app-registration`:
/// its client ID and, for an account of `service` that has one, its tenant (`Account.ClientId`,
/// `Account.Tenant`); nothing for an account on K1Drive's, `client_id` empty. A Google Drive
/// account has no tenant: its line is left out.
pub fn registration_lines(client_id: &str, tenant: &str, service: CloudService) -> String {
    if client_id.is_empty() {
        return String::new();
    }
    let client_id_line = format!("{:<12}{client_id} (your own app registration)\n", "Client ID:");
    if service == CloudService::GoogleDrive {
        return client_id_line;
    }
    let tenant = if tenant.is_empty() { "common (any organization and personal accounts)" } else { tenant };
    format!("{client_id_line}{:<12}{tenant}\n", "Tenant:")
}

/// `account app-registration` with no option: the account's own registration as `status`
/// says it, under the account's label when there are several (`tag`); for an account on
/// K1Drive's, that. `service` is the account's.
pub fn registration_shown_text(tag: &str, client_id: &str, tenant: &str, service: CloudService) -> String {
    if service.signs_in_with_password() {
        return format!("{tag}None: a {} account needs no app registration\n", service.name());
    }
    if client_id.is_empty() {
        return format!("{tag}K1Drive's own app registration\n");
    }
    let heading = if tag.is_empty() { String::new() } else { format!("{}\n", tag.trim_end()) };
    format!("{heading}{}", registration_lines(client_id, tenant, service))
}

/// `account consent` that asked for no sign-in, by `Account.AllFilesConsent` read after it:
/// given already, or not needed at all. `tag` is what a success line starts with.
pub fn consent_not_asked_text(tag: &str, consent: &str) -> String {
    match consent {
        "given" => format!("{tag}Already allowed: K1Drive reaches the files shared with this account and its organization's libraries.\n"),
        _ => format!("{tag}Nothing to allow: this account reaches the files shared with it with the access it has.\n"),
    }
}

/// `account consent`, done.
pub const CONSENT_GIVEN: &str = "Allowed: K1Drive reaches the files shared with this account and its organization's libraries.";

/// `account app-registration` asked for the registration the account has already.
pub const ALREADY_ON_REGISTRATION: &str = "Already on this app registration.";

/// `account app-registration`, done.
pub const REGISTRATION_CHANGED: &str = "Signed in with the new app registration.";

/// The `Overall:` line's text, in `status` and `sync status`: the state the daemon decided
/// (`Folder.Overall`), said in words by its reason. The reasons that are about the trouble say
/// it (`trouble`, `Folder.Trouble`): a folder that stopped, trouble that does not stop it and
/// the cloud out of reach. Under any other reason the trouble is not on this line: `sync status`
/// has it in `Last error:`. Nothing here decides a state: a reason this build does not know is
/// printed as the daemon spelled it. `retry_after` is `Transfers.RetryAfter`, the seconds left
/// of the wait the cloud asked for, said under the reason `throttled`; `service` is the
/// account's, which the words name.
pub fn overall_text(overall: &Overall, trouble: &str, retry_after: u32, service: CloudService) -> String {
    let state = overall.state.as_str();
    let name = service.name();
    // The trouble's sentence, or what stands for it when the daemon sent none.
    let said = |otherwise: &str| if trouble.is_empty() { otherwise.to_owned() } else { trouble.to_owned() };
    let words = match Reason::parse(&overall.reason) {
        Some(Reason::SigningIn) => "signing in".to_owned(),
        Some(Reason::SignedOut) => format!("signed out of {name}"),
        Some(Reason::WaitingForSecretService) => {
            "waiting for the wallet: open it, or keep the secrets in files (k1drivectl settings secret-store files) and sign in again".to_owned()
        }
        Some(Reason::NoFolder) => format!("no {name} folder yet"),
        Some(Reason::Unreachable) => said(&format!("{name} cannot be reached")),
        Some(Reason::Starting) => "starting".to_owned(),
        Some(Reason::Listing) => format!("listing your {name}"),
        Some(Reason::Transferring) => "files are downloading or uploading, or changes wait to upload".to_owned(),
        Some(Reason::Stopped) if trouble.is_empty() => "syncing has stopped".to_owned(),
        Some(Reason::Stopped) => format!("syncing has stopped: {trouble}"),
        Some(Reason::Conflicts) => "changed files were moved out of the way".to_owned(),
        Some(Reason::QuotaFull) => format!("{name} is full: files wait for space"),
        Some(Reason::TooBig) => format!("files are too big for the space left in {name}"),
        Some(Reason::Blocked) => "changes made here wait for you".to_owned(),
        Some(Reason::Trouble) => said("something is wrong"),
        Some(Reason::Paused) => "you paused syncing".to_owned(),
        Some(Reason::HeldBack) => "the account holds back by itself".to_owned(),
        Some(Reason::Throttled) if retry_after == 0 => format!("{name} asked to wait"),
        Some(Reason::Throttled) => format!("{name} asked to wait: {} left", seconds_text(u64::from(retry_after))),
        Some(Reason::UpToDate) => "up to date".to_owned(),
        None => overall.reason.clone(),
    };
    format!("{state} — {words}")
}

/// `status` for one account. `alone` when this account is all `status` shows: its label is
/// printed with it. When `status` shows several, each block is headed by its label.
pub fn status_text(status: &AccountStatus, alone: bool) -> String {
    let mut out = String::new();
    let mut line = |label: &str, value: &str| out.push_str(&format!("{label:<12}{value}\n"));
    if let (true, Some(label)) = (alone, &status.label) {
        line("Label:", label);
    }
    line("Service:", status.service.name());
    if let Some(state) = &status.state {
        line("State:", state);
    }
    if let Some(overall) = &status.overall {
        line("Overall:", &overall_text(overall, &status.trouble, status.retry_after, status.service));
    }
    if let Some((client_id, tenant)) = &status.registration {
        out.push_str(&registration_lines(client_id, tenant, status.service));
    }
    let mut line = |label: &str, value: &str| out.push_str(&format!("{label:<12}{value}\n"));
    if let Some(mode) = &status.mode {
        match status.read_only_wish {
            Some(unsent) => line("Mode:", &format!("{mode}, {}", switching_text(unsent))),
            None => line("Mode:", mode),
        }
    }
    if status.state.as_deref() == Some("signed-in") {
        if let Some(name) = &status.display_name {
            line("Account:", &format!("{name} <{}>", status.email));
        }
        if let Some((used, 0)) = status.quota {
            line("Storage:", &format!("{} used", human_bytes(used)));
        } else if let Some((used, total)) = status.quota {
            line("Storage:", &format!("{} of {} used", human_bytes(used), human_bytes(total)));
        }
    }
    if !status.last_error.is_empty() {
        line("Last error:", &status.last_error);
    }
    out
}

/// An account that keeps a wish for read-only, in words.
fn switching_text(unsent: u64) -> String {
    match unsent {
        1 => "switching to read-only: 1 change still to send".to_owned(),
        unsent => format!("switching to read-only: {unsent} changes still to send"),
    }
}

/// The two ways out of a switch to read-only that waits. `prefix` is the command with the
/// account chosen.
fn switching_ways_out_text(prefix: &str) -> String {
    format!(
        "It switches by itself once they are sent. `{prefix} account mode read-only --force` switches now: what is \
         not sent stays on this computer, and is sent when the account is read-write again. `{prefix} account mode \
         read-write` cancels the switch.\n"
    )
}

/// `account mode` with no mode given: the mode; of an account that waits to switch to
/// read-only (`read_only_wish`: how many changes it has still to send), that and the two
/// ways out; and `Account.LastError` when it says something. `tag` is what a success line
/// starts with, `prefix` the command with the account chosen.
pub fn mode_shown_text(tag: &str, prefix: &str, mode: &str, read_only_wish: Option<u64>, last_error: &str) -> String {
    let mut out = format!("{tag}{mode}\n");
    if let Some(unsent) = read_only_wish {
        let mut said = switching_text(unsent);
        said[..1].make_ascii_uppercase();
        out.push_str(&format!("{said}. {}", switching_ways_out_text(prefix)));
    }
    if !last_error.is_empty() {
        out.push_str(&format!("{:<12}{last_error}\n", "Last error:"));
    }
    out
}

/// `account mode read-write` of an account that waited to switch to read-only, done.
pub const SWITCH_CANCELLED: &str = "Read-write: the switch to read-only is cancelled, and changes go on being uploaded.";

/// What came of `account mode read-only`, as the account says it afterwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadOnlyAsked {
    /// The account is read-only.
    Switched,
    /// Changes are unsent, and the switch was not forced: the account sends them and
    /// switches by itself. How many are still to send.
    Waits { unsent: u64 },
    /// The account says neither: it is read-write, with no word of a switch.
    NotSaid,
}

/// What came of `account mode read-only`, from `Account.Mode` and the account's wish for
/// read-only (how many changes it has still to send, `None` with no wish), read after
/// `SetMode` answered.
pub fn decide_read_only_asked(mode: &str, read_only_wish: Option<u64>) -> ReadOnlyAsked {
    match (mode, read_only_wish) {
        ("read-only", _) => ReadOnlyAsked::Switched,
        (_, Some(unsent)) => ReadOnlyAsked::Waits { unsent },
        (_, None) => ReadOnlyAsked::NotSaid,
    }
}

/// `account mode read-only`, done. `tag` is what a success line starts with, `prefix` the
/// command with the account chosen.
pub fn read_only_asked_text(tag: &str, prefix: &str, asked: ReadOnlyAsked) -> String {
    match asked {
        ReadOnlyAsked::Switched => format!(
            "{tag}Read-only: the folder's files are read-only again, and nothing changed in it is uploaded. What was \
             not sent stays on this computer, and is sent when the account is read-write again.\n"
        ),
        ReadOnlyAsked::Waits { unsent } => {
            let mut said = switching_text(unsent);
            said[..1].make_ascii_uppercase();
            format!("{tag}{said}. {}", switching_ways_out_text(prefix))
        }
        ReadOnlyAsked::NotSaid => format!("{tag}Read-only was asked for; `{prefix} account mode` shows the mode the account is in.\n"),
    }
}

/// One account's folder as its interfaces' properties say it: what `sync status` shows. A
/// value is `None` when the daemon has no such property (an older build, not restarted): its
/// line is left out. The values whose line is printed only when they say something are read
/// as nothing then.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderStatus {
    /// The service of the folder's account (`Account.Service`).
    pub service: CloudService,
    /// `Folder.Path`: empty with no folder.
    pub path: String,
    /// `Folder.State`.
    pub state: Option<String>,
    pub last_error: String,
    /// `Folder.Overall`: the state the account is in as a whole, and the reason.
    pub overall: Option<Overall>,
    /// `Folder.Trouble`: the sentence of the trouble there is now, or empty.
    pub trouble: String,
    /// `Transfers.RetryAfter`: seconds left of the wait the cloud asked for; 0 with none.
    pub retry_after: u32,
    /// `Folder.Source`: the word of the account's service, `local`, or empty.
    pub source: String,
    /// Items in the cloud, and items in the folder.
    pub items: Option<(u64, u64)>,
    pub skipped: u64,
    /// Unix seconds of the last check with the cloud; 0 for never.
    pub last_checked: Option<i64>,
    /// `Folder.LiveChanges`.
    pub live_changes: String,
    /// `Account.Mode` of the folder's account.
    pub mode: Option<String>,
    /// `Folder.Writable`: whether what is changed in the folder is uploaded now.
    pub writable: Option<bool>,
    /// Files left to download, and their size.
    pub download_left: Option<(u32, u64)>,
    pub scan: Option<LocalScan>,
    /// Changes waiting to be uploaded, and the size of what they send.
    pub pending: Option<(u32, u64)>,
    /// Changes that need the user.
    pub blocked: u32,
    /// Of those, by shared folder, the removals made here that wait for the person's answer.
    pub removals_to_confirm: Vec<RemovalsToConfirm>,
    /// The cloud is full; then the changes that wait for space, and their size.
    pub quota_full: bool,
    pub quota_waiting: u32,
    pub quota_waiting_bytes: u64,
    /// Files refused as too big for the space left.
    pub too_big: u32,
    pub paused: bool,
    /// Unix seconds when the pause ends by itself; 0 until resumed.
    pub paused_until: i64,
    /// `Folder.HeldBack`: why the account holds back by itself, or empty.
    pub held_back: String,
    /// `Transfers.RetryAfterRefusal`: the file a program was first refused the content of
    /// during the wait the cloud asked for, or empty.
    pub retry_after_refusal: String,
    /// What the folder's files take on this disk.
    pub local_bytes: Option<u64>,
    /// Files and folders with a pin of their own, and the sizes of the files they hold.
    pub pinned: Option<(u32, u64)>,
    pub conflicts: u32,
}

/// `sync status` for one account's folder, as it was read at `now` (unix seconds).
///
/// `Folder.State` is `none` on an ordinary machine that has never registered a folder: that
/// prints as an unremarkable "(none)", not an error. `error` means a folder is registered
/// and something needs attention; `LastError` then carries the detail and is always printed
/// with it.
///
/// A registered folder gets a `Files:` line, saying what reading a file that is not
/// downloaded does.
///
/// The `Overall:` line is the state of the account as a whole, as the daemon decided it
/// ([`overall_text`]); the lines after it are what the daemon counts and measures.
///
/// The lines about the cloud are printed for a folder that shows the cloud; `On this
/// computer:` and `Always on this device:` for a folder that is up; `Conflicts:` when there
/// are any. `prefix` is how a suggested command starts.
pub fn sync_status_text(status: &FolderStatus, prefix: &str, now: i64) -> String {
    let changes_label = format!("Changes from {}:", status.service.name());
    // The longest label, `Changes from Google Drive:` too, and two spaces.
    let w = SYNC_STATUS_WIDTH.max(changes_label.len() + 2);
    let mut out = String::new();
    let mut line = |label: &str, value: &str| out.push_str(&format!("{label:<w$}{value}\n"));
    let state = status.state.as_deref().unwrap_or_default();
    line("Folder:", if status.path.is_empty() { "(none)" } else { &status.path });
    if let Some(overall) = &status.overall {
        line("Overall:", &overall_text(overall, &status.trouble, status.retry_after, status.service));
    }
    if status.state.is_some() {
        line("State:", state);
    }
    if let Some(files) = files_line(state, status.service) {
        line("Files:", &files);
    }
    if !status.last_error.is_empty() {
        line("Last error:", &status.last_error);
    }
    let name = status.service.name();
    if CloudService::from_word(&status.source).is_some() {
        if let Some((listed, placed)) = status.items {
            line("Items:", &format!("{listed} in {name}, {placed} in the folder"));
        }
        if status.skipped > 0 {
            line("Skipped:", &format!("{} (see `{prefix} sync skipped`)", status.skipped));
        }
        if let Some(last_checked) = status.last_checked {
            line("Last checked:", &checked_text(last_checked, now));
        }
        if let Some(live) = live_text(&status.live_changes) {
            line(&changes_label, live);
        }
        if let Some(mode) = &status.mode {
            line("Mode:", &mode_text(mode, status.writable));
        }
        if let Some((count, bytes)) = status.download_left {
            line("Waiting to download:", &waiting_download_text(count, bytes));
        }
        if let Some(scan) = &status.scan {
            line("Local scan:", &local_scan_text(scan, now));
        }
        if let Some((pending, bytes)) = status.pending {
            if status.mode.as_deref() == Some("read-write") || pending > 0 || status.blocked > 0 {
                line("Waiting to upload:", &waiting_text(pending, bytes));
            }
        }
        // The removals that wait for an answer have lines of their own.
        let removals = status.removals_to_confirm.iter().fold(0u32, |sum, waiting| sum.saturating_add(waiting.count));
        let blocked = status.blocked.saturating_sub(removals);
        if blocked > 0 {
            line("Blocked:", &format!("{blocked} (see `{prefix} sync not-uploaded`)"));
        }
        for waiting in &status.removals_to_confirm {
            line("Removed here:", &removals_to_confirm_text(waiting, prefix, status.service));
        }
        if status.quota_full {
            line("Waiting for space:", &space_waiting_text(status.quota_waiting, status.quota_waiting_bytes, status.service));
        }
        if status.too_big > 0 {
            line("Too big for the space:", &format!("{} (see `{prefix} sync upload-queue`)", status.too_big));
        }
        if status.paused {
            line("Paused until:", &paused_text(status.paused_until, prefix));
        }
        if !status.held_back.is_empty() {
            line("Paused by itself:", &format!("{} (`{prefix} sync anyway` syncs now)", held_text(&status.held_back)));
        }
        if status.retry_after > 0 {
            line("Asked to wait:", &asked_to_wait_text(status.retry_after, &status.retry_after_refusal, status.service));
        }
    }
    // A folder not brought up yet has its path and the state `waiting`: nothing has measured it.
    if !status.path.is_empty() && state != "none" && state != "waiting" {
        if let Some(bytes) = status.local_bytes {
            line("On this computer:", &human_bytes(bytes));
        }
        if let Some((pinned, bytes)) = status.pinned {
            line("Always on this device:", &format!("{pinned} ({})", human_bytes(bytes)));
        }
    }
    if status.conflicts > 0 {
        line("Conflicts:", &format!("{} (see `{prefix} sync conflicts`)", status.conflicts));
    }
    out
}

/// The width of `sync status`'s label column: `Always on this device:` is the
/// longest label but `Changes from …:` of a service with a longer name, which widens it.
const SYNC_STATUS_WIDTH: usize = 24;

/// `sync status`'s `Mode:` line: the account's mode, and for a read-write account whether
/// the folder is `writable` (`Folder.Writable`) — one that is not runs read-only for now. A
/// daemon that does not say (`None`) leaves the account's mode alone.
pub fn mode_text(mode: &str, writable: Option<bool>) -> String {
    match mode {
        "read-write" if writable == Some(false) => {
            "read-write, but this folder is read-only for now: nothing made or changed here is uploaded".to_owned()
        }
        "read-write" => "read-write: changes made here are uploaded".to_owned(),
        "read-only" => "read-only: nothing made or changed here is uploaded".to_owned(),
        other => other.to_owned(),
    }
}

/// The check of the folder on disk at its start, as `LocalScan`'s properties say it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalScan {
    pub state: String,
    pub reason: String,
    pub started: i64,
    pub finished: i64,
    pub took: u32,
}

/// `sync status`'s `Local scan:` line: `running (2 min, as syncing started)`,
/// `last finished 5 min ago (took 40 s)`, or `not yet since the daemon started`.
pub fn local_scan_text(scan: &LocalScan, now: i64) -> String {
    match scan.state.as_str() {
        "running" => {
            let running = seconds_text(u64::try_from(now - scan.started).unwrap_or(0));
            format!("running ({running}, {})", scan_reason_text(&scan.reason))
        }
        _ if scan.finished == 0 => "not yet since the daemon started".to_owned(),
        _ => format!("last finished {} (took {})", checked_text(scan.finished, now), seconds_text(u64::from(scan.took))),
    }
}

/// Why a local scan runs, after its count.
pub fn scan_reason_text(reason: &str) -> String {
    match reason {
        "start" => "as syncing started".to_owned(),
        other => other.to_owned(),
    }
}

/// `sync status`'s `Paused until:` line.
pub fn paused_text(until: i64, prefix: &str) -> String {
    if until == 0 {
        format!("resumed (`{prefix} sync resume`)")
    } else {
        format!("{} (`{prefix} sync resume` ends it now)", local_time(until))
    }
}

/// `sync status`'s `Asked to wait:` line, while the `Retry-After` of the account's `service`
/// runs: the time left (`Transfers.RetryAfter`), what it means for a file that is not
/// downloaded, and the first file a program was refused meanwhile
/// (`Transfers.RetryAfterRefusal`), when one was.
pub fn asked_to_wait_text(retry_after: u32, refusal: &str, service: CloudService) -> String {
    let mut said =
        format!("{} left: {} asked for it; a file that is not downloaded cannot be read until then", seconds_text(u64::from(retry_after)), service.name());
    if !refusal.is_empty() {
        said.push_str(&format!(" (not read meanwhile: {refusal})"));
    }
    said
}

/// How changes made in the cloud arrive (`Folder.LiveChanges`), as `sync status` says it;
/// nothing while `off`: the pause or the hold says why already.
pub fn live_text(live: &str) -> Option<&'static str> {
    match live {
        "connected" => Some("live"),
        "connecting" => Some("every minute (connecting)"),
        _ => None,
    }
}

/// Why an account holds back by itself (`Folder.HeldBack`), as `sync status` says it.
pub fn held_text(reason: &str) -> &str {
    match reason {
        "metered" => "metered connection",
        "on-battery" => "on battery",
        "power-saver" => "power-saver mode",
        other => other,
    }
}

/// What reading a file does in a folder in `state`, for the states where that is known:
/// `ready` (the folder's mount downloads it), `listing`, and `waiting`, a folder that is not
/// up yet. `error` says nothing of it — `LastError` does — and `none` has no folder to talk
/// about. `service` is the account's.
fn files_line(state: &str, service: CloudService) -> Option<String> {
    let name = service.name();
    match state {
        "ready" => Some(format!("a file that is not downloaded is read from {name} when something reads it")),
        "listing" => Some(format!("the folder is being filled with your {name}'s items")),
        "waiting" => Some("not yet: the folder is being brought up".to_owned()),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
