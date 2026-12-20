//! Sign-in state machine behind the D-Bus interface: one Microsoft account.
//!
//! # The order of the locks
//!
//! An [`AccountService`] works under these locks, and takes them only in this order, outer
//! first. Whoever holds a later one never asks for an earlier one.
//!
//! 1. **`session`** (async): one sign-in attempt, cancel, sign-out, commit or account-info
//!    write at a time. Held across the secret store (`commit_sign_in`, `commit_read_write` and the
//!    change of registration's commit store the refresh token under it, which can show the
//!    secret store's unlock prompt, and `sign_out` deletes it): on purpose, so that an attempt is
//!    checked and stored in one step. So nothing that must answer at once waits for it:
//!    `begin_sign_in`, the switch to read-write and the change of registration refuse what
//!    they can before they ask for it.
//! 2. **The token manager's refresh lock** (async, `k1drive_oauth::token`): taken under
//!    `session` by `forget`, `seed_as`, `commit_as` and `replace_client`, and alone by every
//!    refresh. What a refresh calls back (`note_granted`) and what `commit_as` and
//!    `replace_client` run under it take only the locks below, never `session`.
//!    - The account's folder is asked under `session` too (`AccountFolder::quota_read`, from
//!      `refresh_account_info`): what answers there never calls back into what takes
//!      `session` (a sign-out, a switch of the mode).
//!    - Between accounts: no account's `session` is held while another account is asked.
//!      The identity guard asks the other accounts for their drives (`settle`: their
//!      refresh lock, then `ConfigStore`'s) before it takes its own `session`.
//! 3. **The leaves**, none held while another is asked for, none held across an `await`:
//!    - `ConfigStore`'s lock, across one read or one read-modify-write of `config.toml`; the
//!      change it runs touches the configuration and nothing else;
//!    - `cache_lock`, across one read-modify-write of `account.json` (`save_cache`, the
//!      quota's `keep_quota`);
//!    - the state (`StateHandle::update`): the change it runs only assigns, and what it
//!      needs from `config.toml` or `account.json` is read before or written after;
//!    - `uploads` and `siblings`, each for one read or one assignment;
//!    - the token manager's own (`oauth`, the cached tokens, the grant's hook), each for one
//!      read or one assignment, under either of the two above (`set_scope`).
//!
//! The file writes of the leaves are blocking and `fsync`ed, also where they run under the
//! refresh lock on a runtime thread.

pub mod account_trouble;
pub mod all_files_consent;
mod app_registration_change;
pub(crate) mod attempt;
pub mod cache;
pub mod grant_request;
pub mod secret_file_store;
mod mode;
pub mod quota;
pub mod secret;
mod sign_in;
pub(crate) use account_trouble::Refused;
pub(crate) use mode::decide_writes_refusal;
pub use attempt::UserCode;
pub(crate) use sign_in::{claim_new, new_account_access, own_registration, signed_in_sentence, NewAccountAccess, NewAccountRegistration};
pub mod state;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub(crate) mod unowned_token;

use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::Duration;

use tokio::sync::{oneshot, Mutex};

use crate::account::cache::AccountInfo;
use crate::cloud_service::{access_scopes, connect, CloudService, DriveConnection, ServiceEndpoints};
use k1drive_cloud::CloudDrive;
use crate::account::quota::Quota;
use crate::account::account_trouble::{AccountTrouble, AppRegistrationFailure, GrantFailure, SignInFailure};
use crate::account::grant_request::GrantRequest;
use crate::account::attempt::{Attempt, BrowserAttempt, DeviceCodeAttempt, SignedIn};
use crate::config::{
    AccountConfig, AccountId, AccountPaths, AppRegistration, Config, ConfigError, ConfigStore, DriveId, Mode, WriteStanding,
};
use k1drive_oauth::loopback::Answer;
use k1drive_oauth::oauth_client::{OAuthClient, TokenResponse};
use crate::account::secret::RefreshTokenStore;
use crate::account::state::{AccountSnapshot, ModeNote, SignInState, StateHandle, WritesRefusal};
use crate::cloud_service::ForService;
use k1drive_oauth::token::{AuthError, TokenManager};
use k1drive_proxy::http_client::HttpClient;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AccountError {
    /// A client ID or a tenant `AppRegistration::parse` refuses, with the reason.
    #[error("{0}")]
    InvalidAppRegistration(String),
    /// A label `config::check_label` refuses, with the reason.
    #[error("{0}")]
    InvalidLabel(String),
    #[error("not possible right now: finish or cancel the current sign-in, or sign out first")]
    Busy,
    #[error("{0}")]
    Failed(String),
}

impl From<ConfigError> for AccountError {
    fn from(error: ConfigError) -> Self {
        match error {
            ConfigError::InvalidLabel(why) => AccountError::InvalidLabel(why),
            other => AccountError::Failed(format!("cannot save the configuration: {other}")),
        }
    }
}

