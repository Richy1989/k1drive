//! What Status shows of the account chosen: [`data`] and its lists, from the account's record,
//! the clock and what is open on the page.

use k1drive_dbus::overall::Reason;
use k1drive_dbus::rows::Event;
use k1drive_reason::Group;
use k1drive_text::{shared_folders, Client, CloudService};
use slint::SharedString;

use crate::account_connection::UnsentPurpose;
use crate::account_list::AccountList;
use crate::account_record::AccountRecord;
use crate::account_status::{icon, plural, AccountStatus, Action};
use crate::speed_history::{Series, SpeedHistory};
use crate::{data_size, folder_text, skip_reason, time_text, CardData, HistoryRow, SharedRow, StatusData};

/// What Status is drawn from.
pub struct StatusInput<'a> {
    pub list: &'a AccountList,
    pub record: Option<&'a AccountRecord>,
    /// Unix seconds now.
    pub now: i64,
    pub home: &'a str,
    pub history_shown: bool,
    pub search: &'a str,
}

/// The account shown answers, and so does its service.
pub fn available(list: &AccountList, record: Option<&AccountRecord>) -> bool {
    list.service_available && record.is_some_and(AccountRecord::available)
}

/// It has a folder.
pub fn has_folder(list: &AccountList, record: Option<&AccountRecord>) -> bool {
    available(list, record) && record.is_some_and(|record| !record.folder.path.is_empty())
}

/// Its folder's syncing stopped on an error (moved, deleted, its disk gone).
pub fn stopped(list: &AccountList, record: Option<&AccountRecord>) -> bool {
    has_folder(list, record) && record.is_some_and(|record| record.folder.overall_reason == Some(Reason::Stopped))
}

/// Its folder syncs: what it holds, moves and did shows.
pub fn working(list: &AccountList, record: Option<&AccountRecord>) -> bool {
    has_folder(list, record) && !stopped(list, record)
}

/// What waits for a queue to go: "about 12 min".
pub fn time_left_text(seconds: u32) -> String {
    let minutes = seconds.div_ceil(60);
    if seconds < 60 {
        return format!("about {seconds} s");
    }
    if minutes < 60 {
        return format!("about {minutes} min");
    }
    if seconds < 86_400 {
        return if minutes % 60 == 0 {
            format!("about {} h", minutes / 60)
        } else {
            format!("about {} h {} min", minutes / 60, minutes % 60)
        };
    }
    let hours = seconds.div_ceil(3_600);
    if hours % 24 == 0 {
        format!("about {} d", hours / 24)
    } else {
        format!("about {} d {} h", hours / 24, hours % 24)
    }
}

/// Why a change is not uploaded, in the window's words and those of the account's `service`.
pub fn upload_reason_text(reason: &str, service: CloudService) -> String {
    k1drive_text::reasons::text(reason, Client::Desktop, service, &data_size::text)
}

/// What one way's card says.
struct Way<'a> {
    speed: u64,
    active: u32,
    files_text: String,
    left_count: u32,
    left_bytes: u64,
    time_left: u32,
    done_bytes: u64,
    left_text: &'a dyn Fn(u64) -> String,
    speed_series: Series,
    files_series: Series,
}

fn card(way: Way<'_>, history: &SpeedHistory) -> CardData {
    let idle = way.active == 0 && way.speed == 0;
    let mut left = vec![(way.left_text)(u64::from(way.left_count))];
    if way.left_bytes > 0 {
        left.push(data_size::text(way.left_bytes));
    }
    if way.time_left > 0 {
        left.push(time_left_text(way.time_left));
    }
    CardData {
        speed_text: if idle { "no transfers".into() } else { format!("{}/s", data_size::text(way.speed)).into() },
        idle,
        done_line: format!("{} · {} done", way.files_text, data_size::text(way.done_bytes)).into(),
        left_line: left.join(" · ").into(),
        speed_line: history.line(way.speed_series).into(),
        speed_area: history.area(way.speed_series).into(),
        files_line: history.line(way.files_series).into(),
        speed_peak: format!("{}/s", data_size::with_decimals(history.peak(way.speed_series) as u64, 0)).into(),
        speed_zero: format!("{}/s", data_size::with_decimals(0, 0)).into(),
        files_peak: format!("{}", history.peak(way.files_series).round() as u64).into(),
    }
}

