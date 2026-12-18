use std::os::unix::fs::DirBuilderExt;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use k1drive_dbus::account_path;
use tokio::task::JoinHandle;
use zbus::zvariant::{ObjectPath, OwnedObjectPath};
use zbus::Connection;
use crate::cloud_service::ServiceEndpoints;
use k1drive_proxy::http_client::HttpClient;
use k1drive_proxy::proxy_resolver::ProxyResolver;
use k1drive_proxy::system_proxy::ProxyEnvironment;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::account::{AccountError, AccountService, Siblings};
use sign_in::SignIns;
use crate::config::{AccountConfig, AccountId, AccountPaths, ConfigError, ConfigStore, ConfigTrouble, OnBattery, Paths};
use crate::account::secret::{AccountSecrets, Missing, SecretStores};
use crate::desktop::baloo::Baloo;
use crate::account_folder::file_calls::menu::{self, Menu};
use crate::account_folder::registry::Registry;
use crate::conditions::running::HoldSettings;
use crate::daemon::build_version::BuildVersion;
use crate::daemon::release_check::{self, NewerRelease};
use crate::account_folder::{AccountSection, Cloud, FolderLifecycle, SyncError, SyncPaths, SyncService, Transfers, Wiring};

/// How every request of the service names it: to the cloud, and to the package site for a new
/// version.
const USER_AGENT: &str = concat!("k1drive/", env!("CARGO_PKG_VERSION"));

/// The drive an account's folder shows, asked once as the account is made
/// ([`Options::drive`]).
pub type DriveOf = Arc<dyn Fn(&AccountService) -> anyhow::Result<Option<crate::cloud_service::DriveConnection>> + Send + Sync>;

/// The account's own drive, in its cloud, through its tokens: what `main` gives.
pub fn own_drive() -> DriveOf {
    Arc::new(|account| Ok(Some(account.connection())))
}

/// No drive: no folder can be registered.
pub fn no_drive() -> DriveOf {
    Arc::new(|_| Ok(None))
}

/// What the daemon's accounts are made with. `main` gives Microsoft, the Secret Service, the
/// real `balooctl6`, the freedesktop thumbnail cache, each account's own drive, the
/// process's proxy variables and the package site; a test gives wiremock, stores in memory
/// (`account::testing::SecretMemoryStore`), [`Baloo::disabled`], no thumbnails, the drive its
/// folders show, or none, no proxy variables, and no check for a newer release.
pub struct Options {
    pub endpoints: ServiceEndpoints,
    /// The Secret Service and the files; `config.toml`'s `secret_store` says which one keeps
    /// the secrets.
    pub secret_stores: SecretStores,
    pub sign_in_timeout: Duration,
    /// Each account's Baloo.
    pub baloo: fn() -> Baloo,
    /// The freedesktop thumbnail cache, shared by every account; `None` fills none.
    pub thumbnails: Option<PathBuf>,
    /// The drive a folder registered while signed in shows ([`own_drive`], [`no_drive`]).
    pub drive: DriveOf,
    /// How the objects get on the bus: `dbus::export::OnBus`, which `main` and every test
    /// give alike.
    pub bus: Arc<dyn Bus>,
    /// What stands for the system's proxy settings where the desktop portal does not answer
    /// (`docs/design/accounts.md` §12).
    pub proxy_environment: ProxyEnvironment,
    /// Where the check for a newer release asks (`docs/design/accounts.md` §13); none asks
    /// nothing.
    pub latest_release: Option<Url>,
}