/// Why `Account.SetMode` or a `TokenExport` token was refused (`docs/design/desktop.md` §2.4, §2.5), each under its own
/// D-Bus error name.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ModeError {
    /// Not `read-only` or `read-write` (`InvalidArgs`).
    #[error("{0}")]
    InvalidMode(String),
    /// `TokenExport.ReadWrite` only: the account's drive is not in `write_test_drive_ids`,
    /// or its token reaches another drive. `SetMode` never answers it.
    #[error("{0}")]
    WritesNotAllowed(String),
    /// The account's token does not carry `Files.ReadWrite`.
    #[error("{0}")]
    ModeNotGranted(String),
    #[error("{0}")]
    NotSignedIn(String),
    #[error("{0}")]
    Failed(String),
}

/// What both exports of `TokenExport` refuse an account that signs in with a password with.
pub(crate) const PASSWORD_NOT_EXPORTED: &str = "an account that signs in with a password exports nothing: the password is no \
     token of an hour, and opens the whole account";

/// What `TokenExport.ReadWrite` refuses a drive `write_test_drive_ids` does not list with
/// (`docs/design/desktop.md` §2.5).
pub(crate) const EXPORT_NOT_ALLOWED: &str = "a read-write access token is handed out only for the test \
     accounts listed in write_test_drive_ids in config.toml, and this account's drive is not one of \
     them";


/// Why a call is refused while the accounts wait for the Secret Service
/// (`SignInState::WaitingForSecretService`): a sign-in, a new account's too, a sign-out, a
/// switch of the mode, a change of the app registration, a token export and a removal.
pub(crate) const WAITING_FOR_SECRET_SERVICE: &str = "waiting for the system's wallet, where the sign-ins are kept: open the \
     wallet, or keep the secrets in files (k1drivectl settings secret-store files)";

/// The drive an account of `service` has, as a sentence names it: "OneDrive drive" (a person's
/// OneDrive, or an organization's), "Google Drive" (My Drive), "Nextcloud drive".
pub(crate) fn drive_of(service: CloudService) -> &'static str {
    match service {
        CloudService::OneDrive => "OneDrive drive",
        CloudService::GoogleDrive => "Google Drive",
        CloudService::Nextcloud => "Nextcloud drive",
    }
}

/// What a switch to read-write says of an account of `service` with no drive recorded, when the
/// service does not say which one it is either (`Account.SetMode`, refused before any sign-in), or
/// when the record was lost by the time the sign-in ended (`LastError`): the sign-in is taken only
/// for the account's own drive, and there is none to compare with.
pub fn drive_not_known(service: CloudService) -> String {
    format!(
        "This account's {} is not known yet, so it cannot be switched to read-write now; try again once K1Drive has reached {}",
        drive_of(service),
        service.name()
    )
}

/// What a folder answers that was told to hold what is unsent
/// ([`AccountFolder::hold_unsent_changes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldUnsentChanges {
    /// How many changes stay here unsent.
    pub unsent: u64,
    /// Whether a request that changes the cloud was still in flight when the folder
    /// answered: the account keeps its token that can write until none is.
    pub is_request_in_flight: bool,
}

/// What the account asks of its folder: at a switch between the modes, how many changes
/// are left to send, and holding what is unsent here when the switch is made; and that a
/// quota it read is applied. Nothing is ever
/// dropped. The account's `FolderLifecycle` answers (`crate::account_folder::folder_lifecycle::mode`).
#[async_trait::async_trait]
pub trait AccountFolder: Send + Sync {
    /// How many changes made here are unsent now and will be sent without the user doing
    /// anything: the count the folder's plan reports
    /// ([`FolderAccount::tell_unsent_count`]) — every unsent change but those the cloud
    /// refuses for good and those the check at start left. What a switch to read-only
    /// waits for. 0 for an account with no folder.
    async fn count_unsent_to_send(&self) -> u64;
    /// The account switches to read-only now: from this call on the folder sends nothing
    /// (`SendingHolds::set_folder_read_only(true)`, the hold `SendingHold::FolderReadOnly`)
    /// and takes no change (the mount's switch). Returns when both hold, and says whether
    /// a request that changes the cloud is still in flight then (the folder's wait for it
    /// is bounded). Called at EVERY switch to read-only,
    /// forced or not (nothing is unsent then), in the one order of a switch
    /// (`AccountService::set_mode`): `config.toml` written and the mode worked out again
    /// first — so that the account's snapshot says read-only before the folder is told,
    /// and the folder's watch of the mode cannot turn it back —, then this call, awaited — and,
    /// for as long as a request is in flight
    /// ([`has_request_in_flight`](Self::has_request_in_flight), asked after a short wait
    /// each time), nothing more —, and only then the token that can write given up. So no request leaves
    /// under a token that cannot write and none is refused for it. What is unsent stays
    /// here, not sent and not lost, and is sent when the folder is read-write again.
    async fn hold_unsent_changes(&self) -> HeldUnsentChanges;
    /// Whether a request that changes the cloud is in flight now: what the account asks
    /// again, after [`hold_unsent_changes`](Self::hold_unsent_changes) answered that one
    /// was, until none is. It must hold no door of the folder and wait for nothing: the
    /// folder was switched once, and the account's own wait is the only one.
    fn has_request_in_flight(&self) -> bool {
        false
    }
    /// The account's quota was just read (`RefreshInfo`): a full cloud, or a file
    /// too big for what was left, is decided again by it.
    fn quota_read(&self, _quota: &k1drive_cloud::Quota) {}
}

