//! Test support for `account_folder/`: a [`Wiring`] of fakes, so that a test reaches a state of the
//! folder through public calls and what it was made with, never through a field of
//! [`SyncService`].
//!
//! - the account: [`Account`], over a state the test changes;
//! - `config.toml`: a temporary one ([`make_account_section`]), or the test's own;
//! - the clock: [`ManualClock`], moved by hand.
//!
//! The cloud itself is wiremock, or the fake OneDrive (`crate::fake_onedrive`), behind the drive a
//! test gives [`Builder::cloud`].
//!
//! A part of the folder is tested without the rest of it over a `FolderFixture`: a
//! `config.toml`, an account, a clock and a published folder of the test's own, and the one
//! part made over them.
//!
//! Built for the crate's tests and, with the `fault-injection` feature, for the VM suite.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};

use tokio::sync::watch;

use super::registry::Registry;
use super::account_section::AccountSection;
use super::wiring::{Cloud, SyncPaths, Wiring};
#[cfg(test)]
use super::folder_lifecycle::folder::PublishedFolder;
#[cfg(test)]
use super::sync_settings::SyncSettings;
#[cfg(test)]
use super::{FileCalls, FolderActivity, FolderLifecycle, UnsyncedItems};
use super::SyncService;
use crate::account::quota::Quota;
use crate::account::state::{AccountSnapshot, SignInState, StateHandle};
use crate::account::FolderAccount;
use crate::conditions::running::Clock;
use crate::config::ConfigStore;
use crate::cloud_service::DriveConnection;

/// The downloads that never ended in a folder served through FUSE: each one's size on disk
/// and its checkpoint (`ItemFilesInterface::list_unfinished_downloads`); none for a folder
/// that is not mounted.
///
/// The VM suite asks for them (`fuse-service staged`): after a file was read whole it
/// checks that the list is empty (`mounted_folder.sh`), and the service group prints it
/// after a download that was cut off (`guest.sh`). The list is of the files the mount's
/// download states keep — a running download's file that is not whole, and the file kept
/// of a failed one —, each with its size on disk and the checkpoint written on it.
pub async fn staged(service: &SyncService) -> Vec<(u64, Option<u64>)> {
    let Some(mount) = service.folder_lifecycle().published_folder().mount() else { return Vec::new() };
    let unfinished = mount.files_interface().list_unfinished_downloads().await.unwrap_or_default();
    unfinished.into_iter().map(|(_, bytes_on_disk, checkpoint)| (bytes_on_disk, checkpoint)).collect()
}

/// A clock that stands still until the test moves it. Whoever sleeps by it wakes when it
/// has been moved far enough, however the sleep and the move fall in time.
pub(crate) struct ManualClock {
    now: watch::Sender<i64>,
}

impl ManualClock {
    /// A clock that reads `start` (unix seconds).
    #[cfg(test)]
    pub fn at(start: i64) -> Arc<Self> {
        Arc::new(Self { now: watch::Sender::new(start) })
    }

    /// Moves the clock ahead by `seconds`, and wakes whoever waited for less.
    #[cfg(test)]
    pub(crate) fn advance(&self, seconds: i64) {
        self.now.send_modify(|now| *now += seconds);
    }
}

impl Clock for ManualClock {
    fn now(&self) -> i64 {
        *self.now.borrow()
    }

    fn sleep_until(&self, at: i64) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let mut now = self.now.subscribe();
        Box::pin(async move {
            while *now.borrow_and_update() < at {
                if now.changed().await.is_err() {
                    // The clock is gone: nothing moves it any more.
                    std::future::pending::<()>().await;
                }
            }
        })
    }
}

/// An account as its folder sees it: a state the test changes ([`state`](Self::state)),
/// and a quota kept in that state. What the folder tells it goes nowhere.
pub(crate) struct Account {
    state: StateHandle,
    span: tracing::Span,
}

impl Account {
    /// An account whose state is `state`, labelled `label` in `config.toml`.
    pub(crate) fn over(state: StateHandle, label: &str) -> Arc<Self> {
        Arc::new(Self { state, span: k1drive_logging::account_span(label) })
    }

