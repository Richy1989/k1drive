use std::path::Path;

use crate::cloud_service::CloudService;
use crate::account_folder::SyncService;
use crate::account_folder::SyncError;
use crate::status::activity;
use crate::upload_queue;

impl SyncService {
    /// `Skipped()`: every item not in the folder whose own folder is, as a
    /// full path and a reason.
    ///
    /// The store is the folder's as last published (`View::parts`), read on its reading
    /// connection: a Forget waits, with a bound, until every clone of the store is let go
    /// of before it removes the files, this read's among them. Empty for an account with
    /// no folder and for a folder that keeps no open store.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn skipped(&self) -> Result<Vec<(String, String, String, String)>, SyncError> {
        let Some(record) = self.record() else { return Ok(Vec::new()) };
        let Some(parts) = self.view().parts else { return Ok(Vec::new()) };
        // The answers of the last plan, taken before the read; none with no plan published yet.
        let answers = parts.published_plan.list_answers();
        let folder = record.root.path;
        let not_shown = parts
            .store
            .read_items(move |items| upload_queue::read_items_not_shown(items, &answers, &folder))
            .await
            .map_err(|e| SyncError::Store(e.to_string()))?;
        Ok(not_shown.into_iter().map(|row| (row.path, row.reason, row.waits, row.here)).collect())
    }

    /// `ActivityLog.Recent(limit)`: the newest `limit` events, newest first.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn recent_activity(&self, limit: u32) -> Result<Vec<activity::Event>, SyncError> {
        let report = self.report.clone();
        crate::task_start::blocking(move || report.activity.recent(limit as usize))
            .await
            .map_err(|e| SyncError::Io(format!("the activity task failed: {e}")))?
            .map_err(|e| SyncError::Store(e.to_string()))
    }

    /// `Conflicts.List()`: (time, original, the kept copy), newest first; one whose
    /// kept copy is gone is dropped on the way.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn conflicts(&self) -> Result<Vec<k1drive_tree::ConflictRow>, SyncError> {
        let report = self.report.clone();
        crate::task_start::blocking(move || report.activity.conflicts())
            .await
            .map_err(|e| SyncError::Io(format!("the conflicts task failed: {e}")))?
            .map_err(|e| SyncError::Store(e.to_string()))
    }

    /// `Conflicts.Dismiss(kept_path)`: the conflict comes off the list, and
    /// the file stays where it is. A path that names no conflict is refused
    /// with that path in the refusal.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn dismiss_conflict(&self, kept_copy: &str) -> Result<(), SyncError> {
        let (report, path) = (self.report.clone(), kept_copy.to_owned());
        let removed = crate::task_start::blocking(move || report.activity.dismiss(&path))
            .await
            .map_err(|e| SyncError::Io(format!("the conflicts task failed: {e}")))?
            .map_err(|e| SyncError::Store(e.to_string()))?;
        if removed {
            Ok(())
        } else {
            Err(SyncError::NoConflict(kept_copy.to_owned()))
        }
    }

    /// `Files.WebUrl`: the address of the page the cloud's web interface has for the file or folder
    /// at `path`. The folder's mount says which item the path is — nothing is opened, so nothing is
    /// downloaded — and the cloud is asked for that item: one GET, with the drive client's own
    /// retries. Nothing is changed, here or in the cloud, and nothing is remembered.
    ///
    /// Refused `NotInCloud` for an item with no id (not uploaded yet),
    /// `NotSignedIn` with no drive or no token, `Unreachable` when the cloud
    /// does not answer.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn web_url(&self, path: &Path) -> Result<String, SyncError> {
        // Never opened: an open through the mount would download the file.
        let status = match self.require_mount()?.files_interface().find_path_status(path).await {
            Ok(status) => status,
            Err(crate::mount::FilesRefusal::NotInCloud) => return Err(SyncError::NotInCloud(path.display().to_string())),
            Err(refused) => return Err(refused.into()),
        };
        let drive = self.drive().ok_or(SyncError::NotSignedIn)?;
        page_of(drive.read_web_page(&status.cloud_item.item_id).await, &path.display().to_string(), self.service())
    }

    /// `Files.WebUrl` of the account's folder itself: the address of the page of the drive's
    /// root (`CloudDrive::read_root_web_page`), as [`web_url`](Self::web_url).
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn root_web_url(&self) -> Result<String, SyncError> {
        let reg = self.require_record()?;
        let drive = self.drive().ok_or(SyncError::NotSignedIn)?;
        page_of(drive.read_root_web_page().await, &reg.root.path.display().to_string(), self.service())
    }

    /// The item's state, as the mount answers `user.k1drive.state` — a
    /// folder's by what is below it —, or `not-managed` for anything that
    /// has none: what the cloud has not yet, and a path outside the root
    /// altogether.
    ///
    /// # A query never opens the file
    ///
    /// The state is read with `lgetxattr` on the path, which the folder's mount
    /// answers: opening the file instead would start its download, and
    /// `ItemState` on a FIFO inside the folder parked the D-Bus dispatch task
    /// forever.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn item_state(&self, path: &Path) -> String {
        const NOT_MANAGED: &str = "not-managed";
        let Some(reg) = self.record() else {
            return NOT_MANAGED.into();
        };
        let path = path.to_path_buf();
        // `canonicalize` and `getxattr` are blocking syscalls
        // and do not belong on the zbus dispatch task.
        crate::task_start::blocking(move || {
            let Ok(canonical) = std::fs::canonicalize(&path) else {
                return NOT_MANAGED.to_owned();
            };
            if !canonical.starts_with(&reg.root.path) {
                return NOT_MANAGED.to_owned();
            }
            match state_of_path(&canonical) {
                Some(state) => state.as_str().to_owned(),
                None => NOT_MANAGED.to_owned(),
            }
        })
        .await
        .unwrap_or_else(|_| NOT_MANAGED.to_owned())
    }
}

/// The page's address out of the answer of `service` about the item shown as `shown`.
fn page_of(answer: Result<Option<url::Url>, k1drive_cloud::CloudError>, shown: &str, service: CloudService) -> Result<String, SyncError> {
    match answer {
        Ok(page) => page.map(String::from).ok_or_else(|| SyncError::Io(format!("{} gave no address for the page of {shown}", service.name()))),
        Err(error) => Err(refuse_page(error, shown, service)),
    }
}

/// What the question of the page of the item shown as `shown` is refused with, when
/// `service` answered `error`.
fn refuse_page(error: k1drive_cloud::CloudError, shown: &str, service: CloudService) -> SyncError {
    use k1drive_cloud::CloudError;
    let name = service.name();
    match error {
        CloudError::SignedOut => SyncError::NotSignedIn,
        CloudError::Transient(why) => SyncError::Unreachable(why),
        CloudError::NotFound => SyncError::Io(format!("{shown} is not in {name} any more")),
        other => SyncError::Io(format!("asking {name} for the page of {shown}: {other}")),
    }
}

/// One item's state read by name, with no open at all.
/// `xattr::get` is `lgetxattr`: it does not follow a final symlink, and the
/// path it is given has already been canonicalized.
fn state_of_path(path: &Path) -> Option<k1drive_fs::placeholder::State> {
    let raw = xattr::get(path, k1drive_fs::placeholder::XATTR_STATE).ok()??;
    String::from_utf8_lossy(&raw).parse().ok()
}
