//! One account's objects on the bus: the calls the window makes to them ([`AccountCall`]), made
//! on the tokio side, and what comes back from them ([`AccountEvent`]): the answers, the
//! properties and the events of its activity log.
//!
//! Every call is made on [`Connections`]: the limited connection, or the unlimited one for the
//! calls the daemon answers only once the work is done (`Register`, `Unregister`,
//! `FreeUpSpace`, `FreeUp`, `Pin` and `Unpin` of an item, `SetIgnorePatterns`).

use k1drive_dbus::accounts::{AccountProxy, ActivityLogProxy, ConflictsProxy, FilesProxy, FolderProxy, UploadQueueProxy};
use k1drive_dbus::{error_text, RefusalValues};
use k1drive_dbus::rows::{Conflict, Event, Freed, FreedSpace, KeptBackFiles, KeptBackReason, NotInFolder, SpaceBreakdown};
use zbus::proxy::CacheProperties;
use zbus::OwnedObjectPath;

use crate::app_registration::AppRegistration;
use crate::daemon_connection::Connections;
use crate::item_menu::MenuOffers;
use crate::ring_chart::{smallest_share, RINGS};
use crate::transfer_jobs::TransferEnd;
use crate::properties::Properties;

/// The interfaces of an account's folder whose properties the window reads, in the order
/// `GetAll` asks them.
pub const SYNC_INTERFACES: [&str; 5] = [
    k1drive_dbus::FOLDER_INTERFACE_NAME,
    k1drive_dbus::TRANSFERS_INTERFACE_NAME,
    k1drive_dbus::UPLOAD_QUEUE_INTERFACE_NAME,
    k1drive_dbus::CONFLICTS_INTERFACE_NAME,
    k1drive_dbus::LOCAL_SCAN_INTERFACE_NAME,
];

/// How many events of the activity log are read: History's rows.
pub const ACTIVITY_ROWS: u32 = 200;

/// How many files of one reason Issues lists.
pub const PER_FILE_CAP: u32 = 20;

/// What the count of changes not uploaded was read for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnsentPurpose {
    /// The question before Disconnect or Use Another Folder.
    Prompt,
    /// The card of a folder whose syncing stopped.
    StoppedFolder,
}

/// The person's answer for what was removed here in a shared folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovalsAnswer {
    /// Deleted in the owner's drive too, for everyone the folder is shared with.
    Delete,
    /// Shown here again.
    Restore,
}

/// A call to one account's objects.
#[derive(Debug, Clone, PartialEq)]
pub enum AccountCall {
    /// `GetAll` of `Account`; `then_mode_call` is the mode switch that asked for it.
    FetchAccount { then_mode_call: Option<u64> },
    /// `GetAll` of each of [`SYNC_INTERFACES`], as round `round`.
    FetchSync { round: u64 },
    SetLabel(String),
    BeginSignIn,
    CancelSignIn,
    SignOut,
    RefreshInfo,
    /// `SetMode`, as the switch numbered `call`.
    SetMode { mode: String, force: bool, call: u64 },
    /// `SetAppRegistration`, as the change numbered `call`.
    SetAppRegistration { client_id: String, tenant: String, call: u64 },
    /// `SetAppRegistrationWithSecret` with the client ID and the secret of `registration`, as the
    /// change numbered `call`.
    SetAppRegistrationWithSecret { registration: AppRegistration, call: u64 },
    /// `BeginAllFilesConsent`, as the consent numbered `call`.
    BeginAllFilesConsent { call: u64 },
    Register(String),
    /// `Unregister`; then `Register` of `register`, the folder in its place.
    Unregister { register: String },
    Refresh,
    Skipped,
    Pause(u32),
    Resume,
    SyncAnyway,
    SetThumbnails(bool),
    SetFreeSpaceReserve(u64),
    SetIgnorePatterns(Vec<String>),
    UnsentCount(UnsentPurpose),
    Recent,
    Conflicts,
    Dismiss(String),
    FreeUpSpace,
    NotUploadedSummary,
    NotUploadedFiles(String),
    /// `DeleteRemoved` or `RestoreRemoved` of the shared folder at this path.
    AnswerRemovals { shared_folder: String, answer: RemovalsAnswer },
    /// `Files.WebUrl` of the folder, to open it.
    WebUrl(String),
    /// `Files.Unpin` of the folder.
    UnpinAll(String),
    /// `Files.SpaceBreakdown` of a directory of the folder, for the Space page.
    /// `read` is the page's number of the reading.
    SpaceBreakdown { read: u64, path: String },
    /// `Files.FreeUp` of the item at this path.
    FreeUp(String),
    /// `Files.Menu` of one item, for the Space page's context menu: `number` is the menu's.
    ItemMenu { number: u64, path: String },
    /// `Files.Pin` of one item, or `Files.Unpin`.
    SetAlwaysKeep { path: String, keep: bool },
}

