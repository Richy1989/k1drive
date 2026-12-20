//! What Issues shows of the account chosen: [`data`] and its lists. Removed From Shared Folders;
//! Can't Upload, by what can be done about each reason; Kept Both Versions; Can't Be Shown in the
//! Folder.

use k1drive_dbus::rows::KeptBackReason;
use k1drive_reason::{Group, Reason};
use k1drive_text::CloudService;
use slint::{ModelRc, VecModel};

use crate::account_record::AccountRecord;
use crate::status_view::upload_reason_text;
use crate::{data_size, folder_text, time_text, ConflictRow, FileRow, IssuesData, PerFileRow, ReasonRow, RemovedRow};

/// How many entries of Can't Be Shown in the Folder are listed; the rest are counted.
pub const SKIPPED_SHOWN: usize = 200;

/// "and 3 more", or nothing.
fn more(total: usize, shown: usize) -> String {
    if total > shown {
        format!("and {} more", total - shown)
    } else {
        String::new()
    }
}

/// What Can't Be Shown in the Folder says first, of what an account of `service` has that the
/// folder cannot show.
fn skipped_intro(service: CloudService) -> &'static str {
    match service {
        CloudService::OneDrive => {
            "These are in your OneDrive but can't be shown in the folder: names too long for Linux, the Personal Vault, \
             shortcuts to shared files and to SharePoint libraries… What is inside such a folder is covered by the folder's own \
             entry."
        }
        CloudService::GoogleDrive => {
            "These are in your Google Drive but can't be shown in the folder: names too long for Linux, Google items with no page \
             to open… What is inside such a folder is covered by the folder's own entry."
        }
        CloudService::Nextcloud => {
            "These are in your Nextcloud but can't be shown in the folder: names too long for Linux, two names that differ only \
             in upper and lower case… What is inside such a folder is covered by the folder's own entry."
        }
    }
}

/// Issues' texts.
pub fn data(record: Option<&AccountRecord>) -> IssuesData {
    let Some(record) = record else { return IssuesData { nothing: true, ..IssuesData::default() } };
    IssuesData {
        skipped_intro: skipped_intro(record.account.service).into(),
        sync_error: record.sync_error.as_str().into(),
        nothing: record.queue.removals_to_confirm.is_empty() && !cant_upload(Some(record)) && record.conflict_count == 0 && record.folder.skipped_count == 0 && list_unreadable_shared_folders(Some(record)).is_empty(),
        conflicts_more: more(record.conflicts_total, record.conflicts.len()).into(),
        skipped_more: more(record.skipped.len(), SKIPPED_SHOWN).into(),
    }
}

/// The folders shared with the account that cannot sync, each by its full path, with what keeps
/// it from it and what to do.
pub fn list_unreadable_shared_folders(record: Option<&AccountRecord>) -> Vec<FileRow> {
    let Some(record) = record else { return Vec::new() };
    let service = record.account.service;
    record
        .folder
        .shared_folders
        .iter()
        .filter_map(|folder| {
            let why = k1drive_text::shared_folders::state_text(&folder.state, k1drive_text::Client::Desktop, service)?;
            Some(FileRow { path: folder.path.as_str().into(), why: why.into() })
        })
        .collect()
}

/// What was removed here in folders shared with the account and waits for the person's answer:
/// a row for each folder, with the first of its items.
pub fn list_removals_to_confirm(record: Option<&AccountRecord>) -> Vec<RemovedRow> {
    let Some(record) = record else { return Vec::new() };
    let files = record.not_uploaded.files.get(Reason::RemovalNotConfirmed.key());
    record
        .queue
        .removals_to_confirm
        .iter()
        .map(|removals| {
            let inside = format!("{}/", removals.path);
            let mut items: Vec<String> =
                files.map(|files| files.items.iter().filter_map(|item| item.path.strip_prefix(&inside)).map(str::to_owned).collect()).unwrap_or_default();
            let left = more(removals.count as usize, items.len());
            if !items.is_empty() && !left.is_empty() {
                items.push(left);
            }
            let (count, are) = if removals.count == 1 { ("1 item".to_owned(), "is") } else { (format!("{} items", removals.count), "are") };
            RemovedRow {
                path: removals.path.as_str().into(),
                name: folder_text::name(&removals.path).into(),
                text: format!("{count} removed here {are} still in {}", record.owners_drive(&removals.path)).into(),
                items: items.join("\n").into(),
            }
        })
        .collect()
}

/// Whether a reason is listed under Can't Upload: not one that goes up by itself, nor the
/// removals of shared folders, which have a list of their own.
fn is_under_cant_upload(row: &KeptBackReason) -> bool {
    Group::parse(&row.group) != Some(Group::Waiting) && Reason::parse(&row.reason) != Reason::RemovalNotConfirmed
}