/// What an account's folder asks of its account (`crate::account_folder`): the one thing the folder
/// is made with for all of it. The daemon's is the [`AccountService`].
pub trait FolderAccount: Send + Sync {
    /// The account's state as published: whether somebody is signed in, the mode it runs
    /// in, what its sign-in grants, and the drive its token was last seen to reach.
    fn snapshot(&self) -> state::AccountSnapshot;
    /// The state as it changes: the folder asks the cloud again at a sign-in.
    fn changes(&self) -> tokio::sync::watch::Receiver<state::AccountSnapshot>;
    /// The account's one quota, which the uploads' space check reads and adjusts.
    fn quota(&self) -> Quota;
    /// Works the account's mode out again: the folder found that the account may not
    /// write, before anything on the account's side saw why.
    fn recheck_mode(&self);
    /// The folder's cycle saw the account's token reach `drive`, which is not the drive
    /// the folder was listed from.
    fn drive_seen(&self, drive: &str);
    /// The folder's plan counted `unsent` unsent changes. For an account whose user asked
    /// for read-only while changes were unsent: the count shown is this one
    /// (`AccountSnapshot::read_only_wish`, written here when it changed), and at
    /// 0 the account switches (`AccountService::switch_to_read_only_when_sent`, in a task
    /// of its own: this never waits). Nothing for an account that keeps no such wish.
    /// Called by the folder, from the report it gave its sync
    /// (`FolderStartInput::unsent_count_report`), after every published plan.
    fn tell_unsent_count(&self, unsent: u64);
    /// The account's span (`k1drive_logging::account_span`): the folder's own work is in it, so
    /// that its lines name the account.
    fn span(&self) -> tracing::Span;
}

impl FolderAccount for AccountService {
    fn snapshot(&self) -> state::AccountSnapshot {
        self.state.get()
    }

    fn changes(&self) -> tokio::sync::watch::Receiver<state::AccountSnapshot> {
        self.state.subscribe()
    }

    fn quota(&self) -> Quota {
        self.quota.clone()
    }

    fn recheck_mode(&self) {
        self.recompute_mode();
    }

    fn drive_seen(&self, drive: &str) {
        AccountService::drive_seen(self, drive);
    }

    fn span(&self) -> tracing::Span {
        self.span.clone()
    }

    fn tell_unsent_count(&self, unsent: u64) {
        let shown = self.state.get().read_only_wish;
        if shown.is_none() && !self.config.account(&self.id).is_some_and(|account| account.read_only_wanted) {
            return;
        }
        // Written when it changed: every plan says the count, and most say the one before.
        if shown.is_some_and(|wish| wish.unsent != unsent) {
            self.state.update(|s| {
                if let Some(wish) = &mut s.read_only_wish {
                    wish.unsent = unsent;
                }
            });
        }
        if unsent == 0 {
            // In a task of its own: the plan's task, which calls this, never waits for the switch, which waits for it.
            if let (Some(service), Ok(runtime)) = (self.me.upgrade(), tokio::runtime::Handle::try_current()) {
                crate::task_start::task_on(&runtime, async move { service.switch_to_read_only_when_sent().await });
            }
        }
    }
}

/// Serializes sign-in commits, cancellation and sign-out against each other. `generation`
/// identifies the current sign-in attempt (if any): a spawned attempt only writes state
/// while holding this lock and only if the generation it was started with is still
/// current, so a superseded attempt (cancelled, signed out, or replaced by a newer
/// `begin_sign_in`) can never resurrect state after the fact. An attempt also starts under this
/// lock, in one step with the state it starts from (`begin_sign_in`, the switch to
/// read-write), and commits only while the account still shows that attempt's state.
struct Session {
    generation: u64,
    /// Interrupts a pending `listener.wait()`. Only ever `Some` for the current attempt.
    cancel: Option<oneshot::Sender<()>>,
}

/// An account signed out by [`AccountService::sign_out_here`], held: its session's lock and its
/// token's refresh lock, until this is dropped.
#[must_use = "the account is held only until this is dropped"]
pub struct SignedOutHere<'a> {
    _session: tokio::sync::MutexGuard<'a, Session>,
    _refreshing: tokio::sync::MutexGuard<'a, ()>,
}