/// The bus, as the daemon uses it: the manager's own objects and each account's are put on
/// it and taken off it by `dbus/`, which the daemon's own layer cannot name; its
/// `dbus::export::OnBus` is the one implementation outside the tests. What goes over the
/// bus beyond that — every signal — is `dbus/`'s own business.
#[async_trait]
pub trait Bus: Send + Sync {
    /// Puts `io.github.kartas39.K1Drive.Accounts` and `io.github.kartas39.K1Drive.Files` at `/io/github/kartas39/K1Drive/Accounts`,
    /// over `manager`, beside the `ObjectManager` the connection was built with
    /// (`daemon::startup`), and starts announcing what `Accounts` announces by itself.
    async fn serve(&self, connection: &Connection, manager: &Arc<AccountManager>) -> zbus::Result<()>;
    /// Puts an account's `Account` and the interfaces of its folder at `path`; the tasks
    /// that send their signals. One that fails part of the way leaves no task running; what
    /// it put on the bus is taken off by [`unexport`](Self::unexport), `partly`.
    async fn export(&self, connection: &Connection, path: &ObjectPath<'_>, account: Arc<AccountService>, sync: Arc<SyncService>) -> zbus::Result<Vec<JoinHandle<()>>>;
    /// Takes an account's interfaces off the bus, every one whatever the one before
    /// answered. `partly`: some may not be there (an account whose adding failed while putting them),
    /// which is then not worth a warning.
    async fn unexport(&self, connection: &Connection, path: &ObjectPath<'_>, partly: bool) -> zbus::Result<()>;
    /// Says how the sign-in `sign_in` of `Accounts.SignIn` ended: `Accounts.SignInFinished`,
    /// after the change of `Accounts.List` when it made an account (`listed`). `account` is
    /// `/` when the outcome names none.
    async fn sign_in_finished(&self, connection: &Connection, sign_in: u32, outcome: &str, message: &str, account: &ObjectPath<'_>, listed: bool) -> zbus::Result<()>;
}

/// The sources of what `Accounts`' properties say ([`AccountManager::accounts_watch`]),
/// each taken as seen when it is made.
pub struct AccountsWatch {
    accounts: watch::Receiver<Vec<Arc<Account>>>,
    hold: watch::Receiver<HoldSettings>,
    proxy: watch::Receiver<ProxyConfiguration>,
    newer_release: watch::Receiver<Option<NewerRelease>>,
}

impl AccountsWatch {
    /// Returns when any of them changed since it last did: true; false once the manager is
    /// gone.
    pub async fn changed(&mut self) -> bool {
        tokio::select! {
            changed = self.accounts.changed() => changed.is_ok(),
            changed = self.hold.changed() => changed.is_ok(),
            changed = self.proxy.changed() => changed.is_ok(),
            changed = self.newer_release.changed() => changed.is_ok(),
        }
    }
}

/// A path that is in no account's folder ([`AccountManager::route_all`]).
#[derive(Debug)]
pub struct Outside(pub String);

/// One account: its sign-in, its folder, and the tasks that turn their state into
/// `PropertiesChanged`.
pub struct Account {
    pub id: AccountId,
    pub path: OwnedObjectPath,
    pub account: Arc<AccountService>,
    pub sync: Arc<SyncService>,
    paths: AccountPaths,
    signals: Mutex<Vec<JoinHandle<()>>>,
}

/// Why the manager refused.
#[derive(Debug, thiserror::Error)]
pub enum ManagerError {
    /// `InvalidArgs`: a label, a client ID or a tenant the rules refuse.
    #[error("{0}")]
    InvalidArgs(String),
    /// `Failed`: `config.toml` cannot be read or written, or the call is not possible now.
    #[error("{0}")]
    Failed(String),
    #[error("there is no account {0}")]
    NoAccount(String),
    /// What the account's folder refused, under the folder's names (`NoRoot`, …).
    #[error(transparent)]
    Sync(#[from] SyncError),
    /// What `Accounts.SignIn` refuses under a name of `Account.BeginSignIn`'s.
    #[error(transparent)]
    SignIn(#[from] AccountError),
}

impl From<ConfigError> for ManagerError {
    fn from(error: ConfigError) -> Self {
        match error {
            ConfigError::InvalidLabel(_) => ManagerError::InvalidArgs(error.to_string()),
            ConfigError::NoAccount(id) => ManagerError::NoAccount(id.to_string()),
            other => ManagerError::Failed(other.to_string()),
        }
    }
}

/// The accounts, in the order they were added, and what they share: `config.toml`, the
/// registry of their folders, and the identity guard's view of every
/// account.
pub struct AccountManager {
    pub(crate) config: Arc<ConfigStore>,
    paths: Paths,
    options: Options,
    /// The accounts as their folders see each other. It is written only here, by
    /// [`list`](Self::list) and [`unlist`](Self::unlist), with `accounts`.
    registry: Arc<Registry>,
    /// The daemon's connection to the session bus, given to every account's folder.
    desktop_bus: Option<Connection>,
    /// The one client every request of the service goes through, of every account, of a
    /// sign-in and of the check for a new version; through the proxy `config.toml` says,
    /// changed by [`set_proxy`](Self::set_proxy) and
    /// [`set_manual_proxy`](Self::set_manual_proxy) alone, with `proxy_configuration`.
    http: HttpClient,
    /// How the proxy is configured (`Accounts.Proxy`, `ProxyAddress`, `ProxyUserName`).
    proxy_configuration: watch::Sender<ProxyConfiguration>,
    siblings: Arc<Siblings>,
    /// `Accounts.List`'s accounts. It is written only by [`list`](Self::list) and
    /// [`unlist`](Self::unlist), with the registry.
    accounts: watch::Sender<Vec<Arc<Account>>>,
    /// The sign-ins of `Accounts.SignIn`: the one under way belongs to no account, and is
    /// in none of the lists above.
    sign_ins: Mutex<SignIns>,
    /// [`add`](Self::add), `SignIn` and the making of its account, `Remove`,
    /// `SetPauseOnMetered`, `SetOnBattery`, `SetProxy`, `SetManualProxy` and `SetSecretStore`,
    /// and the taking of
    /// the manual proxy's password from the secret store, one at a time.
    changing: tokio::sync::Mutex<()>,
    /// How many switches of the secret store this daemon made: a password read before one is
    /// not taken, though the switches came back to the store it was read from.
    secret_store_switches: std::sync::atomic::AtomicU64,
    /// `Accounts.NewerRelease`: what the check for a newer release found.
    newer_release: watch::Sender<Option<NewerRelease>>,
    /// Cancelled when the manager goes, and the check for a newer release with it.
    release_check: CancellationToken,
    /// What of the secret store `config.toml` names the start waits for, which was not there
    /// (`secret_service_wait`); `None`: nothing.
    secret_store_awaited: watch::Sender<Option<Missing>>,
}

impl AccountManager {
    /// The registry takes the hold's settings from `config` now, before any account is
    /// listed.
    ///
    /// `desktop_bus` is the daemon's connection to the session bus, which every account's
    /// folder tells the desktop's programs on (`Wiring::desktop_bus`), and the desktop portal
    /// is asked for the system's proxy on; with none they are told nothing, and the proxy
    /// variables stand for the system's settings.
    pub fn new(config: Arc<ConfigStore>, paths: Paths, options: Options, registry: Arc<Registry>, desktop_bus: Option<Connection>) -> Arc<Self> {
        let snapshot = config.snapshot();
        registry.set_hold_settings(HoldSettings::of(&snapshot));
        let proxy = ProxyResolver::new(snapshot.proxy(), desktop_bus.clone(), options.proxy_environment.clone());
        let http = HttpClient::new(&proxy, USER_AGENT);
        let proxy_configuration = watch::Sender::new(ProxyConfiguration { setting: snapshot.proxy(), manual: snapshot.kept_manual_proxy() });
        Arc::new(Self {
            config,
            paths,
            options,
            registry,
            desktop_bus,
            http,
            proxy_configuration,
            siblings: Arc::new(Siblings::default()),
            accounts: watch::Sender::new(Vec::new()),
            sign_ins: Mutex::new(SignIns::default()),
            changing: tokio::sync::Mutex::new(()),
            secret_store_switches: std::sync::atomic::AtomicU64::new(0),
            newer_release: watch::Sender::new(None),
            release_check: CancellationToken::new(),
            secret_store_awaited: watch::Sender::new(None),
        })
    }

    pub fn config(&self) -> &Arc<ConfigStore> {
        &self.config
    }

    /// How the objects get on the bus.
    pub(crate) fn bus(&self) -> Arc<dyn Bus> {
        Arc::clone(&self.options.bus)
    }

    /// The accounts as their folders see each other: the same accounts as
    /// [`accounts`](Self::accounts), in the same order.
    pub fn registry(&self) -> &Arc<Registry> {
        &self.registry
    }

    /// Makes `account` one of the daemon's, after every other: in the manager's list and
    /// in the registry, which nothing else writes.
    fn list(&self, account: Arc<Account>) {
        self.accounts.send_modify(|accounts| {
            self.registry.add(&account.sync);
            accounts.push(account);
        });
    }

    /// Takes `account` out of both lists.
    fn unlist(&self, account: &Account) {
        self.accounts.send_modify(|accounts| {
            accounts.retain(|a| a.id != account.id);
            self.registry.remove(&account.id);
        });
    }

    /// Every account, in the order it was added.
    pub fn accounts(&self) -> Vec<Arc<Account>> {
        self.accounts.borrow().clone()
    }

    /// What `Accounts`' properties are read from, followed: each change of it, whoever made
    /// it.
    pub fn accounts_watch(&self) -> AccountsWatch {
        AccountsWatch {
            accounts: self.accounts.subscribe(),
            hold: self.registry.hold_settings_watch(),
            proxy: self.proxy_configuration_watch(),
            newer_release: self.newer_release.subscribe(),
        }
    }

    /// The account at `path`, if one is.
    pub fn account(&self, path: &ObjectPath<'_>) -> Option<Arc<Account>> {
        self.accounts().into_iter().find(|a| a.path.as_str() == path.as_str())
    }

    /// `Accounts.List`.
    pub fn paths(&self) -> Vec<OwnedObjectPath> {
        self.accounts().iter().map(|a| a.path.clone()).collect()
    }

    /// Loads every account `config.toml` holds, in file order (`docs/design/accounts.md` §3.2, step 4):
    /// the session restored from the secret store and the cache — or, while the start waits
    /// for the store ([`await_secret_store`](Self::await_secret_store)), the account waiting
    /// for it — and its folder taken up, down until [`resume_all`](Self::resume_all) brings it up. An account that repeats an earlier one's id, label, drive
    /// or folder is loaded but held back (§4.2); one whose id cannot name an object or a
    /// directory, or repeats an id, is not loaded at all, and `Accounts.LastError` says so.
    pub(crate) async fn load(&self) {
        let config = self.config.snapshot();
        for (entry, held) in config.accounts.iter().zip(config.holds()) {
            let taken = self.accounts().iter().any(|a| a.id == entry.id);
            if taken || account_path(&entry.id).is_none() || self.paths.account(&entry.id).is_none() {
                self.config.note_trouble(ConfigTrouble::AccountNotLoaded { label: entry.label.clone(), hold: held });
                continue;
            }
            match self.build(entry) {
                Ok(account) => {
                    // Listed before its folder is restored: the folder starts on the hold's
                    // settings every account runs on.
                    self.list(Arc::clone(&account));
                    self.restore_or_wait(&account.account).await;
                    // The folder starts in the mode the account does, before it is restored.
                    follow_mode(&account).await;
                    if let Some(why) = &held {
                        account.sync.folder_lifecycle().hold_back(why).await;
                    }
                    account.sync.folder_lifecycle().restore().await;
                }
                Err(e) => self.config.note_trouble(ConfigTrouble::AccountNotBuilt { label: entry.label.clone(), detail: e.to_string() }),
            }
        }
    }

    /// One account's services, wired as the daemon wires them, not yet listed and not yet
    /// on the bus.
    fn build(&self, entry: &AccountConfig) -> anyhow::Result<Arc<Account>> {
        let path = account_path(&entry.id).ok_or_else(|| anyhow::anyhow!("{:?} cannot name an object", entry.id))?;
        let paths = self.paths.account(&entry.id).ok_or_else(|| anyhow::anyhow!("{:?} is not an account id", entry.id))?;
        // Everything in it goes with the account, and is nobody else's.
        if let Err(e) = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&paths.dir) {
            tracing::warn!("cannot create {}: {e}", paths.dir.display());
        }
        let secrets = Arc::new(AccountSecrets::new(self.options.secret_stores.clone(), Arc::clone(&self.config), &entry.id));
        let account = AccountService::new(
            Arc::clone(&self.config),
            &entry.id,
            paths.clone(),
            self.options.endpoints.clone(),
            secrets,
            self.options.sign_in_timeout,
            &self.http,
        );
        self.siblings.add(&account);
        let account_section = AccountSection::new(Arc::clone(&self.config), entry.id.clone(), entry.service, paths.folder_record.clone());
        let config = self.config.snapshot();
        // The folder asks its account for the sign-in, the one quota, the mode
        // worked out again when the folder finds that the account may not write, and tells it
        // of a drive that is not the folder's. A folder registered while signed in shows
        // the cloud only with a drive to show, and a restored one starts syncing as it is
        // brought up.
        let cloud = (self.options.drive)(&account)?.map(|connection| Cloud {
            connection,
            paths: SyncPaths {
                tree_db: paths.tree_db.clone(),
                thumbnails: self.options.thumbnails.clone(),
            },
        });
        let sync = SyncService::new(Wiring {
            cloud,
            baloo: (self.options.baloo)(),
            desktop_bus: self.desktop_bus.clone(),
            transfers: Transfers { ceiling: config.transfer_ceiling(), large: config.transfer_large(), download_after: config.download_after() },
            ..Wiring::new(Arc::clone(&self.registry), Arc::clone(&account) as Arc<dyn crate::account::FolderAccount>, account_section)
        });
        // A switch to read-only asks the folder what waits to be uploaded (`docs/design/writes.md` §2.3).
        let uploads: std::sync::Weak<FolderLifecycle> = Arc::downgrade(sync.folder_lifecycle());
        account.set_uploads(uploads);
        Ok(Arc::new(Account { id: entry.id.clone(), path, account, sync, paths, signals: Mutex::new(Vec::new()) }))
    }

    /// Puts `account`'s objects on the bus.
    pub async fn export(&self, connection: &Connection, account: &Account) -> zbus::Result<()> {
        let path = account.path.as_ref();
        let signals = self.options.bus.export(connection, &path, Arc::clone(&account.account), Arc::clone(&account.sync)).await?;
        crate::panic::lock(&account.signals).extend(signals);
        Ok(())
    }

    /// Takes `account`'s objects off the bus; `partly` when not all of them may be there.
    async fn unexport(&self, connection: &Connection, account: &Account, partly: bool) {
        let path = account.path.as_ref();
        for signals in crate::panic::lock(&account.signals).drain(..) {
            signals.abort();
        }
        if let Err(e) = self.options.bus.unexport(connection, &path, partly).await {
            tracing::warn!("cannot take {path} off the bus: {e}");
        }
    }

    /// A signed-out, read-only account with no folder, after every other, under a label the
    /// caller chose (a development build's `DevTools.AddAccount`, tests),
    /// listed before its objects are put on the bus, and taken off the list again when they
    /// cannot be.
    pub async fn add(&self, label: &str, connection: &Connection) -> Result<Arc<Account>, ManagerError> {
        let _changing = self.changing.lock().await;
        let entry = self.config.add_account(label)?;
        let account = match self.build(&entry) {
            Ok(account) => account,
            Err(e) => {
                if let Err(e) = self.config.remove_account(&entry.id) {
                    tracing::warn!("cannot take the account {:?} out of config.toml again: {e}", entry.label);
                }
                return Err(ManagerError::Failed(e.to_string()));
            }
        };
        self.restore_or_wait(&account.account).await;
        follow_mode(&account).await;
        // Listed before it is on the bus: a call on its own objects finds a folder that is
        // one of the daemon's already.
        self.list(Arc::clone(&account));
        if let Err(e) = self.export(connection, &account).await {
            // Nothing of the account is to be left: not half of its objects on the bus, and
            // not an entry in `config.toml` that would come up as an account at the next
            // start (which stays all the same if the file cannot be written now).
            self.unexport(connection, &account, true).await;
            self.unlist(&account);
            self.siblings.remove(&account.id);
            if let Err(e) = self.config.remove_account(&entry.id) {
                tracing::warn!("cannot take the account {:?} out of config.toml again: {e}", entry.label);
            }
            remove_account_dir(&account.paths.dir);
            return Err(ManagerError::Failed(format!("cannot put the account on the bus: {e}")));
        }
        tracing::info!("added the account {:?} ({})", entry.label, entry.id);
        Ok(account)
    }

    /// `Accounts.Remove` (`docs/design/accounts.md` §8.3): the folder forgotten exactly as
    /// `Folder.Unregister` forgets it — never refused for what is unsent: the caller warns
    /// first, by `UploadQueue.UnsentCount()` —, its tree
    /// store with it — then a sign-in under way cancelled, the refresh token and the cached
    /// name and quota deleted, the account taken out of `config.toml`, its token deleted from
    /// the store not in use too, where a switch may have left it, its directory deleted
    /// with what is left in it, and its object off the bus. The folder's files and the
    /// kept copies are kept. A store not in use that does not delete the token keeps the
    /// directory, the record by which a start deletes it (§4.4); the account is removed all
    /// the same.
    ///
    /// A removal that fails after the account was retired — the sign-in cannot be deleted,
    /// or the account cannot be taken out of `config.toml` — leaves the account as an
    /// account: listed, taking a folder, a sign-in and a mode again, and removable again.
    /// What the steps before did is not taken back (a folder forgotten is unmounted, and
    /// its tree store is gone), and the refusal, under the name
    /// the failure always had, says what was done. Refused before any step, with
    /// `Accounts.LastError`'s sentence, while `config.toml` is poisoned or names a secret store
    /// this version does not know, whose sign-in could not be deleted (§9), and while the
    /// account waits for the Secret Service (§9.1).
    pub(crate) async fn remove(&self, path: &ObjectPath<'_>, connection: &Connection) -> Result<(), ManagerError> {
        let _changing = self.changing.lock().await;
        let account = self.account(path).ok_or_else(|| ManagerError::NoAccount(path.to_string()))?;
        if self.config.is_poisoned() || self.config.secret_store().kind().is_none() {
            return Err(ManagerError::Failed(self.config.last_error()));
        }
        // Its sign-in, in a store that is not there yet, could not be deleted.
        account.account.refuse_while_waiting().map_err(ManagerError::Failed)?;
        // Retired first, each under its own lock, so that no call on the account's own
        // objects can register a folder or store a sign-in in between: the folder
        // forgotten (a held account's too), then the sign-in.
        let forgotten = account.sync.folder_lifecycle().retire().await?;
        let failed = match account.account.retire().await {
            Err(e) => Some((ManagerError::Failed(format!("cannot delete the sign-in: {e}")), false)),
            Ok(()) => self.config.remove_account(&account.id).err().map(|e| (ManagerError::from(e), true)),
        };
        if let Some((error, signed_out)) = failed {
            account.account.unretire();
            account.sync.folder_lifecycle().unretire().await;
            let left = HalfRemoved {
                forgotten,
                still_recorded: self.config.account(&account.id).is_some_and(|a| a.root.is_some()),
                signed_out,
            };
            let error = left.refusal(&account.account.state().get().label, error);
            tracing::error!("{error}");
            return Err(error);
        }
        match self.delete_token_from_store_not_in_use(&account.id).await {
            Ok(()) => {
                remove_account_dir(&account.paths.dir);
            }
            Err(why) => tracing::warn!(
                "the refresh token of the account {} may be left: {why}; its directory stays until a start deletes it",
                account.id
            ),
        }
        self.unexport(connection, &account, false).await;
        self.unlist(&account);
        self.siblings.remove(&account.id);
        tracing::info!("removed the account {} ({path})", account.account.state().get().label);
        Ok(())
    }

    /// The hold's settings every account runs on (`Accounts.PauseOnMetered`, `OnBattery`).
    pub fn hold_settings(&self) -> HoldSettings {
        self.registry.hold_settings()
    }

    /// `Accounts.SetPauseOnMetered`: written to `config.toml`, then taken by every account
    /// at once.
    pub(crate) async fn set_pause_on_metered(&self, on: bool) -> Result<(), ManagerError> {
        self.change_hold_settings(|config| config.set_pause_on_metered(on)).await
    }

    /// `Accounts.SetOnBattery`: `sync`, `power-saver` or `pause`, refused `InvalidArgs`
    /// otherwise; written to `config.toml`, then taken by every account at once.
    pub(crate) async fn set_on_battery(&self, choice: &str) -> Result<(), ManagerError> {
        let Some(choice) = OnBattery::parse(choice) else {
            return Err(ManagerError::InvalidArgs(format!("{choice:?}: not sync, power-saver or pause")));
        };
        self.change_hold_settings(|config| config.set_on_battery(choice)).await
    }

    /// The proxy every connection goes through (`Accounts.Proxy`).
    pub fn proxy(&self) -> &Arc<ProxyResolver> {
        self.http.resolver()
    }

    /// `Accounts.NewerRelease`.
    pub fn newer_release(&self) -> Option<NewerRelease> {
        self.newer_release.borrow().clone()
    }

    /// Starts the check for a newer release ([`release_check::run`]), where
    /// [`Options::latest_release`] names a place to ask; a build whose version cannot be read
    /// never asks. It ends with the manager.
    pub fn start_release_check(&self) {
        let (Some(url), Some(running)) = (self.options.latest_release.clone(), BuildVersion::parse(k1drive_dbus::version::VERSION)) else {
            return;
        };
        let check = release_check::run(url, self.http.clone(), running, self.newer_release.clone());
        crate::task_start::task(self.release_check.clone().run_until_cancelled_owned(check));
    }

    /// One change of the hold's settings: one at a time, so that the file and what every
    /// account runs on end up the same.
    async fn change_hold_settings(&self, write: impl FnOnce(&ConfigStore) -> Result<(), ConfigError>) -> Result<(), ManagerError> {
        let _changing = self.changing.lock().await;
        write(&self.config)?;
        let hold = HoldSettings::of(&self.config.snapshot());
        tracing::info!(
            "every account now {} on a metered connection, and on battery: {}",
            if hold.pause_on_metered { "pauses" } else { "syncs" },
            hold.on_battery.as_str()
        );
        self.registry.set_hold_settings(hold);
        Ok(())
    }

    /// The account whose folder holds `path` (`docs/design/accounts.md` §3.3), for `Files`: the one whose
    /// folder is a component prefix of it with its directory part resolved — a folder
    /// reached through a link (`/home` → `/var/home`) — or, only when that cannot be
    /// resolved, taken as given. The file itself is never opened.
    pub(crate) async fn route(&self, path: &Path) -> Option<Arc<Account>> {
        let folders = self.folders();
        let given = path.to_path_buf();
        let resolved = crate::task_start::blocking(move || resolve_parent(&given)).await.ok().flatten();
        holder(&folders, path, resolved.as_deref()).cloned()
    }

    /// The accounts that have a folder, each with it.
    fn folders(&self) -> Vec<(Arc<Account>, PathBuf)> {
        self.accounts().into_iter().filter_map(|account| account.sync.folder_lifecycle().root().map(|root| (account, root.path))).collect()
    }

    /// The account whose folder `path` itself is, for `Files.WebUrl`: the parent resolved
    /// and the name kept, as [`route`](Self::route) and `SyncRoot::open_item` take a path.
    /// `route` answers for such a path too — a folder is a prefix of itself, and `Pin`
    /// takes an account's folder — so whoever tells the two apart asks this first:
    /// `Files.WebUrl` does, and [`menu`](Self::menu) relies on that order.
    pub(crate) async fn folder_itself(&self, path: &Path) -> Option<Arc<Account>> {
        let folders = self.folders();
        let given = path.to_path_buf();
        crate::task_start::blocking(move || {
            let resolved = resolve_parent(&given)?;
            itself(&folders, &real_folders(&folders), &resolved).cloned()
        })
        .await
        .ok()
        .flatten()
    }

    /// Every path routed to its account, grouped by account in the order the accounts are
    /// first named; the first path in no account's folder (`OutsideRoot` on the bus), before
    /// anything is done.
    pub async fn route_all(&self, paths: &[String]) -> Result<Vec<(Arc<Account>, Vec<PathBuf>)>, Outside> {
        let mut groups: Vec<(Arc<Account>, Vec<PathBuf>)> = Vec::new();
        for path in paths {
            let account = self.route(Path::new(path)).await.ok_or_else(|| Outside(path.clone()))?;
            match groups.iter_mut().find(|(a, _)| Arc::ptr_eq(a, &account)) {
                Some((_, group)) => group.push(PathBuf::from(path)),
                None => groups.push((account, vec![PathBuf::from(path)])),
            }
        }
        Ok(groups)
    }

    /// `Files.Menu`: what the context menu may offer for the selection `paths`
    /// ([`menu::decide`]). Each path is routed as `Pin` routes
    /// it, and each account says what it would take and refuse of its own
    /// ([`FileCalls::menu_part`](crate::account_folder::FileCalls::menu_part)); a path in no account's folder is in nobody's share,
    /// and neither is an account's folder itself, which is offered "Open in …" alone.
    /// Nothing is changed and no file is opened.
    ///
    /// One pass: the accounts' folders are resolved once for the call, and one blocking
    /// task places every path — an account's folder itself is looked for first, since
    /// [`route`](Self::route)'s rule answers for it too.
    pub async fn menu(&self, paths: &[String]) -> Menu {
        let folders = self.folders();
        let given: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
        let placed = crate::task_start::blocking(move || {
            let real = real_folders(&folders);
            let mut groups: Vec<(Arc<Account>, Vec<usize>)> = Vec::new();
            let mut account_folder = None;
            for (index, path) in given.iter().enumerate() {
                let resolved = resolve_parent(path);
                if let Some(account) = resolved.as_deref().and_then(|resolved| itself(&folders, &real, resolved)) {
                    account_folder = (given.len() == 1).then(|| account.sync.service());
                    continue;
                }
                let Some(account) = holder(&folders, path, resolved.as_deref()) else { continue };
                match groups.iter_mut().find(|(a, _)| Arc::ptr_eq(a, account)) {
                    Some((_, group)) => group.push(index),
                    None => groups.push((Arc::clone(account), vec![index])),
                }
            }
            (groups, account_folder)
        })
        .await;
        let Ok((groups, account_folder)) = placed else { return menu::decide(paths, &[], None) };
        let mut parts = Vec::new();
        for (account, indices) in groups {
            let own: Vec<PathBuf> = indices.iter().map(|index| PathBuf::from(&paths[*index])).collect();
            let part = account.sync.file_calls().menu_part(&own).await;
            parts.push((indices, part));
        }
        menu::decide(paths, &parts, account_folder)
    }

    /// Brings up every account's folder, one after another, in account order (§3.2,
    /// step 6).
    ///
    /// An account whose bring-up panics is left down, saying so, and the next account is
    /// brought up all the same: a defect that one account's folder meets would otherwise
    /// keep the daemon from starting.
    pub(crate) async fn resume_all(&self) {
        use futures_util::FutureExt;
        for account in self.accounts() {
            let Err(panic) = std::panic::AssertUnwindSafe(account.sync.folder_lifecycle().resume()).catch_unwind().await else { continue };
            let panic = crate::panic::message(panic);
            tracing::error!("bringing up the folder of the account {} panicked: {panic}", account.id);
            if std::panic::AssertUnwindSafe(account.sync.folder_lifecycle().bring_up_panicked(&panic)).catch_unwind().await.is_err() {
                tracing::error!("the folder of the account {} could not be left down either; it stays as the panic left it", account.id);
            }
        }
    }
}

impl Drop for AccountManager {
    fn drop(&mut self) {
        self.release_check.cancel();
    }
}

/// What an `Accounts.Remove` that failed after the account was retired had done by then.
struct HalfRemoved {
    /// The folder that was forgotten, if one was.
    forgotten: Option<PathBuf>,
    /// Whether `config.toml`, as the daemon holds it, still records a folder for the account.
    still_recorded: bool,
    /// Whether the sign-in was deleted.
    signed_out: bool,
}

impl HalfRemoved {
    /// `error`, which is what failed, under the same name and saying what the removal had
    /// done by then.
    fn refusal(&self, label: &str, error: ManagerError) -> ManagerError {
        match error {
            ManagerError::InvalidArgs(why) => ManagerError::InvalidArgs(self.text(label, &why)),
            ManagerError::Failed(why) => ManagerError::Failed(self.text(label, &why)),
            ManagerError::NoAccount(id) => ManagerError::NoAccount(self.gone_from_config(label, &id)),
            other @ (ManagerError::Sync(_) | ManagerError::SignIn(_)) => other,
        }
    }

    /// What follows "there is no account " when `config.toml` no longer holds the account
    /// (taken out by hand while the daemon runs): the third step's failure, so the sign-in is
    /// deleted by then. Neither another `Remove` nor going on with the account works, and
    /// what the daemon's copy of the file records is not what the file says, so neither is
    /// said.
    fn gone_from_config(&self, label: &str, id: &str) -> String {
        let folder = match &self.forgotten {
            Some(folder) => format!(" and its folder {} forgotten (the files in it are kept)", folder.display()),
            None => String::new(),
        };
        format!(
            "{id:?} in config.toml any more, so the account {label:?} cannot be taken out of it; its sign-in is \
             deleted{folder}. Start k1drived again and the account is gone"
        )
    }

    /// What the removal answers, `why` being what failed, while `config.toml` still holds
    /// the account.
    fn text(&self, label: &str, why: &str) -> String {
        let mut left = String::from("the account stays");
        if self.signed_out {
            left.push_str(", signed out");
        }
        match (&self.forgotten, self.still_recorded) {
            (Some(folder), false) => {
                left.push_str(&format!(", and its folder {} is no longer registered (the files in it are kept)", folder.display()));
            }
            (Some(folder), true) => left.push_str(&format!(
                ", and its folder {} was forgotten (the files in it are kept), but config.toml still records it, so it \
                 may be taken for registered again",
                folder.display()
            )),
            (None, true) => left.push_str(", and its folder is left as it was"),
            (None, false) => {}
        }
        format!("the account {label:?} is not removed: {why}; {left}. Remove it again, or go on using it")
    }
}

/// Removes an account's own directory, with everything the daemon kept in it. Whether it is
/// gone.
fn remove_account_dir(dir: &Path) -> bool {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Err(e) => {
            tracing::warn!("cannot remove {}: {e}", dir.display());
            false
        }
    }
}

/// Makes `account`'s folder follow the mode the account runs in (`docs/design/writes.md` §2.1): it starts
/// in the account's mode now, and a task switches it whenever `Account.Mode` changes. The
/// task goes with the account's other tasks when it is removed.
async fn follow_mode(account: &Account) {
    let changes = account.account.state().subscribe();
    let mode = changes.borrow().mode;
    account.sync.folder_lifecycle().follow_mode(mode).await;
    let follower = crate::task_start::task(crate::account_folder::folder_lifecycle::mode::watch_account(changes, Arc::downgrade(account.sync.folder_lifecycle())));
    crate::panic::lock(&account.signals).push(follower);
}

/// `path` with its directory part resolved and its last component kept as it is — the file
/// itself is never followed — or the whole path resolved when it ends in `..`. `None` when
/// it cannot be resolved. Blocking.
fn resolve_parent(path: &Path) -> Option<PathBuf> {
    match path.file_name() {
        Some(name) => {
            let parent = match path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent,
                _ => Path::new("."),
            };
            Some(std::fs::canonicalize(parent).ok()?.join(name))
        }
        None => std::fs::canonicalize(path).ok(),
    }
}

/// [`AccountManager::route`]'s rule among `folders`, for a path whose directory part is
/// resolved already (`resolved`; `None` when it cannot be). The directory part resolved
/// first: `..`, and a link to a directory in another account's folder, lead where the
/// file really is. Taken as given only when it cannot be resolved (the file cannot be
/// there then), and never with a `.` or `..`.
fn holder<'a>(folders: &'a [(Arc<Account>, PathBuf)], path: &Path, resolved: Option<&Path>) -> Option<&'a Arc<Account>> {
    let holds = |path: &Path| folders.iter().find(|(_, root)| path.starts_with(root)).map(|(account, _)| account);
    match resolved {
        Some(resolved) => holds(resolved),
        None if path.components().all(|c| matches!(c, Component::RootDir | Component::Normal(_))) => holds(path),
        None => None,
    }
}

/// Each of `folders` resolved, in their order; `None` for one that cannot be. Blocking.
fn real_folders(folders: &[(Arc<Account>, PathBuf)]) -> Vec<Option<PathBuf>> {
    folders.iter().map(|(_, root)| std::fs::canonicalize(root).ok()).collect()
}

/// The account whose folder `resolved` — a path out of [`resolve_parent`] — itself is:
/// as the folder is recorded, or as it resolves (`real`, out of [`real_folders`]).
fn itself<'a>(folders: &'a [(Arc<Account>, PathBuf)], real: &[Option<PathBuf>], resolved: &Path) -> Option<&'a Arc<Account>> {
    folders.iter().zip(real).find(|((_, root), real)| resolved == root || real.as_deref() == Some(resolved)).map(|((account, _), _)| account)
}

mod manual_proxy;
pub use manual_proxy::ProxyConfiguration;
mod secret_service_wait;
mod secret_store_switch;
pub use secret_store_switch::SecretStoreSwitch;
mod sign_in;
#[cfg(test)]
mod tests;
mod unowned_tokens;