/// A refused call: the D-Bus error's name, its message, and the values a client words its
/// own sentence from (`docs/design/desktop.md` §2.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallError {
    pub name: String,
    pub message: String,
    pub values: RefusalValues,
}

impl CallError {
    pub fn of(error: &zbus::Error) -> Self {
        Self {
            name: k1drive_dbus::error_name(error).map(|name| name.to_string()).unwrap_or_default(),
            message: error_text(error),
            values: RefusalValues::from_error(error),
        }
    }
}

/// What came from one account's objects.
#[derive(Debug, Clone, PartialEq)]
pub enum AccountEvent {
    AccountFetched { then_mode_call: Option<u64>, properties: Result<Properties, String> },
    /// The answers of one round of `GetAll`: each interface's properties, or `None` where it
    /// failed.
    SyncFetched { round: u64, interfaces: Vec<(String, Option<Properties>)> },
    /// One `PropertiesChanged`.
    Changed { interface: String, properties: Properties, invalidated: bool },
    ActivityAdded(Event),
    /// `Transfers.DownloadEnded` or `UploadEnded`.
    TransferEnded(TransferEnd),
    /// `SetLabel`, `CancelSignIn`, `SignOut`, `RefreshInfo` answered.
    AccountCallDone(Result<(), String>),
    SignInUrl(Result<String, String>),
    ModeSet { call: u64, mode: String, answer: Result<String, CallError> },
    /// `SetAppRegistration` answered: the page of its sign-in, empty for the registration the
    /// account has already.
    AppRegistrationSet { call: u64, answer: Result<String, String> },
    /// `BeginAllFilesConsent` answered: the page of its sign-in, empty where none is needed.
    AllFilesConsentBegun { call: u64, answer: Result<String, String> },
    /// A call of the folder answered whose answer only says whether it failed.
    SyncCallDone(Result<(), String>),
    /// `Unregister` answered; `register` is the folder to register next.
    Unregistered { register: String, answer: Result<(), String> },
    /// `Register` of `folder` answered: the window decides what it says of it
    /// (`folder_choice::answer`).
    FolderRegistered { folder: String, answer: Result<(), CallError> },
    Skipped(Result<Vec<NotInFolder>, String>),
    /// `UploadQueue.UnsentCount` answered for `purpose`; `None` when it could not be read.
    UnsentCount(UnsentPurpose, Option<u64>),
    Recent(Result<Vec<Event>, String>),
    Conflicts(Result<Vec<Conflict>, String>),
    Dismissed(Result<(), String>),
    FreedUp(Result<FreedSpace, String>),
    NotUploadedSummary(Result<Vec<KeptBackReason>, String>),
    NotUploadedFiles(String, Result<KeptBackFiles, String>),
    WebUrl(Result<String, String>),
    /// `Files.SpaceBreakdown` answered the reading of this number.
    SpaceRead { read: u64, answer: Result<SpaceBreakdown, String> },
    /// `Files.FreeUp` answered for the item at `path`.
    ItemFreedUp { path: String, answer: Result<Freed, String> },
    /// `Files.Menu` answered for the menu of this number.
    ItemMenuRead { number: u64, answer: Result<MenuOffers, String> },
    /// `Files.Pin` (`keep`) or `Files.Unpin` answered for the item at `path`.
    AlwaysKeepSet { path: String, keep: bool, answer: Result<(), String> },
}

fn text<T>(answer: zbus::Result<T>) -> Result<T, String> {
    answer.map_err(|error| error_text(&error))
}

async fn account(connection: &zbus::Connection, path: &OwnedObjectPath) -> zbus::Result<AccountProxy<'static>> {
    AccountProxy::builder(connection).path(path.clone()).cache_properties(CacheProperties::No).build().await
}

async fn folder(connection: &zbus::Connection, path: &OwnedObjectPath) -> zbus::Result<FolderProxy<'static>> {
    FolderProxy::builder(connection).path(path.clone()).cache_properties(CacheProperties::No).build().await
}

