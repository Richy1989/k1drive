//! What K1Drive tells in notifications, decided from each account's events and changes
//! ([`Notifier`]): the first of a kind at once, the rest of the next 10 seconds in one summary;
//! the cloud turning full and the cloud asking to wait, once each; a sign-out that is news, after
//! 2 seconds, unless the account went meanwhile. Each in the words of the account's service.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use k1drive_dbus::rows::Event;
use k1drive_dbus::DownloadFailure;
use k1drive_reason::Reason;
use k1drive_text::{download_failures, CloudService};
use zbus::zvariant::OwnedObjectPath;

use crate::account_list::AccountList;
use crate::account_record::{AccountRecord, SIGNED_IN};
use crate::status_view::upload_reason_text;
use crate::{folder_text, skip_reason};

/// How long the notices of one kind after the first are gathered into a summary.
pub const WINDOW: Duration = Duration::from_secs(10);
/// How long a sign-out waits: the account may be going, and its notice with it.
pub const SIGN_OUT_DELAY: Duration = Duration::from_secs(2);

const SIGNED_OUT: &str = "signed-out";

/// One notification.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Notice {
    /// The kind: notices of one kind are gathered.
    pub event: &'static str,
    /// Where a click on it leads in the window.
    pub section: &'static str,
    pub title: String,
    pub text: String,
    /// The file "Show in Folder" shows; none when empty.
    pub show_path: String,
    /// How many it stands for.
    pub count: u32,
    pub account: Option<OwnedObjectPath>,
    /// The page "Open Release Page" opens; none when empty.
    pub link: String,
    /// The shared folder "Delete for Everyone" and "Restore" answer for; none when empty.
    pub shared_folder: String,
}

impl Notice {
    fn new(event: &'static str, section: &'static str, title: &str, text: String, show_path: &str) -> Self {
        Self { event, section, title: title.to_owned(), text, show_path: show_path.to_owned(), count: 1, ..Self::default() }
    }
}

/// The notices of one kind after the first.
#[derive(Debug, Clone)]
struct Window {
    ends_at: Instant,
    pending: u32,
    last: Notice,
}

/// What one account's notices remember.
#[derive(Debug, Default)]
struct AccountWatch {
    /// The cloud was full, when the folder has answered.
    full: Option<bool>,
    /// The file refused while the cloud asked to wait.
    wait_refusal: String,
    state: String,
    sign_out_asked: bool,
    sign_out_due: Option<Instant>,
    windows: HashMap<&'static str, Window>,
}

/// The name of the file or folder at `path`.
fn file_name(path: &str) -> &str {
    let name = folder_text::name(path);
    if name.is_empty() {
        path
    } else {
        name
    }
}

/// What a failed event is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    None,
    DiskFull,
    Upload,
    Download,
}

/// What kind of failure an event of `kind` with `detail` is.
pub fn classify(kind: &str, detail: &str) -> Failure {
    if kind == "upload-failed" {
        return Failure::Upload;
    }
    if kind != "failed" {
        return Failure::None;
    }
    // The daemon's code: the disk of this computer full is a notice of its own.
    if DownloadFailure::parse(detail) == DownloadFailure::NoDiskSpace {
        Failure::DiskFull
    } else {
        Failure::Download
    }
}

/// Where the space an upload waits for is freed, in an account of `service`: Google's storage is
/// the account's, shared by its services.
fn space_place(service: CloudService) -> &'static str {
    match service {
        CloudService::OneDrive => "OneDrive",
        CloudService::GoogleDrive => "the Google account's storage",
    }
}