/// One account: its sign-in, its tokens, its mode and its cached name and quota. Its entry in
/// `config.toml` (label, mode, drive) is read and written through the daemon's one
/// [`ConfigStore`].
pub struct AccountService {
    id: AccountId,
    /// The account's span (`k1drive_logging::account_span`): every method runs in it, and its
    /// label is the account's.
    span: tracing::Span,
    config: Arc<ConfigStore>,
    state: StateHandle,
    /// `account.json`: the cached name and quota, and what the last token was valid for.
    cache: PathBuf,
    /// Held across every read-modify-write of `account.json`: a refresh's granted scopes,
    /// `refresh_account_info`'s name and every read of the quota each keep the others'.
    cache_lock: Arc<std::sync::Mutex<()>>,
    /// The account's one quota (`crate::account::quota`), in `state`, kept in `account.json` at every
    /// read, whoever reads it.
    quota: Quota,
    /// The account's folder, as the mode switch asks it about waiting uploads. Empty until
    /// the accounts manager wires the folder up, and in tests without one.
    uploads: std::sync::Mutex<Option<Weak<dyn AccountFolder>>>,
    /// The cloud service the account is of (`config.toml`'s `service`), at its addresses.
    service: CloudService,
    endpoints: ServiceEndpoints,
    http: HttpClient,
    /// What the account's folder opens its drive with, on the account's tokens.
    connection: DriveConnection,
    /// The account's drive for its own questions (who is signed in, which drive it is, its
    /// quota), on its tokens. Its own transfer pool, which nothing else uses.
    drive: Arc<dyn CloudDrive>,
    secrets: Arc<dyn RefreshTokenStore>,
    tokens: Arc<TokenManager>,
    sign_in_timeout: Duration,
    session: Mutex<Session>,
    /// The daemon's other accounts, for the identity guard (`docs/design/accounts.md` §6.2). Empty until a
    /// [`Siblings`] adds this account.
    siblings: std::sync::Mutex<Option<Arc<Siblings>>>,
    /// Set by `Accounts.Remove`: no sign-in is begun or stored from then on.
    retired: std::sync::atomic::AtomicBool,
    /// The service itself, for the one task it starts from a call that has no `Arc` of it
    /// (`FolderAccount::tell_unsent_count`). Weak: it keeps nothing alive.
    me: Weak<AccountService>,
}

/// An account's own attempt ([`attempt`]): what interrupts its wait for the tokens, and
/// the generation it was started with.
struct SignInAttempt {
    attempt: Attempt,
    cancel: oneshot::Receiver<()>,
    generation: u64,
}

