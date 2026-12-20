use super::*;

/// What the identity guard refuses whichever account signs in (`docs/design/accounts.md` §6.2): a drive that an
/// account other than `me` has, and a drive that one of `unsettled` — the others that may
/// be this drive without saying so ([`settle`]) — cannot be told apart from.
fn drive_is_free(config: &Config, me: Option<&AccountId>, drive: &DriveId, unsettled: &[AccountId]) -> Result<(), Refused> {
    if let Some(other) = config.find_account_with_drive(drive, me) {
        return Err(Refused::AlreadyConnected { id: other.id.clone(), label: other.label.clone() });
    }
    if config.accounts.iter().any(|a| Some(&a.id) != me && a.drive_id.is_none() && unsettled.contains(&a.id)) {
        return Err(Refused::NotToldApart);
    }
    Ok(())
}

/// What the browser reads when a sign-in went through: as `email` when the service said it.
pub(crate) fn signed_in_sentence(email: Option<&str>) -> String {
    match email.filter(|email| !email.is_empty()) {
        Some(email) => format!("Signed in as {email}."),
        None => "Signed in.".into(),
    }
}

/// What the sign-in of a new account asks Microsoft for, and the mode `config.toml` records
/// for it, by the mode the person chose as they added it (`docs/design/writes.md`
/// §2.1). Which mode it then runs in is its token's to say, as for any account
/// ([`AccountService::recompute_mode`]): a read-write account whose sign-in granted no writes
/// runs read-only, and `LastError` says why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NewAccountAccess {
    /// The scope of the authorization and of the code exchange.
    pub(crate) scope: &'static str,
    /// The mode written in the account's entry.
    pub(crate) mode: Mode,
}

/// The [`NewAccountAccess`] of the mode `chosen`, for an account of `service`.
pub(crate) fn new_account_access(service: CloudService, chosen: Mode) -> NewAccountAccess {
    NewAccountAccess { scope: access_scopes(service).for_mode(chosen == Mode::ReadWrite), mode: chosen }
}

/// What a new account signs in with: its service and its app registration, with the
/// registration's secret where the service has one. The secret goes to the secret store once
/// the account is made, and nowhere else; so this has no `Debug`.
#[derive(Clone)]
pub(crate) struct NewAccountRegistration {
    pub(crate) service: CloudService,
    pub(crate) registration: AppRegistration,
    pub(crate) client_secret: Option<String>,
    /// The person's own server, where the service has one: a Nextcloud account's.
    pub(crate) server: Option<crate::cloud_service::ServerAddress>,
}

impl NewAccountRegistration {
    /// A OneDrive account's: `Accounts.SignIn`'s.
    pub(crate) fn onedrive(registration: AppRegistration) -> Self {
        Self { service: CloudService::OneDrive, registration, client_secret: None, server: None }
    }

    /// An account at the Nextcloud server `server`: `Accounts.SignInToServer`'s.
    pub(crate) fn nextcloud(server: crate::cloud_service::ServerAddress) -> Self {
        Self { service: CloudService::Nextcloud, registration: AppRegistration::BuiltIn, client_secret: None, server: Some(server) }
    }
}

/// What a client ID that is not Google's is refused with.
pub const INVALID_GOOGLE_CLIENT_ID: &str = "invalid client ID: Google's ends in .apps.googleusercontent.com";

/// What an app registration with no secret is refused with.
pub const NO_CLIENT_SECRET: &str = "the client secret is empty: Google Cloud's console shows it when the client is made";