/// The notice of an event of the activity log of an account of `service`, if it has one.
pub fn of_event(event: &Event, service: CloudService) -> Option<Notice> {
    let name = file_name(&event.path);
    let detail = event.detail.as_str();
    let cloud = service.name();
    let notice = match event.kind.as_str() {
        // The path is the directory; rmdir itself could only say "not empty". Nothing to press.
        "not-removed-here" => Notice::new(
            "notRemovedHere",
            "notInFolder",
            "Folder not removed",
            format!("{name} cannot be removed here: it holds items that can't be shown in the folder. Remove it in {cloud}."),
            "",
        ),
        // The path is the name asked for, the detail the reason of what holds it.
        "name-taken-in-onedrive" => Notice::new(
            "nameTaken",
            "notInFolder",
            &format!("Name taken in {cloud}"),
            format!(
                "{name} can't be used here: {cloud} has an item of this name that can't be shown in the folder. {} Rename it in {cloud} to use the name.",
                skip_reason::text(detail)
            ),
            "",
        ),
        // A file changed on both sides: the detail is the copy kept beside it.
        "conflict" => Notice::new(
            "conflict",
            "keptBothVersions",
            "Changed on both sides",
            format!("{name} changed here and in {cloud}. Kept both versions: yours is {}.", file_name(detail)),
            detail,
        ),
        kind => match classify(kind, detail) {
            Failure::None => return None,
            Failure::DiskFull => Notice::new(
                "diskFull",
                "status",
                "Not enough disk space",
                format!("{name} could not be downloaded: the disk is full."),
                "",
            ),
            Failure::Upload if Reason::parse(detail) == Reason::Quota => Notice::new(
                "uploadFailed",
                "cantUpload",
                &format!("{cloud} is full"),
                format!("{name} can't upload until there is space in {}.", space_place(service)),
                &event.path,
            ),
            Failure::Upload => Notice::new(
                "uploadFailed",
                "cantUpload",
                "Can't upload",
                format!("{name} can't upload. {}", upload_reason_text(detail, service)),
                &event.path,
            ),
            Failure::Download => Notice::new(
                "downloadFailed",
                "history",
                "Download failed",
                if detail.is_empty() {
                    format!("{name} could not be downloaded.")
                } else {
                    format!("{name} could not be downloaded. {}", download_failures::text(detail, service))
                },
                "",
            ),
        },
    };
    Some(notice)
}

/// `one` for 1, else `many` with `{}` for `count`.
fn plural(count: u32, one: &str, many: &str) -> String {
    if count == 1 {
        one.to_owned()
    } else {
        many.replace("{}", &count.to_string())
    }
}

/// The summary of the notices gathered in `window`, of an account of `service`.
fn summary(window: &Window, service: CloudService) -> Notice {
    let n = window.pending;
    let cloud = service.name();
    let mut notice = window.last.clone();
    notice.count = n;
    let text = match notice.event {
        "diskFull" => plural(n, "1 more file could not be downloaded: the disk is full.", "{} more files could not be downloaded: the disk is full."),
        "downloadFailed" => plural(n, "1 more file could not be downloaded.", "{} more files could not be downloaded."),
        // "Show in Folder" stays on the last copy kept.
        "conflict" => plural(
            n,
            &format!("1 more file changed here and in {cloud}; kept both versions."),
            &format!("{{}} more files changed here and in {cloud}; kept both versions."),
        ),
        "notRemovedHere" => plural(n, "1 more folder cannot be removed here.", "{} more folders cannot be removed here."),
        "nameTaken" => plural(
            n,
            &format!("1 more name is taken in {cloud} by an item that can't be shown here."),
            &format!("{{}} more names are taken in {cloud} by items that can't be shown here."),
        ),
        "throttled" => plural(
            n,
            &format!("1 more file could not be opened: {cloud} asked to wait."),
            &format!("{{}} more files could not be opened: {cloud} asked to wait."),
        ),
        "uploadFailed" => plural(n, "1 more change can't upload.", "{} more changes can't upload."),
        _ => return notice,
    };
    notice.text = text;
    notice
}

/// Every account's notices.
#[derive(Debug, Default)]
pub struct Notifier {
    accounts: HashMap<OwnedObjectPath, AccountWatch>,
}

impl Notifier {
    /// The account's own watch, made as its record is first seen.
    fn watch(&mut self, record: &AccountRecord) -> &mut AccountWatch {
        self.accounts
            .entry(record.path.clone())
            .or_insert_with(|| AccountWatch { state: record.account.state.clone(), ..AccountWatch::default() })
    }

    /// Sends `notice` of `record` now, or gathers it for the summary.
    fn post(&mut self, list: &AccountList, record: &AccountRecord, mut notice: Notice, now: Instant, out: &mut Vec<Notice>) {
        notice.account = Some(record.path.clone());
        if list.records().len() > 1 {
            notice.title = format!("{} — {}", notice.title, record.label());
        }
        let watch = self.watch(record);
        flush(watch, record.account.service, now, out);
        match watch.windows.get_mut(notice.event) {
            None => {
                watch.windows.insert(notice.event, Window { ends_at: now + WINDOW, pending: 0, last: notice.clone() });
                out.push(notice);
            }
            Some(window) => {
                window.pending += 1;
                window.last = notice;
            }
        }
    }