/// Status, as it is drawn now.
pub fn data(input: &StatusInput<'_>) -> StatusData {
    let list = input.list;
    let available = available(list, input.record);
    let has_folder = has_folder(list, input.record);
    let stopped = stopped(list, input.record);
    let working = working(list, input.record);
    let mut data = StatusData {
        available,
        has_folder,
        stopped,
        working,
        daemon_error: if list.service_available { list.last_error.as_str().into() } else { SharedString::default() },
        icon: "cloud_off".into(),
        ..StatusData::default()
    };
    let Some(record) = input.record else { return data };
    let folder = &record.folder;
    let transfers = &record.transfers;
    let status = AccountStatus::of(record, input.now);
    data.running = working && !folder.paused;
    data.paused = working && folder.paused;
    if available {
        data.sync_error = record.sync_error.as_str().into();
        data.account_error = record.account_error.as_str().into();
    }

    data.icon = icon(status.state).into();
    data.headline = status.headline.as_str().into();
    data.detail = status.detail.as_str().into();
    data.trouble_line = status.trouble_line.as_str().into();
    if working {
        data.scan_line = status.scan_line.as_str().into();
        data.issues_line = status.issues_line.as_str().into();
    }
    data.action = match status.action {
        Action::CancelSignIn => "cancel-sign-in",
        Action::SignIn => "sign-in",
        Action::ChooseFolder => "choose-folder",
        Action::SyncAnyway => "sync-anyway",
        _ => "",
    }
    .into();
    data.copy_link_enabled = !record.sign_in_url.is_empty();

    let folder_text = folder_text::text(&folder.path, input.home);
    data.stopped_trouble = folder.trouble.as_str().into();
    data.stopped_folder_line = format!(
        "K1Drive forgets {folder_text} and leaves whatever is there as it is. Your OneDrive shows up in the empty folder you choose, \
         and files download again when you open them."
    )
    .into();
    let unsent = record.unsent.get(&UnsentPurpose::StoppedFolder).copied().unwrap_or(0);
    if unsent > 0 {
        data.stopped_unsent_line = plural(
            unsent,
            "1 change made here is not uploaded yet: it stays in the old folder only, as a plain file.",
            "%1 changes made here are not uploaded yet: they stay in the old folder only, as plain files.",
        )
        .into();
    }
    data.folder_tooltip = format!("Open {folder_text}").into();

    let total = record.account.quota_total;
    let part = |bytes: u64| if total > 0 { (bytes as f64 / total as f64).clamp(0.0, 1.0) as f32 } else { 0.0 };
    data.has_total = total > 0;
    data.used_part = part(record.account.quota_used.max(folder.local_bytes));
    data.local_part = part(folder.local_bytes);
    let local = data_size::text(folder.local_bytes);
    data.local_line = if folder.pinned_count > 0 {
        let pinned = data_size::text(folder.pinned_bytes);
        if folder.pinned_count == 1 {
            format!("{local} on this device · 1 item always kept ({pinned})")
        } else {
            format!("{local} on this device · {} items always kept ({pinned})", folder.pinned_count)
        }
    } else {
        format!("{local} on this device")
    }
    .into();
    let used = data_size::text(record.account.quota_used);
    data.quota_line = if total > 0 {
        format!("{used} used in {} of {}", record.account.service.name(), data_size::text(total))
    } else if record.account.quota_state == crate::account_summary::UNLIMITED {
        format!("{used} used, with no storage limit")
    } else {
        String::new()
    }
    .into();
    data.freeing_up = record.freeing_up;
    data.pinned = folder.pinned_count > 0;
    data.free_up_result = record.free_up_result.as_str().into();

    let history = &record.history;
    data.down = card(
        Way {
            speed: transfers.download_speed,
            active: transfers.active_downloads,
            files_text: plural(u64::from(transfers.active_downloads), "1 file downloading", "%1 files downloading"),
            left_count: transfers.download_left_count,
            left_bytes: transfers.download_left_bytes,
            time_left: transfers.download_time_left,
            done_bytes: transfers.download_done_bytes,
            left_text: &|count| plural(count, "1 file left", "%1 files left"),
            speed_series: Series::DownloadSpeed,
            files_series: Series::ActiveDownloads,
        },
        history,
    );
    data.up = card(
        Way {
            speed: transfers.upload_speed,
            active: transfers.active_uploads,
            files_text: plural(u64::from(transfers.active_uploads), "1 file uploading", "%1 files uploading"),
            left_count: transfers.upload_left_count,
            left_bytes: transfers.upload_left_bytes,
            time_left: transfers.upload_time_left,
            done_bytes: transfers.upload_done_bytes,
            left_text: &|count| plural(count, "1 change left", "%1 changes left"),
            speed_series: Series::UploadSpeed,
            files_series: Series::ActiveUploads,
        },
        history,
    );
    data.thumbnails_line =
        plural(u64::from(transfers.thumbnail_downloads), "1 thumbnail downloading", "%1 thumbnails downloading").into();
    let pool = format!(
        "Pool: {} of {} · large files: {} ({} of {} streams)",
        transfers.pool_in_use, transfers.pool_size, transfers.large_files, transfers.large_streams, transfers.large_stream_limit
    );
    data.pool_line = if transfers.retry_after > 0 {
        format!("{pool} — {} asked to wait {} s", record.account.service.name(), transfers.retry_after)
    } else {
        pool
    }
    .into();

    data.history_shown = input.history_shown && working;
    data.history_any = !record.activity.is_empty();
    data.search_text = input.search.into();
    data.history_count = if input.history_shown {
        String::new()
    } else if record.activity.is_empty() {
        "Nothing yet".to_owned()
    } else {
        plural(record.activity.len() as u64, "1 event", "%1 events")
    }
    .into();
    if data.history_any && !record.activity.iter().any(|event| matches(event, input.search)) {
        data.nothing_found = format!("Nothing matches “{}”", input.search).into();
    }
    data
}

