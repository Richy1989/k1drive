//! The per-file calls of `io.github.kartas39.K1Drive.Files` that this account's folder answers
//! ([`FileCalls`]), through its mount: a download now, a free-up, a pin, the menu's share, a
//! file's page and its revisions, what the space below a directory is made of, and
//! `Folder.FreeUpSpace`; and the answers of `UploadQueue` for what was removed in a folder shared
//! with the account.

pub(crate) mod file_revisions;
pub(crate) mod free_up;
pub(crate) mod menu;
pub(crate) mod pins;
mod removal_answers;

use std::path::Path;
use std::sync::Arc;

use k1drive_cloud::CloudDrive;
use tokio::sync::watch;

use super::account_section::AccountSection;
use super::folder_lifecycle::folder::{PublishedFolder, Record};
use super::SyncError;
use crate::cloud_drives::CloudDrives;
use crate::cloud_service::CloudService;
use crate::conditions::running::Clock;
use crate::mount::{FilesRefusal, ItemMount};
use crate::status::report::Report;
use crate::status::snapshot::SyncStateHandle;
use crate::sync_parts::restore_requests::RestoreRequests;

impl From<FilesRefusal> for SyncError {
    fn from(refused: FilesRefusal) -> Self {
        match &refused {
            FilesRefusal::OutsideFolder(path) => SyncError::OutsideRoot(path.display().to_string()),
            FilesRefusal::NotInCloud => SyncError::NotManaged,
            FilesRefusal::Io(why) => SyncError::Io(why.clone()),
            FilesRefusal::ThrottleWait { .. } => SyncError::Throttled(refused.to_string()),
            FilesRefusal::NotSharedFolder(_) => SyncError::InvalidArgs(refused.to_string()),
        }
    }
}

/// The calls a person makes on one file or folder of the account's folder, answered by the
/// folder's mount as last published, and by the cloud for a page or a revision. They change
/// nothing of the folder itself: the mount does what they ask. What they own is the restores
/// of a revision in flight, which the account's switch to read-only waits for.
pub struct FileCalls {
    /// The account's span (`FolderAccount::span`): every method runs in it.
    span: tracing::Span,
    account_section: AccountSection,
    /// The folder's drives: a file is asked of the drive of its binding; `None` when the
    /// daemon was given none (no folder is registered then).
    drives: Option<CloudDrives>,
    report: Report,
    state: SyncStateHandle,
    /// The restores of a revision whose request is in flight, for the account's life, so
    /// that neither a take-down of the folder's mount nor a new registration loses one. Only
    /// a restore begins one; the switch to read-only reads the same count.
    restore_requests: Arc<RestoreRequests>,
    clock: Arc<dyn Clock>,
    published_folder: watch::Receiver<PublishedFolder>,
}

/// What [`FileCalls`] is made over: the account's own handles, which its other parts share.
pub(in crate::account_folder) struct FileCallsInput {
    pub(in crate::account_folder) span: tracing::Span,
    pub(in crate::account_folder) account_section: AccountSection,
    pub(in crate::account_folder) drives: Option<CloudDrives>,
    pub(in crate::account_folder) report: Report,
    pub(in crate::account_folder) state: SyncStateHandle,
    pub(in crate::account_folder) restore_requests: Arc<RestoreRequests>,
    pub(in crate::account_folder) clock: Arc<dyn Clock>,
    pub(in crate::account_folder) published_folder: watch::Receiver<PublishedFolder>,
}

impl FileCalls {
    /// The calls of the account `input` names, over the folder its receiver publishes.
    pub(in crate::account_folder) fn new(input: FileCallsInput) -> Self {
        let FileCallsInput { span, account_section, drives, report, state, restore_requests, clock, published_folder } = input;
        Self { span, account_section, drives, report, state, restore_requests, clock, published_folder }
    }

    /// The folder as last published.
    fn read_published_folder(&self) -> PublishedFolder {
        self.published_folder.borrow().clone()
    }

    /// The folder this account's calls act on; refused `NoRoot` with none.
    fn require_record(&self) -> Result<Record, SyncError> {
        self.published_folder.borrow().require_record()
    }

    /// The folder's mount, for a call that needs it (`PublishedFolder::require_mount`).
    fn require_mount(&self) -> Result<Arc<ItemMount>, SyncError> {
        self.published_folder.borrow().require_mount(self.account_section.service())
    }

    /// Downloads the file at `path` now, and waits for it: the download any read of the file
    /// through the mount would start, asked for by name. A file that is downloaded already is
    /// left as it is.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn hydrate_now(&self, path: &Path) -> Result<(), SyncError> {
        Ok(self.require_mount()?.files_interface().download(path).await?)
    }

    /// `Files.SpaceBreakdown`: what the space below the directory at `path` is made of, down to
    /// `levels` levels, as the folder's mount reads it from the rows; nothing is opened.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn break_down_space(&self, path: &Path, levels: u32, smallest_share: f64) -> Result<k1drive_tree::SpaceBreakdown, SyncError> {
        Ok(self.require_mount()?.files_interface().break_down_space(path, levels, smallest_share).await?)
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
            Err(FilesRefusal::NotInCloud) => return Err(SyncError::NotInCloud(path.display().to_string())),
            Err(refused) => return Err(refused.into()),
        };
        let drive = self.drive_of(&status.cloud_item)?;
        page_of(drive.read_web_page(&status.cloud_item.item_id).await, &path.display().to_string(), self.account_section.service())
    }

    /// `Files.WebUrl` of the account's folder itself: the address of the page of the drive's
    /// root (`CloudDrive::read_root_web_page`), as [`web_url`](Self::web_url).
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn root_web_url(&self) -> Result<String, SyncError> {
        let record = self.require_record()?;
        let drive = self.drives.as_ref().ok_or(SyncError::NotSignedIn)?.own();
        page_of(drive.read_root_web_page().await, &record.root.path.display().to_string(), self.account_section.service())
    }

    /// The drive a request about the file `reference` names goes to; `NotSignedIn` with no
    /// drive.
    fn drive_of(&self, reference: &k1drive_cloud::CloudItemReference) -> Result<Arc<dyn CloudDrive>, SyncError> {
        Ok(self.drives.as_ref().ok_or(SyncError::NotSignedIn)?.of(&reference.drive_id))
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
        let Some(record) = self.read_published_folder().record else {
            return NOT_MANAGED.into();
        };
        let path = path.to_path_buf();
        // `canonicalize` and `getxattr` are blocking syscalls
        // and do not belong on the zbus dispatch task.
        crate::task_start::blocking(move || {
            let Ok(canonical) = std::fs::canonicalize(&path) else {
                return NOT_MANAGED.to_owned();
            };
            if !canonical.starts_with(&record.root.path) {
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