    /// An event came to the activity log of the account at `path`.
    pub fn activity(&mut self, list: &AccountList, path: &OwnedObjectPath, event: &Event, now: Instant) -> Vec<Notice> {
        let mut out = Vec::new();
        if let Some(record) = list.record(path.as_str()) {
            if let Some(notice) = of_event(event, record.account.service) {
                self.post(list, record, notice, now, &mut out);
            }
        }
        out
    }

    /// The user asked to sign `path` out: its sign-out is no news.
    pub fn sign_out_asked(&mut self, list: &AccountList, path: &OwnedObjectPath) {
        if let Some(record) = list.record(path.as_str()) {
            self.watch(record).sign_out_asked = true;
        }
    }

    /// Looks at what changed in every account: its cloud turned full, asked to wait, or the
    /// account was signed out.
    pub fn observe(&mut self, list: &AccountList, now: Instant) -> Vec<Notice> {
        let mut out = Vec::new();
        self.accounts.retain(|path, _| list.record(path.as_str()).is_some());
        for record in list.records() {
            let watch = self.watch(record);
            // The account's state: a sign-out that is news is said after a moment.
            let previous = std::mem::replace(&mut watch.state, record.account.state.clone());
            if record.account.state == SIGNED_OUT && previous == SIGNED_IN {
                if std::mem::take(&mut watch.sign_out_asked) {
                    watch.sign_out_due = None;
                } else {
                    watch.sign_out_due = Some(now + SIGN_OUT_DELAY);
                }
            }
            // The folder: its first answer sets what is known.
            if !record.sync_available {
                watch.full = None;
                watch.wait_refusal.clear();
                continue;
            }
            let full = record.queue.quota_full;
            let refused = record.transfers.retry_after_refusal.clone();
            let Some(was_full) = watch.full.replace(full) else {
                watch.wait_refusal = refused;
                continue;
            };
            let was_refused = std::mem::replace(&mut watch.wait_refusal, refused.clone());
            let service = record.account.service;
            let cloud = service.name();
            // The cloud turned full: said once for the account, never per file.
            if !was_full && full {
                let notice = Notice::new(
                    "uploadFailed",
                    "cantUpload",
                    &format!("{cloud} is full"),
                    format!(
                        "Nothing more is uploaded until there is space in {}. Free up space there, then choose Sync Now in K1Drive.",
                        space_place(service)
                    ),
                    "",
                );
                self.post(list, record, notice, now, &mut out);
            }
            // The cloud asked to wait, and a program was refused a file meanwhile: said once for
            // the wait, with the first file refused.
            if was_refused.is_empty() && !refused.is_empty() {
                let name = file_name(&refused);
                let minutes = record.transfers.retry_after.div_ceil(60);
                let text = match minutes {
                    0 => format!("{cloud} asked this device to wait. {name} opens after that."),
                    1 => format!("{cloud} asked this device to wait about 1 minute. {name} opens after that."),
                    minutes => format!("{cloud} asked this device to wait about {minutes} minutes. {name} opens after that."),
                };
                let notice = Notice::new("throttled", "status", &format!("{cloud} asked to wait"), text, "");
                self.post(list, record, notice, now, &mut out);
            }
        }
        out
    }

    /// The summaries and sign-outs due at `now`.
    pub fn due(&mut self, list: &AccountList, now: Instant) -> Vec<Notice> {
        let mut out = Vec::new();
        for record in list.records() {
            let watch = self.watch(record);
            let cloud = record.account.service.name();
            flush(watch, record.account.service, now, &mut out);
            if watch.sign_out_due.is_some_and(|due| now >= due) {
                watch.sign_out_due = None;
                if record.account.state == SIGNED_OUT {
                    let notice = Notice::new(
                        "signedOut",
                        "status",
                        &format!("Signed out of {cloud}"),
                        format!("Sign in again to keep your {cloud} folder up to date."),
                        "",
                    );
                    self.post(list, record, notice, now, &mut out);
                }
            }
        }
        out
    }
}

/// Sends the summaries whose 10 seconds are over, and forgets the kinds that had nothing more;
/// `service` is the account's.
fn flush(watch: &mut AccountWatch, service: CloudService, now: Instant, out: &mut Vec<Notice>) {
    watch.windows.retain(|_, window| {
        if window.ends_at > now {
            return true;
        }
        if window.pending == 0 {
            return false;
        }
        out.push(summary(window, service));
        window.pending = 0;
        window.ends_at = now + WINDOW;
        true
    });
}

#[cfg(test)]
mod tests;