    /// A signed-in, read-only account labelled `label`.
    pub(crate) fn signed_in(label: &str) -> Arc<Self> {
        Self::over(StateHandle::new(AccountSnapshot { state: SignInState::SignedIn, ..AccountSnapshot::default() }), label)
    }

    /// The account's state: a test signs it in or out, or changes its mode, here.
    #[cfg(test)]
    pub(crate) fn state(&self) -> &StateHandle {
        &self.state
    }
}

impl FolderAccount for Account {
    fn snapshot(&self) -> AccountSnapshot {
        self.state.get()
    }

    fn tell_unsent_count(&self, _unsent: u64) {}

    fn changes(&self) -> watch::Receiver<AccountSnapshot> {
        self.state.subscribe()
    }

    fn quota(&self) -> Quota {
        Quota::new(self.state.clone(), None)
    }

    fn recheck_mode(&self) {}

    fn drive_seen(&self, _drive: &str) {}

    fn span(&self) -> tracing::Span {
        self.span.clone()
    }
}

/// The section of the one account of the `config.toml` at `file` (added when there is none),
/// in a store opened from the file, as each start opens it. A file that cannot be read makes
/// a store that refuses every write, as the daemon's does.
pub fn make_account_section(file: &Path) -> AccountSection {
    assert_eq!(file.file_name().and_then(|n| n.to_str()), Some("config.toml"));
    let paths = crate::config::Paths::in_dir(file.parent().unwrap());
    let store = ConfigStore::open(&paths);
    let (account, service) = match store.snapshot().accounts.first() {
        Some(account) => (account.id.clone(), account.service),
        None => (
            store.add_account("Personal").map(|a| a.id).unwrap_or_else(|_| crate::config::AccountId::new("0123456789ab")),
            crate::cloud_service::CloudService::OneDrive,
        ),
    };
    let record = paths.account(&account).map(|paths| paths.folder_record).expect("an account id");
    AccountSection::new(Arc::new(store), account, service, record)
}

/// A folder's `config.toml`, account, clock, report and published folder made for a test, and the
/// one part `P` made over them ([`with`](Self::with)), or the lifecycle
/// ([`with_folder_lifecycle`](Self::with_folder_lifecycle)). The test publishes the folder it wants
/// the part to read, and resets it to [`PublishedFolder::default`] at its end, letting go of what
/// it held where a thread may be joined.
#[cfg(test)]
pub(in crate::account_folder) struct FolderFixture<P> {
    pub(in crate::account_folder) part: P,
    pub(in crate::account_folder) account_section: AccountSection,
    /// The account the folder is of: signed in, read-only, as the test changes it.
    pub(in crate::account_folder) account: Arc<Account>,
    pub(in crate::account_folder) clock: Arc<ManualClock>,
    pub(in crate::account_folder) state: crate::status::snapshot::SyncStateHandle,
    pub(in crate::account_folder) pool: Arc<k1drive_cloud::transfer_pool::TransferPool>,
    pub(in crate::account_folder) report: crate::status::report::Report,
    pub(in crate::account_folder) published_folder: watch::Sender<PublishedFolder>,
    pub(in crate::account_folder) span: tracing::Span,
    /// The directory of the `config.toml`, kept as long as the fixture.
    _config: tempfile::TempDir,
}