/// Whether anything is listed under Can't Upload.
pub fn cant_upload(record: Option<&AccountRecord>) -> bool {
    record.is_some_and(|record| record.not_uploaded.summary.iter().any(is_under_cant_upload))
}

/// The reasons one action fixes, each a line with its buttons.
pub fn one_action(record: Option<&AccountRecord>) -> Vec<ReasonRow> {
    let Some(record) = record else { return Vec::new() };
    record
        .not_uploaded
        .summary
        .iter()
        .filter(|row| Group::parse(&row.group) == Some(Group::OneAction) && is_under_cant_upload(row))
        .map(|row| {
            let why = upload_reason_text(&row.reason, record.account.service);
            let reason = Reason::parse(&row.reason);
            ReasonRow {
                text: if row.count == 1 { format!("1 change: {why}") } else { format!("{} changes: {why}", row.count) }.into(),
                size: if row.bytes > 0 { data_size::text(row.bytes) } else { String::new() }.into(),
                space: matches!(reason, Reason::Quota | Reason::WaitingForSpace | Reason::TooBig(_)),
                forbidden: reason == Reason::Forbidden,
            }
        })
        .collect()
}

/// The reasons whose files each need something: their files listed once a reason is opened.
pub fn per_file(record: Option<&AccountRecord>) -> Vec<PerFileRow> {
    let Some(record) = record else { return Vec::new() };
    let not_uploaded = &record.not_uploaded;
    not_uploaded
        .summary
        .iter()
        .filter(|row| Group::parse(&row.group) == Some(Group::PerFile))
        .map(|row| {
            let open = not_uploaded.shown.contains(&row.reason);
            let files = not_uploaded.files.get(&row.reason).filter(|_| open);
            let rows: Vec<FileRow> = files
                .map(|files| {
                    files
                        .items
                        .iter()
                        .map(|item| FileRow {
                            path: item.path.as_str().into(),
                            // The service's own words for a refused one.
                            why: if item.reason != row.reason {
                                upload_reason_text(&item.reason, record.account.service)
                            } else {
                                "Show in folder".to_owned()
                            }
                            .into(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let total = files.map_or(0, |files| files.total as usize);
            let why = upload_reason_text(&row.reason, record.account.service);
            PerFileRow {
                reason: row.reason.as_str().into(),
                text: if row.count == 1 { format!("1 file: {why}") } else { format!("{} files: {why}", row.count) }.into(),
                open,
                more: more(total, rows.len()).into(),
                files: ModelRc::new(VecModel::from(rows)),
            }
        })
        .collect()
}

/// The files whose both versions were kept.
pub fn conflicts(record: Option<&AccountRecord>, now: i64) -> Vec<ConflictRow> {
    let Some(record) = record else { return Vec::new() };
    record
        .conflicts
        .iter()
        .map(|row| ConflictRow {
            name: folder_text::name(&row.original).into(),
            folder: format!("In {}", folder_text::parent(&row.original)).into(),
            copy: format!(
                "Changed here and in {name}: {name}'s version keeps the name, yours is {}",
                folder_text::name(&row.kept),
                name = record.account.service.name()
            )
            .into(),
            kept: format!("Kept {}", time_text::text(row.at, now)).into(),
            original_path: row.original.as_str().into(),
            copy_path: row.kept.as_str().into(),
        })
        .collect()
}

/// What OneDrive has that the folder can't show, the first [`SKIPPED_SHOWN`] of it.
pub fn skipped(record: Option<&AccountRecord>) -> Vec<FileRow> {
    let Some(record) = record else { return Vec::new() };
    record
        .skipped
        .iter()
        .take(SKIPPED_SHOWN)
        .map(|row| FileRow { path: row.path.as_str().into(), why: row.why.as_str().into() })
        .collect()
}

/// One count per thing that changes what Can't Upload lists: a full OneDrive and the files too
/// big for it change reasons, not the pending count.
pub fn counts(record: &AccountRecord) -> [u64; 5] {
    let queue = &record.queue;
    [
        u64::from(queue.pending_count),
        u64::from(queue.blocked_count),
        u64::from(queue.quota_full),
        u64::from(queue.space_waiting_count),
        u64::from(queue.too_big_count),
    ]
}

/// The number on Issues in the sidebar: both versions kept, and the changes that need the user:
/// those that can't upload, and the removals that wait for an answer.
pub fn badge(record: Option<&AccountRecord>) -> i32 {
    record.map_or(0, |record| (record.conflict_count + record.queue.blocked_count) as i32)
}

#[cfg(test)]
mod tests;