/// The app registration of `client_id` and `client_secret` for an account of the service
/// called `service`, one whose app registration is the person's own alone
/// (`Accounts.SignInToService`, `Account.SetAppRegistrationWithSecret`). `Err` is the sentence
/// `InvalidArgs` says, of the first problem.
pub(crate) fn own_registration(service: &str, client_id: &str, client_secret: &str) -> Result<NewAccountRegistration, String> {
    let Some(service) = CloudService::from_word(service) else {
        return Err(format!("{service:?} is no cloud service K1Drive knows"));
    };
    match service {
        CloudService::OneDrive => Err("a OneDrive account is added with Accounts.SignIn, and its app registration changed with Account.SetAppRegistration".into()),
        CloudService::Nextcloud => Err("a Nextcloud account is added with Accounts.SignInToServer".into()),
        CloudService::GoogleDrive => {
            let (client_id, client_secret) = k1drive_dbus::app_registration::check_google_registration(client_id, client_secret).map_err(|problems| {
                match problems[0] {
                    k1drive_dbus::app_registration::GoogleRegistrationProblem::ClientIdNotGoogles => INVALID_GOOGLE_CLIENT_ID,
                    k1drive_dbus::app_registration::GoogleRegistrationProblem::NoClientSecret => NO_CLIENT_SECRET,
                }
                .to_owned()
            })?;
            let registration = AppRegistration::Own { client_id: client_id.to_owned(), tenant: crate::config::Tenant::Common };
            Ok(NewAccountRegistration { service, registration, client_secret: Some(client_secret.to_owned()), server: None })
        }
    }
}

/// The identity guard for a sign-in that belongs to no account yet (`Accounts.SignIn`),
/// and the account it allows, in one change of `config` — so one `ConfigStore` update, as
/// [`AccountService::claim`] is: when no other account has `drive`, a new account after
/// every other, under a fresh id, with the drive, the `email` as its `login_hint`, the service
/// and the app registration or the server it signed in with (`new`), the `mode` chosen for it, and its label
/// ([`crate::config::signed_in_label`]). `Err` says why the sign-in is refused, and nothing was added.
pub fn claim_new(
    config: &mut Config,
    drive: &DriveId,
    email: Option<&str>,
    new: &NewAccountRegistration,
    mode: Mode,
    unsettled: &[AccountId],
) -> Result<AccountConfig, Refused> {
    drive_is_free(config, None, drive, unsettled)?;
    let id = AccountId::fresh(config.accounts.iter().map(|a| &a.id));
    let label = crate::config::signed_in_label(config, &id, email);
    let mut account = AccountConfig::new(id, label);
    account.drive_id = Some(drive.clone());
    account.mode = mode;
    account.service = new.service;
    account.set_app_registration(&new.registration);
    if let Some(server) = &new.server {
        account.server = server.as_url().to_string();
    }
    if let Some(email) = email.filter(|email| !email.is_empty()) {
        account.login_hint = email.to_owned();
    }
    config.accounts.push(account.clone());
    Ok(account)
}

/// Of `accounts`, those the guard cannot tell apart from a drive (§6.2), by id: those with
/// no drive recorded that may be signed in to one — signed in, or holding a refresh token
/// they have not used yet (a secret store that did not answer at startup leaves an account signed
/// out with its token still stored). Each is asked for its drive first, and is left out
/// once it has one.
pub(super) async fn settle(accounts: Vec<Arc<AccountService>>) -> Vec<AccountId> {
    let mut unsettled = Vec::new();
    for other in accounts {
        if other.recorded_drive().is_some() {
            continue;
        }
        let signed_in = other.state.get().state == SignInState::SignedIn;
        if !signed_in && matches!(other.secrets.exists().await, Ok(false)) {
            continue;
        }
        if let Err(e) = other.learn_drive().await {
            tracing::warn!("cannot learn the drive of account {:?}: {e}", other.id);
        }
        if other.recorded_drive().is_none() {
            unsettled.push(other.id.clone());
        }
    }
    unsettled
}

impl AccountService {
    /// Starts a sign-in in the browser and returns the URL the user must open in a browser
    /// ([`begin`](Self::begin)).
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn begin_sign_in(self: &Arc<Self>) -> Result<String, AccountError> {
        self.begin(async |oauth| self.start_in_browser(oauth).await).await
    }