#[cfg(test)]
impl FolderFixture<()> {
    /// A fixture with no part yet: a `config.toml` with one account in a temporary directory,
    /// that account signed in, a clock at `staged_folder::START`, a report over the fixture's
    /// state, and no folder published.
    pub(in crate::account_folder) fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temporary directory for config.toml");
        let account_section = make_account_section(&dir.path().join("config.toml"));
        let state = crate::status::snapshot::SyncStateHandle::new(crate::status::snapshot::SyncSnapshot { service: account_section.service(), ..Default::default() });
        Self {
            part: (),
            span: k1drive_logging::account_span("Personal"),
            account_section,
            account: Account::signed_in("Personal"),
            clock: ManualClock::at(super::folder_lifecycle::staged_folder::START),
            report: crate::status::report::Report::new(state.clone()),
            state,
            pool: k1drive_cloud::transfer_pool::TransferPool::new(k1drive_cloud::transfer_pool::DEFAULT_CEILING),
            published_folder: watch::Sender::new(PublishedFolder::default()),
            _config: dir,
        }
    }

    /// The fixture with the part `make` makes over it.
    pub(in crate::account_folder) fn with<P>(self, make: impl FnOnce(&Self) -> P) -> FolderFixture<P> {
        let part = make(&self);
        let Self { part: (), account_section, account, clock, state, pool, report, published_folder, span, _config } = self;
        FolderFixture { part, account_section, account, clock, state, pool, report, published_folder, span, _config }
    }

    /// The fixture with the folder's lifecycle over it, made as `SyncService::new` makes it:
    /// a registry of its own, the fixture's account, the account's real sync settings, no
    /// Baloo; its folder shows `cloud` (none: no folder can be registered, every start is
    /// refused before anything is opened), and the desktop is told on `desktop_bus`.
    pub(in crate::account_folder) fn with_folder_lifecycle(mut self, cloud: Option<Cloud>, desktop_bus: Option<zbus::Connection>) -> FolderFixture<Arc<FolderLifecycle>> {
        // The account's pool, as `SyncService::new` takes it: the connection's, which its drives report into.
        if let Some(cloud) = &cloud {
            self.pool = Arc::clone(cloud.connection.pool());
        }
        self.with(|base| {
            let mut wiring = Wiring { cloud, ..Wiring::new(Registry::new(), Arc::clone(&base.account) as Arc<dyn FolderAccount>, base.account_section.clone()) };
            wiring.desktop_bus = desktop_bus;
            wiring.clock = Arc::clone(&base.clock) as Arc<dyn Clock>;
            let reachability = match &wiring.cloud {
                Some(cloud) => Arc::clone(cloud.connection.reachability()),
                None => k1drive_cloud::reachability::Reachability::new(),
            };
            let drives = wiring.cloud.as_ref().map(|cloud| crate::cloud_drives::CloudDrives::of_connection(&cloud.connection));
            let sync_settings = SyncSettings::new(base.span.clone(), base.account_section.clone(), base.state.clone(), Arc::clone(&base.pool), base.published_folder.subscribe(), Arc::clone(&wiring.clock));
            FolderLifecycle::new(super::folder_lifecycle::FolderLifecycleInput {
                span: base.span.clone(),
                wiring,
                state: base.state.clone(),
                report: base.report.clone(),
                sync_settings,
                pool: Arc::clone(&base.pool),
                drives,
                reachability,
                published_folder: base.published_folder.clone(),
                restore_requests: Arc::new(crate::sync_parts::restore_requests::RestoreRequests::new()),
            })
        })
    }
}

/// `RootState` as `state` publishes it ([`published_state`](crate::status::snapshot::published_state)).
#[cfg(test)]
pub(crate) fn read_root_state(state: &crate::status::snapshot::SyncStateHandle) -> String {
    crate::status::snapshot::published_state(&state.get()).to_owned()
}

/// `LastError` as `state` publishes it ([`published_error`](crate::status::snapshot::published_error)).
#[cfg(test)]
pub(crate) fn read_last_error(state: &crate::status::snapshot::SyncStateHandle) -> String {
    crate::status::snapshot::published_error(&state.get())
}

/// The account's sync settings over a [`FolderFixture`].
#[cfg(test)]
pub(in crate::account_folder) fn make_sync_settings() -> FolderFixture<Arc<SyncSettings>> {
    FolderFixture::new().with(|base| {
        let clock = Arc::clone(&base.clock) as Arc<dyn Clock>;
        SyncSettings::new(base.span.clone(), base.account_section.clone(), base.state.clone(), Arc::clone(&base.pool), base.published_folder.subscribe(), clock)
    })
}

/// The calls on the account's files over a [`FolderFixture`], with the cloud at `drive`; with
/// none, every call that asks the cloud is refused `NotSignedIn`.
#[cfg(test)]
pub(in crate::account_folder) fn make_file_calls(drive: Option<k1drive_onedrive::drive::DriveClient>) -> FolderFixture<FileCalls> {
    FolderFixture::new().with(|base| {
        FileCalls::new(super::file_calls::FileCallsInput {
            span: base.span.clone(),
            account_section: base.account_section.clone(),
            drives: drive.map(|drive| crate::cloud_drives::CloudDrives::of_connection(&DriveConnection::new(drive))),
            report: base.report.clone(),
            state: base.state.clone(),
            restore_requests: Arc::new(crate::sync_parts::restore_requests::RestoreRequests::new()),
            clock: Arc::clone(&base.clock) as Arc<dyn Clock>,
            published_folder: base.published_folder.subscribe(),
        })
    })
}