async fn queue(connection: &zbus::Connection, path: &OwnedObjectPath) -> zbus::Result<UploadQueueProxy<'static>> {
    UploadQueueProxy::builder(connection).path(path.clone()).cache_properties(CacheProperties::No).build().await
}

async fn conflicts(connection: &zbus::Connection, path: &OwnedObjectPath) -> zbus::Result<ConflictsProxy<'static>> {
    ConflictsProxy::builder(connection).path(path.clone()).cache_properties(CacheProperties::No).build().await
}

async fn activity(connection: &zbus::Connection, path: &OwnedObjectPath) -> zbus::Result<ActivityLogProxy<'static>> {
    ActivityLogProxy::builder(connection).path(path.clone()).cache_properties(CacheProperties::No).build().await
}

async fn files(connection: &zbus::Connection) -> zbus::Result<FilesProxy<'static>> {
    FilesProxy::builder(connection).cache_properties(CacheProperties::No).build().await
}

/// `GetAll` of `interface` on `path`.
pub async fn get_all(connection: &zbus::Connection, path: &OwnedObjectPath, interface: &str) -> zbus::Result<Properties> {
    let properties = zbus::fdo::PropertiesProxy::builder(connection)
        .destination(k1drive_dbus::SERVICE_NAME)
        .path(path.clone())
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let interface = zbus::names::InterfaceName::try_from(interface.to_owned()).map_err(zbus::Error::from)?;
    Ok(properties.get_all(interface).await?)
}