/// The folders shared with the account, as Status lists them: each by its name, whose it is and
/// the access ("Can edit", "Can view"), and the line of what keeps it from syncing.
pub fn shared_rows(record: Option<&AccountRecord>) -> Vec<SharedRow> {
    let Some(record) = record else { return Vec::new() };
    let service = record.account.service;
    record
        .folder
        .shared_folders
        .iter()
        .map(|folder| {
            let name = std::path::Path::new(&folder.path).file_name().map_or_else(|| folder.path.clone(), |name| name.to_string_lossy().into_owned());
            let whose = match folder.owner.as_str() {
                "" => "Shared with you".to_owned(),
                owner => format!("Shared by {owner}"),
            };
            let description = match shared_folders::access_text(&folder.access) {
                Some(access) => format!("{whose} · {access}"),
                None => whose,
            };
            let line = shared_folders::state_text(&folder.state, Client::Desktop, service).unwrap_or_default();
            SharedRow { name: name.into(), description: description.into(), line: line.into() }
        })
        .collect()
}

/// Why changes wait and go up by themselves, one line a reason; what can't upload is on Issues.
pub fn waiting_lines(record: Option<&AccountRecord>) -> Vec<SharedString> {
    let Some(record) = record else { return Vec::new() };
    record
        .not_uploaded
        .summary
        .iter()
        .filter(|row| Group::parse(&row.group) == Some(Group::Waiting))
        .map(|row| {
            let why = upload_reason_text(&row.reason, record.account.service);
            if row.count == 1 { format!("1 waits: {why}") } else { format!("{} wait: {why}", row.count) }.into()
        })
        .collect()
}