impl AccountService {
    /// Account `id` of `config`, with its files at `paths` and its refresh token in
    /// `secrets`, connecting through the service's `http`. Its label, mode and app
    /// registration are what `config.toml` says now.
    pub fn new(
        config: Arc<ConfigStore>,
        id: &AccountId,
        paths: AccountPaths,
        endpoints: ServiceEndpoints,
        secrets: Arc<dyn RefreshTokenStore>,
        sign_in_timeout: Duration,
        http: &HttpClient,
    ) -> Arc<Self> {
        let label = config.account(id).map(|a| a.label).unwrap_or_default();
        // From its entry in `config.toml`, and given to its folder (`FolderAccount::span`).
        let span = k1drive_logging::account_span(&label);
        let registration = config.app_registration(id);
        let service = config.account(id).map(|a| a.service).unwrap_or_default();
        // An account at a server of the person's own asks that one alone.
        let endpoints = match config.account(id).and_then(|a| a.server_address()) {
            Some(server) => endpoints.with_server(server),
            None => endpoints,
        };
        // Read-only until startup has read what the last token was valid for.
        let state = StateHandle::new(AccountSnapshot {
            registration: registration.clone(),
            label,
            service,
            ..AccountSnapshot::default()
        });
        let tokens = TokenManager::new(secrets.clone(), state.clone(), access_scopes(service));
        let tokens = Arc::new(if service.signs_in_with_password() { tokens.of_password() } else { tokens });
        let connection = connect(service, &endpoints, Arc::clone(&tokens) as Arc<dyn k1drive_oauth::token::TokenSource>, http);
        let drive = connection.open_alone();
        let cache_lock = Arc::new(std::sync::Mutex::new(()));
        let quota = Quota::new(state.clone(), Some(keep_quota(paths.account_cache.clone(), Arc::clone(&cache_lock))));
        let service = Arc::new_cyclic(|me: &Weak<Self>| Self {
            me: me.clone(),
            id: id.clone(),
            span,
            config,
            state,
            cache: paths.account_cache,
            cache_lock,
            quota,
            uploads: std::sync::Mutex::new(None),
            service,
            endpoints,
            http: http.clone(),
            connection,
            drive,
            secrets,
            tokens,
            sign_in_timeout,
            session: Mutex::new(Session { generation: 0, cancel: None }),
            siblings: std::sync::Mutex::new(None),
            retired: std::sync::atomic::AtomicBool::new(false),
        });
        // Every refresh goes to the account's app registration; the mode changes only what it
        // asks for (`recompute_mode`), and a change of registration replaces it. It keeps no
        // client secret: each refresh reads it from the secret store.
        service.tokens.set_oauth(Some(service.oauth_client(&registration, service.scopes().read_only, None)));
        // Every refresh says what its token is valid for (`docs/design/accounts.md` §10). Weak: the token
        // manager is the service's own.
        let me = Arc::downgrade(&service);
        service.tokens.set_on_granted(Arc::new(move |asked: &'static str, granted: &str| {
            if let Some(service) = me.upgrade() {
                service.note_granted(asked, granted);
            }
        }));
        service
    }

    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn id(&self) -> &AccountId {
        &self.id
    }

    /// `Account.Mode`: the mode the account runs in (`docs/design/accounts.md` §10). Read-write only while
    /// `config.toml` says so, and its last token carried `Files.ReadWrite` and was seen to
    /// reach the drive recorded for it; [`recompute_mode`](Self::recompute_mode) keeps it.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn mode(&self) -> Mode {
        self.state.get().mode
    }

    /// The mode `config.toml` gives the account now, read again:
    /// the user's choice, which it runs in only when its token allows
    /// ([`mode`](Self::mode)). A file that cannot be read now reads as read-only.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn configured_mode(&self) -> Mode {
        self.config.write_standing(&self.id).map(|standing| standing.mode).unwrap_or_default()
    }

    /// What a sign-in asks for: the read-write scope when `config.toml` says so and records a
    /// drive, both from one reading of the file, so that signing in again keeps a read-write
    /// account read-write; never the consent to reach all files, which only its own request asks
    /// (`docs/design/account-drives.md` §4.3).
    fn sign_in_scope(&self) -> &'static str {
        let read_write = self.config.write_standing(&self.id).is_some_and(|standing| standing.allows_writes());
        self.scopes().for_mode(read_write)
    }

    /// The account's folder, for the mode switch's question about waiting uploads.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn set_uploads(&self, uploads: Weak<dyn AccountFolder>) {
        *crate::panic::lock(&self.uploads) = Some(uploads);
    }

    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn config(&self) -> &Arc<ConfigStore> {
        &self.config
    }

    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn state(&self) -> &StateHandle {
        &self.state
    }

    /// The account's cloud drive service, which never changes.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn service(&self) -> CloudService {
        self.service
    }

    /// Access tokens for the cloud's callers.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn tokens(&self) -> &Arc<TokenManager> {
        &self.tokens
    }

    /// What the account's folder opens its drive with: on this account's tokens, through
    /// the service's client.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) fn connection(&self) -> DriveConnection {
        self.connection.clone()
    }

    /// A drive on `token` alone, which the token manager does not renew: for the questions of
    /// which drive a token the account holds reaches.
    fn drive_of_token(&self, token: &str) -> Arc<dyn CloudDrive> {
        connect(self.service, &self.endpoints, Arc::new(k1drive_oauth::token::StaticToken::new(token.to_owned())), &self.http).open_alone()
    }

    /// A client of `registration` asking for `scope`, with the registration's
    /// `client_secret` where its service has one, for the authorization and the code exchange.
    fn oauth_client(&self, registration: &AppRegistration, scope: &'static str, client_secret: Option<String>) -> OAuthClient {
        let oauth = attempt::oauth_client(self.http.clone(), self.service, &self.endpoints, registration, scope);
        match client_secret {
            Some(secret) => oauth.with_client_secret(secret),
            None => oauth,
        }
    }

    /// Whether the account's service offers a sign-in with a device code; `Err` says it does
    /// not, for every `…WithDeviceCode` of the account.
    fn offers_device_code(&self) -> Result<(), String> {
        match self.service.sign_in_rule().device_code {
            k1drive_cloud::Use::Used => Ok(()),
            k1drive_cloud::Use::NotUsed => {
                Err(format!("{} offers no sign-in with a device code for the access K1Drive asks: sign in in the browser", self.service.name()))
            }
        }
    }

    /// The client secret of the account's app registration, read from the secret store for a
    /// sign-in of the registration it has (`docs/design/google-drive.md` §4): `None` for a
    /// service that has none. `Err` says why there is none to sign in with: not kept (a change
    /// of the secret store does not move it), or the store did not give it.
    async fn kept_client_secret(&self) -> Result<Option<String>, String> {
        if self.service.sign_in_rule().client_secret != k1drive_cloud::Use::Used {
            return Ok(None);
        }
        match self.secrets.load_client_secret().await {
            Ok(Some(secret)) => Ok(Some(secret)),
            Ok(None) => Err(NO_CLIENT_SECRET_KEPT.to_owned()),
            Err(e) => Err(format!("cannot read the client secret of the app registration: {e}")),
        }
    }

    /// What the account asks for in each mode, and how a granted scope reads: its service's.
    fn scopes(&self) -> &'static k1drive_oauth::access_scopes::AccessScopes {
        access_scopes(self.service)
    }

    /// Works out the mode the account runs in (`docs/design/accounts.md` §10) and the consent to
    /// reach all files for that mode (`all_files_consent::decide_all_files_consent`); publishes
    /// both, says in `LastError` why an account runs read-only against `config.toml` — or holds
    /// more than it asked for — and makes every refresh ask for that mode's scope, with the wider
    /// permission where the grant has the consent (`docs/design/account-drives.md` §4.3). A
    /// read-write account whose token lost `Files.ReadWrite` asks for `Files.Read`: a subset of
    /// what it was granted, which Microsoft never refuses, where asking for more than the grant
    /// would fail as `invalid_grant` and sign the account out. Read-write needs all of:
    ///
    /// - `config.toml` saying read-write;
    /// - a drive recorded for the account, as the file says now;
    /// - the drive the account's token was last seen to reach being that very drive (a
    ///   recorded drive is never trusted on its own);
    /// - its last token carrying `Files.ReadWrite`.
    ///
    /// Which of them fails is [`decide_writes_refusal`]'s to say, the one rule of it: said in
    /// `LastError` while the account is signed in. The folder holds its sending by the same rule,
    /// with `config.toml` as it reads it
    /// (`crate::account_folder::folder_lifecycle::mode::decide_account_holds`).
    ///
    /// Called whenever one of them may have changed, the folder finding that the
    /// account may not write included ([`FolderAccount::recheck_mode`]). The folder follows
    /// `Mode` (`crate::account_folder::folder_lifecycle::mode::watch_account`).
    fn recompute_mode(&self) {
        self.update_with_mode(|_| {});
    }

    /// `change` made to the account's state and the mode worked out again after it
    /// ([`recompute_mode`](Self::recompute_mode)), in ONE update: a client never reads the
    /// change with the mode, or the `LastError`, from before it — a sign-out's `signed-out`
    /// with `read-write`, say.
    fn update_with_mode(&self, change: impl FnOnce(&mut state::AccountSnapshot)) {
        // The mode and the recorded drive, from one reading of the file. A
        // file that cannot be read now fails closed: read-only, and `LastError` says why when
        // the file last read said read-write.
        let standing = self.config.write_standing(&self.id);
        let was_read_write = self.config.account(&self.id).is_some_and(|a| a.mode == Mode::ReadWrite);
        let is_read_only_wanted = self.config.account(&self.id).is_some_and(|a| a.read_only_wanted);
        let configured = standing.as_ref().map_or(Mode::ReadOnly, |standing| standing.mode);
        let scopes = self.scopes();
        self.state.update(|s| {
            change(s);
            let refusal = decide_writes_refusal(standing.as_ref(), &s.granted_scopes, &s.live_drive);
            s.mode = if configured == Mode::ReadWrite && refusal.is_none() { Mode::ReadWrite } else { Mode::ReadOnly };
            let signed_in = s.state == SignInState::SignedIn;
            let why = match refusal {
                _ if !signed_in => None,
                _ if !s.wider_grant.is_empty() => Some(ModeNote::WiderGrant(s.wider_grant.clone())),
                // Said only of an account the file said was read-write when it could last be read.
                Some(WritesRefusal::ConfigUnreadable) if !was_read_write => None,
                refusal => refusal.map(ModeNote::WritesRefused),
            };
            // The wish for read-only is said while it stands and the account is read-write: its count is left as it is
            // (`tell_unsent_count` writes it), 0 until the folder's first plan counted.
            s.read_only_wish = (is_read_only_wanted && s.mode == Mode::ReadWrite).then(|| s.read_only_wish.unwrap_or(state::ReadOnlyWish { unsent: 0 }));
            // The note takes the place of what `LastError` said; with no reason left, only
            // the note goes, and an error said since stays.
            s.set_mode_note(why);
            // What Microsoft holds: a read-only request answered with a token that can write
            // (`record_granted`) keeps the consent that answer names, though its token is used to
            // read only.
            let held = if s.wider_grant.is_empty() { &s.granted_scopes } else { &s.wider_grant };
            s.all_files_consent = all_files_consent::decide_all_files_consent(scopes, s.account_kind, s.mode, held);
        });
        // The consent to reach all files is asked only where the grant has it: never more than
        // was granted.
        let now = self.state.get();
        self.tokens.set_scope(scopes.for_grant(now.mode == Mode::ReadWrite, now.all_files_consent == all_files_consent::AllFilesConsent::Given));
    }

    /// A token asked for with `asked` turned out valid for `granted` (`docs/design/accounts.md` §10):
    /// recorded, and the mode worked out again. The token manager calls this after every
    /// refresh, with its refresh lock held.
    fn note_granted(&self, asked: &str, granted: &str) {
        self.record_granted(asked, granted);
        self.recompute_mode();
    }

    /// Keeps what a token may be used for in the state and in `account.json`: what it was
    /// granted, but never more than was asked for. A read-only request answered
    /// with a token that can write — consent Microsoft still holds — is logged, shown in
    /// `LastError`, and used to read only; `TokenExport` hands such a token to nobody.
    fn record_granted(&self, asked: &str, granted: &str) {
        let is_read_only = self.scopes().is_read_only;
        let wider = is_read_only(asked) && !is_read_only(granted);
        let usable = if wider { asked } else { granted };
        if wider {
            tracing::warn!(
                "account {:?}: a request for {asked:?} was answered with a token valid for {granted:?}; it is used to read only",
                self.id
            );
        }
        let mut changed = false;
        self.state.update(|s| {
            s.wider_grant = if wider { granted.to_owned() } else { String::new() };
            if s.granted_scopes != usable {
                s.granted_scopes = usable.to_owned();
                changed = true;
            }
        });
        if changed {
            self.save_cache(|info| info.granted_scopes = usable.to_owned());
        }
    }

    /// A folder's cycle saw the account's token reach `drive`, which is not the drive the folder
    /// was listed from: recorded, and the mode worked out again, so that a
    /// read-write account turns read-only rather than writing on as before.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) fn drive_seen(&self, drive: &str) {
        self.record_live_drive(drive);
        self.recompute_mode();
    }

    /// The account's token was seen to reach `drive` (`GET /me/drive`): kept in the state and
    /// in `account.json`. The mode is the caller's to work out again.
    fn record_live_drive(&self, drive: &str) {
        let mut changed = false;
        self.state.update(|s| {
            if s.live_drive != drive {
                s.live_drive = drive.to_owned();
                changed = true;
            }
        });
        if changed {
            self.save_cache(|info| info.drive_id = drive.to_owned());
        }
    }

    /// One read-modify-write of `account.json`, under its lock.
    fn save_cache(&self, change: impl FnOnce(&mut AccountInfo)) {
        let _cache = crate::panic::lock(&self.cache_lock);
        let mut info = crate::account::cache::load(&self.cache).unwrap_or_default();
        change(&mut info);
        if let Err(e) = crate::account::cache::save(&self.cache, &info) {
            tracing::warn!("cannot write the account cache: {e}");
        }
    }

    fn siblings(&self) -> Option<Arc<Siblings>> {
        crate::panic::lock(&self.siblings).clone()
    }

    /// The start's, in place of [`startup`](Self::startup), while the Secret Service
    /// `config.toml` names is not on the bus: the account waits for it, and nothing is asked
    /// of the store (`SignInState::WaitingForSecretService`, `docs/design/accounts.md` §9.1).
    /// Its name, email and quota are the account cache's meanwhile, which needs no store.
    /// `startup` ends the wait once the store is there.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn wait_for_secret_service(&self) {
        let cached = crate::account::cache::load(&self.cache);
        self.state.update(|s| {
            if s.state == SignInState::SignedOut {
                s.state = SignInState::WaitingForSecretService;
                if let Some(info) = &cached {
                    apply_info(s, info);
                }
            }
        });
    }

    /// Refused while the account waits for the Secret Service: what is asked needs the
    /// sign-in, which only the store holds. The sentence is the refusal's.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) fn refuse_while_waiting(&self) -> Result<(), String> {
        match self.state.get().state {
            SignInState::WaitingForSecretService => Err(WAITING_FOR_SECRET_SERVICE.to_owned()),
            _ => Ok(()),
        }
    }

    /// Whether the account was signed in when the daemon last knew: its cache, which a sign-in
    /// writes and a sign-out removes, is there.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) fn was_signed_in(&self) -> bool {
        crate::account::cache::load(&self.cache).is_some()
    }

    /// The start's, in place of [`startup`](Self::startup), while the Secret Service has no
    /// default collection, for an account that [`was_signed_in`](Self::was_signed_in): its
    /// restore waits for the collection that may keep its sign-in, and it is shown signed out
    /// meanwhile, as with no sign-in kept, with nothing of its cache; the cache stays for the
    /// restore (`docs/design/accounts.md` §9.1). One that waited for the store itself waits no
    /// more. A sign-in goes on as for any account signed out.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) fn defer_restore(&self) {
        self.state.update(|s| {
            if s.state == SignInState::WaitingForSecretService {
                s.state = SignInState::SignedOut;
                s.clear_account();
            }
        });
    }

    /// Restores the session from the secret store (existence check only) and the account cache:
    /// at a start, and when the Secret Service an account waited for is there
    /// ([`wait_for_secret_service`](Self::wait_for_secret_service)), which this ends. Nothing is
    /// asked while `config.toml` names a store this version does not know: the account stays
    /// signed out, and `Accounts.LastError` says why (`docs/design/accounts.md` §9).
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn startup(self: &Arc<Self>) {
        if self.config.secret_store().kind().is_none() {
            return;
        }
        // An account that waited and is not signed in after all: what the cache showed of it
        // goes with the wait.
        let ended_wait = |s: &mut AccountSnapshot| {
            if s.state == SignInState::WaitingForSecretService {
                s.state = SignInState::SignedOut;
                s.clear_account();
            }
        };
        match self.secrets.exists().await {
            Ok(true) => {
                let cached = crate::account::cache::load(&self.cache);
                if let Some(info) = &cached {
                    self.secrets.describe(&info.email);
                }
                // Conditional: a sign-in started in the window between claiming the bus
                // name and this call (D-Bus activation) must not be clobbered back to
                // `SignedIn` by a secret store check that predates it. The cached info is still
                // published either way, atomically with the (possibly no-op) transition.
                self.update_with_mode(|s| {
                    if matches!(s.state, SignInState::SignedOut | SignInState::WaitingForSecretService) {
                        s.state = SignInState::SignedIn;
                    }
                    if let Some(info) = &cached {
                        apply_info(s, info);
                        // What the last token was valid for decides whether a read-write
                        // account's first refresh may ask for Files.ReadWrite again
                        // (`docs/design/accounts.md` §10). Nothing granted: read-only.
                        s.granted_scopes = info.granted_scopes.clone();
                        // And the drive the token reached, which must be the one
                        // config.toml records.
                        s.live_drive = info.drive_id.clone();
                        // And its kind, which decides whether the consent to reach all files
                        // is asked at the first refresh.
                        s.account_kind = k1drive_cloud::AccountKind::parse(&info.account_kind);
                    }
                });
                let this = Arc::clone(self);
                crate::task_start::task(async move { this.refresh_account_info().await });
            }
            Ok(false) => {
                crate::account::cache::remove(&self.cache);
                self.state.update(ended_wait);
            }
            Err(e) => self.state.update(|s| {
                ended_wait(s);
                s.set_error(AccountTrouble::Token { detail: e.to_string() });
            }),
        }
    }

    /// `Account.SetLabel`: the rules of `config::check_label`, `InvalidLabel` otherwise. The
    /// lines from now on name the account by its new label.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn set_label(&self, label: &str) -> Result<(), AccountError> {
        let label = self.config.set_label(&self.id, label)?;
        self.span.record("label", label.as_str());
        self.state.update(|s| s.label = label);
        Ok(())
    }

    /// The account as a refusal names it: its email, or its label while there is none.
    fn who(&self) -> String {
        let s = self.state.get();
        if s.email.is_empty() {
            format!("'{}'", s.label)
        } else {
            s.email
        }
    }
}