impl AccountCall {
    /// Makes the call on the account at `path`; what it answered.
    pub async fn run(self, connections: &Connections, path: &OwnedObjectPath) -> AccountEvent {
        let limited = &connections.limited;
        let unlimited = &connections.unlimited;
        match self {
            Self::FetchAccount { then_mode_call } => AccountEvent::AccountFetched {
                then_mode_call,
                properties: text(get_all(limited, path, k1drive_dbus::ACCOUNT_INTERFACE_NAME).await),
            },
            Self::FetchSync { round } => {
                let answers = futures_util::future::join_all(SYNC_INTERFACES.iter().map(|interface| get_all(limited, path, interface))).await;
                let interfaces = SYNC_INTERFACES
                    .iter()
                    .zip(answers)
                    .map(|(interface, answer)| ((*interface).to_owned(), answer.ok()))
                    .collect();
                AccountEvent::SyncFetched { round, interfaces }
            }
            Self::SetLabel(label) => AccountEvent::AccountCallDone(text(async { account(limited, path).await?.set_label(&label).await }.await)),
            Self::BeginSignIn => AccountEvent::SignInUrl(text(async { account(limited, path).await?.begin_sign_in().await }.await)),
            Self::CancelSignIn => AccountEvent::AccountCallDone(text(async { account(limited, path).await?.cancel_sign_in().await }.await)),
            Self::SignOut => AccountEvent::AccountCallDone(text(async { account(limited, path).await?.sign_out().await }.await)),
            Self::RefreshInfo => AccountEvent::AccountCallDone(text(async { account(limited, path).await?.refresh_info().await }.await)),
            Self::SetMode { mode, force, call } => {
                let answer = async { account(limited, path).await?.set_mode(&mode, force).await }.await;
                AccountEvent::ModeSet { call, mode, answer: answer.map_err(|error| CallError::of(&error)) }
            }
            Self::SetAppRegistration { client_id, tenant, call } => AccountEvent::AppRegistrationSet {
                call,
                answer: text(async { account(limited, path).await?.set_app_registration(&client_id, &tenant).await }.await),
            },
            Self::SetAppRegistrationWithSecret { registration, call } => AccountEvent::AppRegistrationSet {
                call,
                answer: text(
                    async { account(limited, path).await?.set_app_registration_with_secret(&registration.client_id, &registration.secret).await }.await,
                ),
            },
            Self::BeginAllFilesConsent { call } => AccountEvent::AllFilesConsentBegun {
                call,
                answer: text(async { account(limited, path).await?.begin_all_files_consent().await }.await),
            },
            Self::Register(folder_path) => {
                let answer = async { folder(unlimited, path).await?.register(&folder_path).await }.await;
                AccountEvent::FolderRegistered { folder: folder_path, answer: answer.map_err(|error| CallError::of(&error)) }
            }
            Self::Unregister { register } => {
                let answer = text(async { folder(unlimited, path).await?.unregister().await }.await);
                AccountEvent::Unregistered { register, answer }
            }
            Self::Refresh => AccountEvent::SyncCallDone(text(async { folder(limited, path).await?.refresh().await }.await)),
            Self::Skipped => AccountEvent::Skipped(text(async { folder(limited, path).await?.skipped().await }.await)),
            Self::Pause(seconds) => AccountEvent::SyncCallDone(text(async { folder(limited, path).await?.pause(seconds).await }.await)),
            Self::Resume => AccountEvent::SyncCallDone(text(async { folder(limited, path).await?.resume().await }.await)),
            Self::SyncAnyway => AccountEvent::SyncCallDone(text(async { folder(limited, path).await?.sync_anyway().await }.await)),
            Self::SetThumbnails(on) => {
                AccountEvent::SyncCallDone(text(async { folder(limited, path).await?.set_thumbnails(on).await }.await))
            }
            Self::SetFreeSpaceReserve(gigabytes) => {
                AccountEvent::SyncCallDone(text(async { folder(limited, path).await?.set_free_space_reserve(gigabytes).await }.await))
            }
            Self::SetIgnorePatterns(patterns) => {
                let patterns: Vec<&str> = patterns.iter().map(String::as_str).collect();
                AccountEvent::SyncCallDone(text(async { folder(unlimited, path).await?.set_ignore_patterns(&patterns).await }.await))
            }
            Self::UnsentCount(purpose) => {
                let count = async { queue(limited, path).await?.unsent_count().await }.await;
                AccountEvent::UnsentCount(purpose, count.ok())
            }
            Self::Recent => AccountEvent::Recent(text(async { activity(limited, path).await?.recent(ACTIVITY_ROWS).await }.await)),
            Self::Conflicts => AccountEvent::Conflicts(text(async { conflicts(limited, path).await?.list().await }.await)),
            Self::Dismiss(copy) => AccountEvent::Dismissed(text(async { conflicts(limited, path).await?.dismiss(&copy).await }.await)),
            Self::FreeUpSpace => AccountEvent::FreedUp(text(async { folder(unlimited, path).await?.free_up_space().await }.await)),
            Self::NotUploadedSummary => {
                AccountEvent::NotUploadedSummary(text(async { queue(limited, path).await?.not_uploaded_summary().await }.await))
            }
            Self::NotUploadedFiles(reason) => {
                let answer = text(async { queue(limited, path).await?.not_uploaded_files(&reason, PER_FILE_CAP).await }.await);
                AccountEvent::NotUploadedFiles(reason, answer)
            }
            Self::AnswerRemovals { shared_folder, answer } => {
                let answered = async {
                    let queue = queue(limited, path).await?;
                    match answer {
                        RemovalsAnswer::Delete => queue.delete_removed(&shared_folder).await,
                        RemovalsAnswer::Restore => queue.restore_removed(&shared_folder).await,
                    }
                };
                AccountEvent::SyncCallDone(text(answered.await.map(|_| ())))
            }
            Self::WebUrl(root) => AccountEvent::WebUrl(text(async { files(limited).await?.web_url(&root).await }.await)),
            Self::UnpinAll(root) => {
                AccountEvent::SyncCallDone(text(async { files(limited).await?.unpin(&[root.as_str()]).await.map(|_| ()) }.await))
            }
            Self::SpaceBreakdown { read, path } => {
                let answer = text(async { files(limited).await?.space_breakdown(&path, RINGS, smallest_share()).await }.await);
                AccountEvent::SpaceRead { read, answer }
            }
            Self::FreeUp(path) => {
                let answer = text(async { files(unlimited).await?.free_up(&[path.as_str()]).await }.await);
                AccountEvent::ItemFreedUp { path, answer }
            }
            Self::ItemMenu { number, path } => {
                let answer = text(async { files(limited).await?.menu(&[path.as_str()]).await }.await);
                AccountEvent::ItemMenuRead { number, answer: answer.map(|answer| MenuOffers::of(&answer)) }
            }
            Self::SetAlwaysKeep { path, keep } => {
                let answer = async {
                    let files = files(unlimited).await?;
                    if keep { files.pin(&[path.as_str()]).await } else { files.unpin(&[path.as_str()]).await }
                };
                AccountEvent::AlwaysKeepSet { keep, answer: text(answer.await).map(|_| ()), path }
            }
        }
    }
}

#[cfg(test)]
mod tests;