    /// Starts a sign-in with a device code and returns the code, where to enter it and how
    /// long it works ([`begin`](Self::begin)): it ends as [`begin_sign_in`](Self::begin_sign_in)'s
    /// does.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn begin_sign_in_with_device_code(self: &Arc<Self>) -> Result<UserCode, AccountError> {
        self.offers_device_code().map_err(AccountError::Failed)?;
        self.begin(async |oauth| Self::start_with_device_code(oauth).await).await
    }

    /// Starts a sign-in with `start` — in the browser or with a device code — and returns
    /// what it gave to tell the user.
    ///
    /// The start is one step under the session lock: the state becomes `signing-in`, the
    /// generation is bumped and the cancel channel becomes this attempt's, with nothing of a
    /// cancel or a sign-out in between. So an attempt is live only while the account shows
    /// `signing-in`, and whatever ends that state ends the attempt. A start that is refused
    /// leaves the state as it was; one that `start` cannot make says why in `LastError`.
    ///
    /// What can be refused without the lock is refused before it is taken: the lock is held
    /// across a prompt of the secret store (a commit) and across a refresh in flight (a sign-out), and an
    /// account that is signed in or signing in answers `Busy` at once, not after them. The
    /// same is asked again under the lock, which is what decides. A device code is asked of
    /// Microsoft under it: a cancel or a sign-out meanwhile waits for that answer.
    async fn begin<A>(
        self: &Arc<Self>,
        start: impl AsyncFnOnce(OAuthClient) -> Result<(Attempt, A), SignInFailure>,
    ) -> Result<A, AccountError> {
        self.may_begin_sign_in()?;
        self.refuse_while_waiting().map_err(AccountError::Failed)?;
        if self.state.get().state != SignInState::SignedOut {
            return Err(AccountError::Busy);
        }
        // Read before the lock: the secret store may prompt the user to unlock it.
        let client_secret = self.kept_client_secret().await.map_err(AccountError::Failed)?;
        let mut session = self.session.lock().await;
        // Asked again under the lock: a removal's sign-out, a sign-in or a restored session
        // that came first leaves no attempt behind.
        let registration = self.may_begin_sign_in()?;
        if !self.state.try_transition(SignInState::SignedOut, SignInState::SigningIn) {
            return Err(AccountError::Busy);
        }
        self.state.update(|s| s.clear_error());
        // A read-write account signing in again asks for Files.ReadWrite again (§10).
        let (attempt, told) = match start(self.oauth_client(&registration, self.sign_in_scope(), client_secret)).await {
            Ok(started) => started,
            Err(failure) => {
                let trouble = AccountTrouble::SignIn(Refused::Failed(failure));
                let message = trouble.said(self.service).to_string();
                self.state.update(|s| {
                    s.state = SignInState::SignedOut;
                    s.set_error(trouble);
                });
                return Err(AccountError::Failed(message));
            }
        };
        let (cancel_tx, cancel_rx) = oneshot::channel();
        session.generation += 1;
        session.cancel = Some(cancel_tx);
        let generation = session.generation;
        drop(session);
        let attempt = SignInAttempt { attempt, cancel: cancel_rx, generation };
        let this = Arc::clone(self);
        crate::task_start::task(async move { this.finish_sign_in(attempt).await });
        Ok(told)
    }

    /// An attempt in the browser with `oauth`, and the URL to open ([`authorize_url`](Self::authorize_url)),
    /// or the page of the person's own server.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(super) async fn start_in_browser(&self, oauth: OAuthClient) -> Result<(Attempt, String), SignInFailure> {
        if self.service.signs_in_with_password() {
            let attempt = attempt::ServerAttempt::begin(oauth, &self.endpoints, &self.http).await?;
            let page = attempt.page();
            return Ok((attempt.into(), page));
        }
        let browser = BrowserAttempt::bind(oauth, self.service).await?;
        let url = self.authorize_url(&browser);
        Ok((browser.into(), url))
    }

    /// An attempt with a device code from Microsoft for `oauth`, and the code. It cannot be
    /// pinned to an account, as a sign-in in the browser is: the drive it reaches is checked
    /// once it is made, as for every sign-in.
    pub(super) async fn start_with_device_code(oauth: OAuthClient) -> Result<(Attempt, UserCode), SignInFailure> {
        let attempt = DeviceCodeAttempt::request(oauth).await?;
        let code = attempt.user_code();
        Ok((attempt.into(), code))
    }

    /// What refuses a sign-in whatever the state is; otherwise the app registration the
    /// sign-in uses. Changes nothing.
    fn may_begin_sign_in(&self) -> Result<AppRegistration, AccountError> {
        if self.is_retired() {
            return Err(AccountError::Failed(RETIRED.into()));
        }
        Ok(self.state.get().registration)
    }

    /// The authorization URL of the attempt `browser`: Microsoft's account picker for a
    /// read-only sign-in, so that any account can be chosen; pinned to this account whenever it
    /// asks for `Files.ReadWrite` or for the consent to reach all files — its password asked for
    /// again, with its email filled in when it is known: from the state, `account.json`, or —
    /// after a sign-out, which forgets both — the `login_hint` `config.toml` keeps.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(super) fn authorize_url(&self, browser: &BrowserAttempt) -> String {
        let all_files = self.scopes().all_files.as_ref().map(|all_files| all_files.read_only);
        if !(self.scopes().grants_writes)(browser.scope()) && all_files != Some(browser.scope()) {
            return browser.picker_url();
        }
        let email = [
            Some(self.state.get().email),
            crate::account::cache::load(&self.cache).map(|info| info.email),
            self.config.account(&self.id).map(|account| account.login_hint),
        ]
        .into_iter()
        .flatten()
        .find(|email| !email.is_empty());
        browser.oauth.pinned_authorize_url(&browser.redirect_uri, &browser.pkce, &browser.csrf, email.as_deref()).to_string()
    }

    /// Stops waiting for the browser and returns to `signed-out` with no `LastError`,
    /// whether the browser has answered yet or not. If a callback already arrived and is
    /// being exchanged, that exchange is left to finish but its result is discarded: this
    /// bumps the generation, so the exchange's eventual commit sees itself superseded.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn cancel_sign_in(&self) {
        let mut session = self.session.lock().await;
        session.generation += 1;
        if let Some(cancel) = session.cancel.take() {
            let _ = cancel.send(());
        }
        self.state.update(|s| {
            if s.state == SignInState::SigningIn {
                s.state = SignInState::SignedOut;
                s.clear_error();
            }
        });
    }

    /// `Accounts.Remove`'s sign-out: the account retired first, so that no sign-in is
    /// begun or stored from then on — one under way is superseded by the sign-out, and one
    /// whose exchange ends later finds the account retired — then signed out as
    /// [`sign_out`](Self::sign_out) signs out.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn retire(&self) -> Result<(), AccountError> {
        self.retired.store(true, std::sync::atomic::Ordering::SeqCst);
        self.sign_out().await?;
        // The app registration's secret goes with the account: a sign-out keeps it, for the
        // next sign-in.
        self.secrets.delete_client_secret().await.map_err(|e| AccountError::Failed(e.to_string()))
    }

    /// Takes [`retire`](Self::retire) back, for an `Accounts.Remove` that failed: the
    /// account stays, so it signs in and changes its mode again. What `retire` did stays
    /// done: a sign-in that was under way is given up, and a sign-in that was deleted is
    /// gone.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) fn unretire(&self) {
        self.retired.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(super) fn is_retired(&self) -> bool {
        self.retired.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Signs the account out: a sign-in under way is given up, the refresh token deleted,
    /// the cached name and quota forgotten.
    ///
    /// When the secret store refuses the delete, this fails and the token stays. An account that
    /// was signed in stays signed in, as it was. One that was signing in is `signed-out` by
    /// then, its attempt given up: that does not wait for the secret store.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn sign_out(&self) -> Result<(), AccountError> {
        self.refuse_while_waiting().map_err(AccountError::Failed)?;
        let _session = self.give_up_sign_in().await;
        // Takes TokenManager's own lock, so an in-flight access-token refresh commits its
        // rotated refresh token to the secret store before this deletes it.
        self.tokens.forget().await.map_err(|e| AccountError::Failed(e.to_string()))?;
        self.forget_session();
        Ok(())
    }

    /// Signs the account out here alone, as [`sign_out`](Self::sign_out) does, and leaves its
    /// refresh token in the secret store, for the caller to delete: a switch of the secret
    /// store, which deletes it by name from the store it leaves (`docs/design/accounts.md` §9).
    /// Asks no secret store, so it cannot fail; a refresh in flight has stored its rotated
    /// token when this returns.
    ///
    /// The account stays held until the caller drops what this returns: no sign-in stores its
    /// token and no refresh starts meanwhile, so neither puts one in the store being left
    /// after the caller has chosen the other, nor reads one there and stores the next in the other.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn sign_out_here(&self) -> SignedOutHere<'_> {
        let session = self.give_up_sign_in().await;
        let refreshing = self.tokens.forget_cached().await;
        self.forget_session();
        SignedOutHere { _session: session, _refreshing: refreshing }
    }

    /// The first half of a sign-out: the session's lock, taken and returned for the whole
    /// sign-out, and a sign-in under way given up. The lock supersedes any in-flight sign-in
    /// attempt, and makes the sign-out mutually exclusive with `refresh_account_info`'s
    /// cache-save-and-apply step, so neither a stale sign-in nor a stale refresh can resurrect
    /// state afterwards.
    async fn give_up_sign_in(&self) -> tokio::sync::MutexGuard<'_, Session> {
        let mut session = self.session.lock().await;
        session.generation += 1;
        if let Some(cancel) = session.cancel.take() {
            let _ = cancel.send(());
        }
        // The attempt is over whatever the secret store answers next: an account never shows
        // `signing-in` with no attempt behind it.
        self.state.update(|s| {
            if s.state == SignInState::SigningIn {
                s.state = SignInState::SignedOut;
                s.clear_error();
            }
        });
        session
    }

    /// The last half of a sign-out, with the session's lock held: the cached name and quota
    /// forgotten, and the account signed out.
    fn forget_session(&self) {
        crate::account::cache::remove(&self.cache);
        // Nothing is granted any more: read-only until the next sign-in, which asks for the
        // mode config.toml keeps; said with the sign-out.
        self.update_with_mode(|s| {
            s.state = SignInState::SignedOut;
            s.clear_error();
            s.clear_account();
        });
    }

    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn refresh_account_info(&self) {
        if self.state.get().state != SignInState::SignedIn {
            return;
        }
        // The token is asked first, so that what its trouble says is set here; the drive asks
        // for the same token, and a token the cloud rejects (its lifetime elapsed across a
        // suspend, which `Instant`-based expiry cannot see coming) it renews once itself.
        if self.token_for_refresh().await.is_err() {
            return;
        }
        let drive = &self.drive;
        // The account is signed in and syncs whatever is said of its quota: one that cannot be
        // read leaves the last one shown, and a later read brings it. A sign-out it met is the
        // account's, as in the other two.
        let quota = async {
            match drive.read_quota().await {
                Ok(quota) => Ok(Some(quota)),
                Err(k1drive_cloud::CloudError::SignedOut) => Err(k1drive_cloud::CloudError::SignedOut),
                Err(error) => {
                    tracing::warn!("cannot read the account's quota: {error}");
                    Ok(None)
                }
            }
        };
        let (identity, drive, quota) = match tokio::try_join!(drive.read_identity(), drive.read_drive_id(), quota) {
            Ok(read) => read,
            // The token was rejected and could not be renewed. A renewal that signed the account
            // out said why itself (`SESSION_EXPIRED`), and that stays; while it is still signed
            // in, the token is asked again, so that what its trouble says is set as at the
            // start, a lost secret a sign-out.
            Err(k1drive_cloud::CloudError::SignedOut) if self.state.get().state != SignInState::SignedIn => return,
            Err(k1drive_cloud::CloudError::SignedOut) if self.token_for_refresh().await.is_err() => return,
            Err(e) => {
                self.state.update(|s| s.set_error(AccountTrouble::ProfileNotRead { detail: e.to_string() }));
                return;
            }
        };
        let (display_name, email) = (identity.display_name, identity.address);
        // A kind the service did not say now leaves the one it said before.
        let kind = identity.kind;
        // Same lock `sign_out` holds for its whole call: if a sign-out is in progress (or
        // ran to completion while the reads above were in flight), either this waits
        // until it is done and then sees `SignedOut` below, or it beats a sign-out that is
        // still waiting for this lock.
        let _session = self.session.lock().await;
        if self.state.get().state != SignInState::SignedIn {
            return;
        }
        // The drive comes with the quota (§6.1): an account that has none recorded yet
        // records it now.
        if let Err(e) = self.record_drive(&drive) {
            tracing::warn!("cannot record the drive of account {:?}: {e}", self.id);
        }
        self.secrets.describe(&email);
        // The granted scopes as the last refresh left them, and the drive the token was just
        // seen to reach, kept beside the name; the quota is kept by its own read, below.
        let granted_scopes = self.state.get().granted_scopes;
        self.save_cache(|info| {
            info.display_name = display_name.clone();
            info.email = email.clone();
            info.fetched_at = u64::try_from(crate::clock::unix_now()).unwrap_or(0);
            info.granted_scopes = granted_scopes;
            info.drive_id = drive.as_str().to_owned();
            if let Some(kind) = kind {
                info.account_kind = kind.as_str().to_owned();
            }
        });
        let mut signed_in = false;
        // Says again, with the name, why a read-write account runs read-only, if it does: the
        // drive may have just been recorded, or be another than config.toml's, and clearing the
        // error cleared the reason. A drive that is not the recorded one turns a read-write
        // account read-only.
        self.update_with_mode(|s| {
            if s.state == SignInState::SignedIn {
                signed_in = true;
                s.display_name = display_name.clone();
                s.email = email.clone();
                s.live_drive = drive.as_str().to_owned();
                s.account_kind = kind.or(s.account_kind);
                s.clear_error();
            }
        });
        // One quota for the account: this read is the one `QuotaRemaining` shows, and the one
        // the uploads' space check next uses when it may reuse a read.
        let Some(quota) = quota else { return };
        if signed_in {
            self.quota.read(&quota);
        }
        // The folder's upload queue decides by the quota just read whether the cloud is still full.
        let uploads = crate::panic::lock(&self.uploads).as_ref().and_then(Weak::upgrade);
        if let Some(uploads) = uploads {
            uploads.quota_read(&quota);
        }
    }

    /// The drive recorded for this account, if one is.
    fn recorded_drive(&self) -> Option<DriveId> {
        self.config.account(&self.id).and_then(|a| a.drive_id)
    }

    /// Records `drive` as this account's when it has none yet; the drive recorded.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(super) fn record_drive(&self, drive: &DriveId) -> Result<DriveId, String> {
        let recorded = self.config.record_drive(&self.id, drive).map_err(|e| e.to_string())?;
        if recorded != *drive {
            tracing::warn!(
                "account {:?} is signed in to drive {}, but drive {} is recorded for it",
                self.id,
                drive.as_str(),
                recorded.as_str()
            );
        }
        Ok(recorded)
    }

    /// Asks the cloud which drive this account is, and records it if none is recorded yet
    /// (§6.2: asked by another account's sign-in). The drive recorded.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn learn_drive(&self) -> Result<DriveId, String> {
        let drive = self.drive.read_drive_id().await.map_err(|e| e.to_string())?;
        self.record_drive(&drive)
    }

    /// Gets an access token for `refresh_account_info`, reconciling the visible state with
    /// what [`TokenManager::access_token`] found. Returns `Err(())` once the state (and, for
    /// a transient failure, `LastError`) has been dealt with, or there is nothing further to
    /// do because the token manager already handled it.
    async fn token_for_refresh(&self) -> Result<String, ()> {
        match self.tokens.access_token().await {
            Ok(token) => Ok(token),
            Err(AuthError::Unreachable(message) | AuthError::Transient(message)) => {
                self.state.update(|s| s.set_error(AccountTrouble::ProfileNotRead { detail: message }));
                Err(())
            }
            // Store locked: the token manager already set `LastError` and the state is
            // still `SignedIn`, so a later unlock lets a retry succeed without user action.
            Err(AuthError::Locked) => Err(()),
            // `SignedOut` covers two different situations in the token manager:
            //   - invalid_grant: it already moved the state to `SignedOut` with
            //     `SESSION_EXPIRED`. The `still signed-in` guard below then does nothing,
            //     leaving that message alone.
            //   - no refresh token in the secret store: the state was never touched, so it is
            //     still `SignedIn` here even though there is no way to actually refresh
            //     anything; that is the "signed in with a lost secret" bug this guards
            //     against.
            Err(AuthError::SignedOut) => {
                self.state.update(|s| {
                    if s.state == SignInState::SignedIn {
                        s.set_error(AccountTrouble::StoredSignInLost);
                        s.state = SignInState::SignedOut;
                        s.clear_account();
                    }
                });
                Err(())
            }
        }
    }

    async fn finish_sign_in(&self, attempt: SignInAttempt) {
        let (generation, asked) = (attempt.generation, attempt.attempt.scope());
        match self.complete_sign_in(attempt).await {
            Ok((tokens, browser)) => self.commit_sign_in(generation, asked, tokens, browser).await,
            Err(failure) => self.abort_sign_in(generation, Refused::Failed(failure), None).await,
        }
    }

    /// Waits for the tokens — the browser and the exchange of its code, or the polls of a
    /// device code — without touching shared state: the caller decides whether the result
    /// still applies. The browser's request comes with them, still unanswered.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(super) async fn complete_sign_in(&self, attempt: SignInAttempt) -> Result<(TokenResponse, Option<Answer>), SignInFailure> {
        attempt.attempt.tokens(self.sign_in_timeout, attempt.cancel).await
    }

    /// The other accounts the guard cannot tell apart from this drive ([`settle`]).
    async fn settle_siblings(&self) -> Vec<AccountId> {
        settle(self.siblings().map(|s| s.others(&self.id)).unwrap_or_default()).await
    }

    /// The identity guard's check and record (§6.2), in one `ConfigStore` update so that two
    /// sign-ins cannot pass it together: this slot is one drive, and a drive is one slot.
    /// `unsettled` are the other accounts that may be this drive without saying so
    /// ([`settle_siblings`](Self::settle_siblings)). `Err` says why the sign-in is refused;
    /// `Ok(true)` when the drive was recorded now, which [`unclaim`](Self::unclaim) undoes
    /// if the sign-in fails after all. The email the sign-in found, when there is one, is kept
    /// as the account's `login_hint` in the same write.
    fn claim(&self, drive: &DriveId, email: Option<&str>, unsettled: &[AccountId]) -> Result<bool, Refused> {
        let who = self.who();
        self.config.update(|config| -> Result<bool, Refused> {
            let mine = config.account(&self.id).ok_or(Refused::Removed)?;
            if mine.drive_id.as_ref().is_some_and(|recorded| recorded != drive) {
                return Err(Refused::OtherAccount { who: who.clone() });
            }
            drive_is_free(config, Some(&self.id), drive, unsettled)?;
            let mine = config.account_mut(&self.id).expect("found above");
            let recorded = mine.drive_id.is_none();
            mine.drive_id = Some(drive.clone());
            if let Some(email) = email.filter(|email| !email.is_empty()) {
                mine.login_hint = email.to_owned();
            }
            Ok(recorded)
        })
    }

    /// Takes back a drive [`claim`](Self::claim) recorded for a sign-in that then failed:
    /// a failed sign-in stores nothing (§6.2), and a slot that was never signed in must not
    /// keep the identity of the account it tried.
    fn unclaim(&self, drive: &DriveId) {
        let taken_back = self.config.update_account(&self.id, |account| {
            if account.drive_id.as_ref() == Some(drive) {
                account.drive_id = None;
            }
            Ok::<_, ConfigError>(())
        });
        if let Err(e) = taken_back {
            tracing::warn!("cannot take the drive of a failed sign-in back out of config.toml: {e}");
        }
    }

    /// Stores the refresh token and marks the session signed in, but only if `generation`
    /// is still the current attempt and the account still shows `signing-in`, and only once
    /// the identity guard (§6.2) has let this drive into this slot. Otherwise (a cancel or a
    /// sign-out ran first, a newer `begin_sign_in` superseded this one, something else ended
    /// the `signing-in` state, or the guard refused) the tokens are discarded
    /// without ever touching Secret Service. The guard is fail-closed: a drive that cannot
    /// be asked for refuses the sign-in too.
    ///
    /// `browser`, a sign-in in the browser's, is told what came of it: signed in, or the
    /// sentence `LastError` gets. A sign-in that is dropped says nothing, and the browser reads
    /// to look at K1Drive.
    async fn commit_sign_in(&self, generation: u64, asked: &'static str, tokens: TokenResponse, browser: Option<Answer>) {
        let signed_in = match attempt::confirm(tokens, self.service, &self.endpoints, &self.http).await {
            Ok(signed_in) => signed_in,
            Err(failure) => {
                self.abort_sign_in(generation, Refused::Failed(failure), browser).await;
                return;
            }
        };
        let identity = &signed_in.identity;
        let unsettled = self.settle_siblings().await;
        let session = self.session.lock().await;
        // A retired account (`Accounts.Remove`) stores nothing, whatever the browser said.
        if session.generation != generation || self.is_retired() {
            return;
        }
        // Nor does an account that is not signing in: whatever ended that state said the
        // attempt had ended. Only a refresh that found the stored token dead does so without
        // superseding the attempt, and nothing else says it.
        let state = self.state.get().state;
        if state != SignInState::SigningIn {
            tracing::warn!(
                "the sign-in of account {:?} is dropped: its tokens came, but the account was {state:?} by then, \
                 no longer signing in; signing in again works",
                self.id
            );
            return;
        }
        let recorded = match self.claim(&identity.drive, identity.email.as_deref(), &unsettled) {
            Ok(recorded) => recorded,
            Err(refused) => {
                drop(session);
                self.abort_sign_in(generation, refused, browser).await;
                return;
            }
        };
        if let Err(e) = self.keep_sign_in(&signed_in, asked).await {
            if recorded {
                self.unclaim(&identity.drive);
            }
            drop(session);
            self.abort_sign_in(generation, e, browser).await;
            return;
        }
        drop(session);
        // Said before the name and the quota are asked for: the sign-in is decided.
        if let Some(browser) = browser {
            browser.say(&signed_in_sentence(identity.email.as_deref()));
        }
        self.refresh_account_info().await;
    }

    /// Stores the refresh token of `signed_in` and marks the session signed in with its
    /// tokens. Called with the session lock held, once the identity guard has let the drive
    /// into this slot. `Err`: the secret store did not take the token, and nothing changed.
    async fn keep_sign_in(&self, signed_in: &SignedIn, asked: &'static str) -> Result<(), Refused> {
        let SignedIn { tokens, refresh_token, identity } = signed_in;
        if let Some(email) = &identity.email {
            self.secrets.describe(email);
        }
        self.secrets.store(refresh_token).await.map_err(|e| Refused::NotStored { detail: e.to_string() })?;
        self.tokens.seed_as(tokens, asked).await;
        // What the sign-in granted, and the drive it reached, decide the mode (§10): a
        // read-write account that signed in again with Files.ReadWrite, to its own drive, is
        // read-write again, said with `signed-in`. Neither is on the bus by itself.
        self.record_live_drive(identity.drive.as_str());
        self.record_granted(asked, &tokens.granted(asked));
        self.update_with_mode(|s| {
            s.state = SignInState::SignedIn;
            s.clear_error();
        });
        Ok(())
    }

    /// `Accounts.SignIn`'s: this account was just made for the sign-in `signed_in`, whose
    /// drive the identity guard let in as the entry in `config.toml` was written
    /// ([`claim_new`]); it is signed in with it, as an account's own sign-in leaves it.
    /// `Err`: the secret store did not take the token, and the account is signed out.
    /// Keeps `secret` as the account's app registration's secret: a new account's, before its
    /// token is stored. Refused [`Refused::NotStored`] when the secret store does not take it.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn keep_client_secret(&self, secret: &str) -> Result<(), Refused> {
        self.secrets.store_client_secret(secret).await.map_err(|e| Refused::NotStored { detail: e.to_string() })
    }

    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn start_signed_in(&self, signed_in: &SignedIn, asked: &'static str) -> Result<(), Refused> {
        let _session = self.session.lock().await;
        self.keep_sign_in(signed_in, asked).await
    }

    /// Records a sign-in failure, but only if `generation` is still the current attempt.
    /// A cancel says nothing: `cancel_sign_in` already updated the state directly, and
    /// said so, so there is nothing left to do here. `browser`, when it still waits for its
    /// answer, is told the sentence that is recorded.
    async fn abort_sign_in(&self, generation: u64, refused: Refused, browser: Option<Answer>) {
        let session = self.session.lock().await;
        if session.generation != generation || refused == Refused::Failed(SignInFailure::Cancelled) {
            return;
        }
        let trouble = AccountTrouble::SignIn(refused);
        let message = trouble.said(self.service).to_string();
        self.state.update(|s| {
            s.state = SignInState::SignedOut;
            s.set_error(trouble);
        });
        if let Some(browser) = browser {
            browser.say(&message);
        }
    }
}

#[cfg(test)]
mod tests;