/// The accounts of one daemon, as the identity guard sees them (`docs/design/accounts.md` §6.2): a sign-in
/// compares its drive with every other account's.
#[derive(Default)]
pub struct Siblings(std::sync::Mutex<Vec<Weak<AccountService>>>);

impl Siblings {
    /// Every one of them the guard cannot tell apart from a drive, by id
    /// ([`sign_in::settle`]): for a sign-in that belongs to none of them (`Accounts.SignIn`).
    pub async fn settle(&self) -> Vec<AccountId> {
        let all = crate::panic::lock(&self.0).iter().filter_map(Weak::upgrade).collect();
        sign_in::settle(all).await
    }

    /// `account` is one of them from now on.
    pub fn add(self: &Arc<Self>, account: &Arc<AccountService>) {
        crate::panic::lock(&self.0).push(Arc::downgrade(account));
        *crate::panic::lock(&account.siblings) = Some(Arc::clone(self));
    }

    /// Account `id` is not one of them any more.
    pub fn remove(&self, id: &AccountId) {
        crate::panic::lock(&self.0).retain(|a| a.upgrade().is_some_and(|a| a.id != *id));
    }

    fn others(&self, id: &AccountId) -> Vec<Arc<AccountService>> {
        crate::panic::lock(&self.0).iter().filter_map(Weak::upgrade).filter(|a| a.id != *id).collect()
    }
}