/// An event's path holds the search, in any case.
fn matches(event: &Event, search: &str) -> bool {
    search.is_empty() || event.path.to_lowercase().contains(&search.to_lowercase())
}

/// What happened, in words; `service` is the account's.
pub fn what(kind: &str, service: CloudService) -> String {
    let name = service.name();
    match kind {
        "downloaded" => "Downloaded".to_owned(),
        "freed" => "Freed up".to_owned(),
        "added" => format!("Added in {name}"),
        "updated" => format!("Updated from {name}"),
        "removed" => format!("Removed in {name}"),
        "moved" => format!("Moved in {name}"),
        "first-sync-began" => "First sync started".to_owned(),
        "first-sync-ended" => "First sync finished".to_owned(),
        "not-removed-here" => "Cannot be removed here".to_owned(),
        "name-taken-in-onedrive" => format!("Name taken in {name}"),
        "conflict" => "Changed on both sides: both versions kept".to_owned(),
        "uploaded" => "Uploaded".to_owned(),
        "cloud-moved" => format!("Moved in {name} too"),
        "cloud-deleted" => bin_text(service).to_owned(),
        "upload-failed" => "Could not be uploaded".to_owned(),
        "restored" => "Restored".to_owned(),
        "not-uploaded" => "Not uploaded".to_owned(),
        "failed" => "Could not be downloaded".to_owned(),
        other => other.to_owned(),
    }
}

/// Where a file deleted here went in the cloud of `service`.
fn bin_text(service: CloudService) -> &'static str {
    match service {
        CloudService::OneDrive => "Moved to OneDrive's recycle bin",
        CloudService::GoogleDrive => "Moved to Google Drive's trash",
    }
}

/// What more there is to say of an event, in the words of the account's `service`.
pub fn detail_text(event: &Event, service: CloudService) -> String {
    let name = service.name();
    match event.kind.as_str() {
        "cloud-moved" if !event.detail.is_empty() => format!("was {}", event.detail),
        "not-removed-here" => format!("It holds items that can't be shown in the folder. Remove it in {name}."),
        "name-taken-in-onedrive" => format!(
            "{name} has an item of this name that can't be shown in the folder. {} Rename it in {name} to use the name.",
            skip_reason::text(&event.detail)
        ),
        "upload-failed" => upload_reason_text(&event.detail, service),
        "failed" => k1drive_text::download_failures::text(&event.detail, service),
        _ => event.detail.clone(),
    }
}

/// The Fluent icon of an event.
pub fn event_icon(kind: &str) -> &'static str {
    match kind {
        "conflict" => "document_copy",
        "failed" | "upload-failed" | "not-removed-here" | "name-taken-in-onedrive" => "warning",
        "uploaded" | "cloud-moved" => "arrow_upload",
        "cloud-deleted" | "not-uploaded" | "removed" => "delete",
        "restored" => "arrow_undo",
        "freed" => "broom",
        "first-sync-began" => "arrow_sync",
        "first-sync-ended" => "checkmark",
        _ => "arrow_download",
    }
}

/// History's rows that the search keeps, newest first; none while it is folded.
pub fn history_rows(record: Option<&AccountRecord>, shown: bool, search: &str, now: i64) -> Vec<HistoryRow> {
    let Some(record) = record.filter(|_| shown) else { return Vec::new() };
    record
        .activity
        .iter()
        .filter(|event| matches(event, search))
        .map(|event| {
            let detail = detail_text(event, record.account.service);
            let when = time_text::text(event.at, now);
            let what = what(&event.kind, record.account.service);
            HistoryRow {
                name: folder_text::name(&event.path).into(),
                path: event.path.as_str().into(),
                icon: event_icon(&event.kind).into(),
                description: if detail.is_empty() { format!("{what} · {when}") } else { format!("{what}: {detail} · {when}") }.into(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