/// The folder's unsynced items over a [`FolderFixture`], with the tree store's file at
/// `tree_db`.
#[cfg(test)]
pub(in crate::account_folder) fn make_unsynced_items(tree_db: Option<std::path::PathBuf>) -> FolderFixture<UnsyncedItems> {
    FolderFixture::new().with(|base| {
        UnsyncedItems::new(base.span.clone(), base.account_section.clone(), tree_db, Arc::clone(&base.clock) as Arc<dyn Clock>, base.published_folder.subscribe())
    })
}

/// The folder's activity over a [`FolderFixture`].
#[cfg(test)]
pub(in crate::account_folder) fn make_folder_activity() -> FolderFixture<FolderActivity> {
    FolderFixture::new().with(|base| FolderActivity::new(base.span.clone(), base.account_section.clone(), base.report.clone()))
}

/// Every service made here that still lives, with the directory of the `config.toml` made
/// for it, kept as long as the service.
static MADE: Mutex<Vec<(Weak<SyncService>, Option<tempfile::TempDir>)>> = Mutex::new(Vec::new());

/// A [`Wiring`] of fakes, part by part; what is not said is: a registry of the service's
/// own, a signed-in read-only account, a `config.toml` in a temporary directory
/// of its own, no drive (no folder can be registered), no Baloo, no bus to tell the desktop on,
/// and the system's clock. The tests of one part make it over a [`FolderFixture`] instead.
#[derive(Default)]
pub struct Builder {
    account: Option<StateHandle>,
    account_section: Option<AccountSection>,
    cloud: Option<Cloud>,
    clock: Option<Arc<ManualClock>>,
}

/// Starts a [`Builder`].
pub fn wiring() -> Builder {
    Builder::default()
}

impl Builder {

    /// The account's state is `state`, which the test keeps and changes.
    pub fn account(mut self, state: StateHandle) -> Self {
        self.account = Some(state);
        self
    }

    /// The service records its folder in this section: a restart is another service on the
    /// same.
    pub fn account_section(mut self, section: AccountSection) -> Self {
        self.account_section = Some(section);
        self
    }

    /// A folder registered while signed in shows the drive of `connection`.
    pub fn cloud(mut self, connection: DriveConnection, paths: SyncPaths) -> Self {
        self.cloud = Some(Cloud { connection, paths });
        self
    }

    /// The account's pause is kept by `clock`.
    #[cfg(test)]
    pub(crate) fn clock(mut self, clock: &Arc<ManualClock>) -> Self {
        self.clock = Some(Arc::clone(clock));
        self
    }

    /// The service, made with all of it and added to its registry, as the account manager
    /// adds the daemon's.
    pub fn build(self) -> Arc<SyncService> {
        let registry = Registry::new();
        let (account_section, config) = match self.account_section {
            Some(section) => (section, None),
            None => {
                let dir = tempfile::tempdir().expect("a temporary directory for config.toml");
                (make_account_section(&dir.path().join("config.toml")), Some(dir))
            }
        };
        // The account's span, from its section of `config.toml`, as the daemon's.
        let label = account_section.store().account(account_section.account_id()).map(|account| account.label).unwrap_or_default();
        let account = match self.account {
            Some(state) => Account::over(state, &label),
            None => Account::signed_in(&label),
        };
        let mut wiring = Wiring { cloud: self.cloud, ..Wiring::new(Arc::clone(&registry), account as Arc<dyn FolderAccount>, account_section) };
        if let Some(clock) = &self.clock {
            wiring.clock = Arc::clone(clock) as Arc<dyn Clock>;
        }
        let service = SyncService::new(wiring);
        registry.add(&service);
        let mut made = MADE.lock().unwrap();
        made.retain(|(service, _)| service.strong_count() > 0);
        made.push((Arc::downgrade(&service), config));
        service
    }
}