fn apply_info(s: &mut AccountSnapshot, info: &AccountInfo) {
    s.display_name = info.display_name.clone();
    s.email = info.email.clone();
    s.quota = info.quota.clone();
}

/// What keeps the account's quota across restarts: at every read, its figures into `account.json` (`cache`, under `lock`), while the account is signed in — a read
/// that lands after a sign-out, which deletes the file, writes nothing.
fn keep_quota(cache: PathBuf, lock: Arc<std::sync::Mutex<()>>) -> crate::account::quota::Keep {
    Arc::new(move |s: &AccountSnapshot| {
        if s.state != SignInState::SignedIn {
            return;
        }
        let _cache = crate::panic::lock(&lock);
        let mut info = crate::account::cache::load(&cache).unwrap_or_default();
        info.quota = s.quota.clone();
        if let Err(e) = crate::account::cache::save(&cache, &info) {
            tracing::warn!("cannot write the account cache: {e}");
        }
    })
}

/// What a retired account answers a sign-in.
const RETIRED: &str = "this account is being removed";

/// What a change of app registration is refused with for an account of a service that has none.
const NO_APP_REGISTRATION: &str = "a Nextcloud account has no app registration";

/// What a change of a Google Drive account's app registration by `SetAppRegistration` is
/// refused with.
const GOOGLE_REGISTRATION_CHANGE: &str = "a Google Drive account's app registration is its client ID and client secret: change it with SetAppRegistrationWithSecret";

/// What a change of a OneDrive account's app registration by `SetAppRegistrationWithSecret` is
/// refused with.
const ONEDRIVE_REGISTRATION_CHANGE: &str = "a OneDrive account's app registration is a client ID and a tenant, with no secret: change it with SetAppRegistration";

/// What a sign-in of an account whose app registration's secret is not in the secret store is
/// refused with.
const NO_CLIENT_SECRET_KEPT: &str = "the client secret of this account's app registration is not in the secret store (a change of the secret store does not move it): change the app registration, giving its client ID and secret again";
