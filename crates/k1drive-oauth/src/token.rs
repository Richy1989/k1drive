//! Access tokens for a service's callers: cached, refreshed on demand, one refresh at a time.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::access_scopes::AccessScopes;
use crate::oauth_client::{OAuthClient, OAuthError, TokenResponse};
use crate::secret::{SecretError, RefreshTokenStore};

/// Refresh when less than this remains.
const REFRESH_MARGIN: Duration = Duration::from_secs(5 * 60);

pub const SESSION_EXPIRED: &str = "Session expired. Sign in again.";
pub const STORE_LOCKED: &str = "Secret storage is locked.";

/// What a refresh that fails says to the account it is for: the daemon's account state.
pub trait RefreshReport: Send + Sync {
    /// The refresh could not be made, and the user should know why. The account stays signed
    /// in.
    fn failed(&self, message: &str);
    /// The refresh token is no longer valid: the account is signed out, and `message` says
    /// why.
    fn signed_out(&self, message: &str);
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    #[error("signed out")]
    SignedOut,
    #[error("secret storage is locked")]
    Locked,
    /// The service's token endpoint did not answer (`OAuthError::Unreachable`).
    #[error("{0}")]
    Unreachable(String),
    #[error("{0}")]
    Transient(String),
}

struct Cached {
    token: String,
    expires_at: Instant,
    /// What the token is valid for ([`TokenResponse::granted`]).
    scope: String,
    /// What was asked for when it was obtained. A token asked for under another scope than
    /// the one installed now is stale: the account changed mode since, and a read-write
    /// token must not serve a read-only account for the rest of its hour.
    asked: &'static str,
}

impl Cached {
    fn from_response(response: &TokenResponse, asked: &'static str) -> Self {
        Self {
            token: response.access_token.clone(),
            expires_at: Instant::now() + Duration::from_secs(response.expires_in),
            scope: response.granted(asked),
            asked,
        }
    }

    fn fresh(&self) -> bool {
        self.expires_at > Instant::now() + REFRESH_MARGIN
    }
}

/// Told, after every refresh of the account's token, what was asked for and what the token
/// is valid for (`AccountService` keeps it, `docs/design/accounts.md` §10).
pub type GrantedHook = Arc<dyn Fn(&'static str, &str) + Send + Sync>;

/// The access tokens kept between refreshes.
#[derive(Default)]
struct Slots {
    /// The account's own token: what `access_token` hands out.
    own: Option<Cached>,
    /// A read-write account's read-only token (`read_only_token`), kept apart: `access_token`
    /// never hands it out.
    read_only: Option<Cached>,
}

pub struct TokenManager {
    /// What the secret store keeps is a password that stays the same
    /// ([`of_password`](Self::of_password)), not a refresh token.
    is_password: bool,
    secrets: Arc<dyn RefreshTokenStore>,
    /// The service's scopes: what a read-only account asks for, and what a granted scope says.
    scopes: &'static AccessScopes,
    state: Box<dyn RefreshReport>,
    /// The client every refresh uses, of the account's app registration; `None` until one is
    /// set. Its scope is what every refresh asks for: the account's mode's (`set_scope`).
    oauth: std::sync::Mutex<Option<OAuthClient>>,
    /// Held across a refresh, so concurrent callers wait for it instead of refreshing again,
    /// and across everything that changes the stored refresh token. A fresh cached token is
    /// handed out without it.
    refreshing: tokio::sync::Mutex<()>,
    /// Never held across an `await`. Taken after `refreshing` where both are held.
    cached: std::sync::Mutex<Slots>,
    /// Called, with the refresh lock held, after every refresh of the account's token.
    on_granted: std::sync::Mutex<Option<GrantedHook>>,
    /// The password the service refused last, until a sign-in caches one: never handed out
    /// again, also where it could not be read or deleted from the store. Kept in memory only,
    /// as the cached one is. Never held across an `await`, nor with `cached`.
    refused: std::sync::Mutex<Option<String>>,
}

impl TokenManager {
    pub fn new(secrets: Arc<dyn RefreshTokenStore>, state: impl RefreshReport + 'static, scopes: &'static AccessScopes) -> Self {
        Self {
            is_password: false,
            secrets,
            scopes,
            state: Box::new(state),
            oauth: std::sync::Mutex::new(None),
            refreshing: tokio::sync::Mutex::new(()),
            cached: std::sync::Mutex::new(Slots::default()),
            on_granted: std::sync::Mutex::new(None),
            refused: std::sync::Mutex::new(None),
        }
    }

    /// For a service that signs in with a password that stays the same until it is revoked: it
    /// is handed out as the access token, with no request to any token endpoint. Once the
    /// service refuses it ([`reject`](Self::reject)) there is no other, and the account is
    /// signed out: a server slows down or shuts out whoever keeps sending a refused password.
    pub fn of_password(self) -> Self {
        Self { is_password: true, ..self }
    }

    pub fn set_oauth(&self, oauth: Option<OAuthClient>) {
        *crate::lock(&self.oauth) = oauth;
    }

    /// The installed client asks for `scope` from now on: what the account's mode needs. Its
    /// app registration stays; only [`replace_client`](Self::replace_client) changes that.
    pub fn set_scope(&self, scope: &'static str) {
        let mut oauth = crate::lock(&self.oauth);
        *oauth = oauth.take().map(|client| client.with_scope(scope));
    }

    /// What each refreshed token turns out to be valid for is told to `hook`. It runs with
    /// the refresh lock held: it must not ask for a token.
    pub fn set_on_granted(&self, hook: GrantedHook) {
        *crate::lock(&self.on_granted) = Some(hook);
    }

    /// What a refresh asks for now: the installed client's scope, read-only without one.
    fn asked(&self) -> &'static str {
        crate::lock(&self.oauth).as_ref().map_or(self.scopes.read_only, OAuthClient::scope)
    }

    /// Caches the access token obtained at sign-in, as asked for with what a refresh asks
    /// for now: valid for what its response says or, when it says nothing, for that.
    #[cfg(any(test, feature = "testing"))]
    pub async fn seed(&self, response: &TokenResponse) {
        self.seed_as(response, self.asked()).await;
    }

    /// Caches `response`'s access token, obtained by asking for `asked`, as the account's
    /// own. A read-only token kept from before is dropped with the token it replaces.
    pub async fn seed_as(&self, response: &TokenResponse, asked: &'static str) {
        let _refreshing = self.refreshing.lock().await;
        self.set_own(response, asked);
    }

    fn set_own(&self, response: &TokenResponse, asked: &'static str) {
        // A sign-in: a password refused before may be given again, once the user says so.
        *crate::lock(&self.refused) = None;
        *crate::lock(&self.cached) = Slots { own: Some(Cached::from_response(response, asked)), read_only: None };
    }

    fn clear(&self) {
        *crate::lock(&self.cached) = Slots::default();
    }

    /// The account's own cached token and its scope, if it is fresh and was asked for under
    /// `asked`.
    fn fresh_own(&self, asked: &'static str) -> Option<(String, String)> {
        let slots = crate::lock(&self.cached);
        slots.own.as_ref().filter(|c| c.fresh() && c.asked == asked).map(|c| (c.token.clone(), c.scope.clone()))
    }

    /// A cached token that can change nothing, if there is a fresh one: the account's own
    /// when it is read-only, otherwise the one kept for `read_only_token`.
    fn fresh_read_only(&self) -> Option<String> {
        let slots = crate::lock(&self.cached);
        let usable = |c: &&Cached| c.fresh() && (self.scopes.is_read_only)(&c.scope);
        let found = slots.own.as_ref().filter(usable).or(slots.read_only.as_ref().filter(usable));
        found.map(|c| c.token.clone())
    }

    /// Runs `commit` with the refresh lock held, and caches `response`'s token (obtained by
    /// asking for `asked`) once it succeeds. No refresh can start in between: one
    /// that asked for the scope installed before the commit would record its narrower grant
    /// over the one `commit` records. `commit` must not ask for a token.
    pub async fn commit_as<R, E>(
        &self,
        response: &TokenResponse,
        asked: &'static str,
        commit: impl FnOnce() -> Result<R, E>,
    ) -> Result<R, E> {
        let _refreshing = self.refreshing.lock().await;
        let committed = commit()?;
        self.set_own(response, asked);
        Ok(committed)
    }

    /// The account's app registration changes to `oauth`'s, with the refresh token and the
    /// tokens (`response`) of a sign-in made with it, all under the refresh lock, so that no
    /// refresh runs with a refresh token of one registration and the client of another: first
    /// `write` (the caller's record of the new registration), then `oauth`'s client secret
    /// stored where it has one, then `refresh_token`, then `oauth` installed without its
    /// secret, which every refresh reads from the store, and `response`'s token cached as asked
    /// for with its scope. When the store fails, `undo` takes back what `write` did, the
    /// secret before is stored back, and the old client and its token stay. `write` and `undo`
    /// must not ask for a token.
    pub async fn replace_client<R, E: From<SecretError>>(
        &self,
        oauth: OAuthClient,
        refresh_token: &str,
        response: &TokenResponse,
        write: impl FnOnce() -> Result<R, E>,
        undo: impl FnOnce(&R),
    ) -> Result<R, E> {
        let _refreshing = self.refreshing.lock().await;
        let written = write()?;
        let (client_secret, oauth) = oauth.take_client_secret();
        let secret_before = match &client_secret {
            Some(secret) => {
                let stored = match self.secrets.load_client_secret().await {
                    Ok(before) => self.secrets.store_client_secret(secret).await.map(|()| before),
                    Err(e) => Err(e),
                };
                match stored {
                    Ok(before) => before,
                    Err(e) => {
                        undo(&written);
                        return Err(e.into());
                    }
                }
            }
            None => None,
        };
        if let Err(e) = self.secrets.store(refresh_token).await {
            if client_secret.is_some() {
                let back = match &secret_before {
                    Some(before) => self.secrets.store_client_secret(before).await,
                    None => self.secrets.delete_client_secret().await,
                };
                if let Err(back) = back {
                    tracing::error!("the client secret before cannot be stored back: {back}");
                }
            }
            undo(&written);
            return Err(e.into());
        }
        let asked = oauth.scope();
        *crate::lock(&self.oauth) = Some(oauth);
        self.set_own(response, asked);
        Ok(written)
    }

    /// Drops the cached access tokens, forcing the next call to refresh: when the account
    /// turns read-only, to drop a token that can write, and for a rejected token by
    /// [`reject`](Self::reject), e.g. after the daemon was suspended past the token's lifetime.
    /// It does not wait for a refresh under way. After a 401 the token that one caches is newer
    /// than the rejected one. After a turn to read-only it may be one that can write, asked for
    /// before the read-only client was installed: its `asked` says so, and it is not handed
    /// out, here (`fresh_own`) or as a read-only token (`fresh_read_only`).
    pub async fn invalidate(&self) {
        self.clear();
    }

    /// The service rejected `token` (a 401): the cached tokens are dropped, as by
    /// [`invalidate`](Self::invalidate), while one of them is still `token`. Requests sent at
    /// once with one token are each rejected: the first that renews it leaves the renewed
    /// one cached, and a later answer to the old token does not drop it.
    ///
    /// A password that stays the same ([`of_password`](Self::of_password)) is not renewed: it
    /// leaves the cache at once, before anything is awaited, is never handed out again until a
    /// sign-in caches one, and is deleted, and the account signed out.
    pub async fn reject(&self, token: &str) {
        if self.is_password {
            *crate::lock(&self.refused) = Some(token.to_owned());
            self.drop_cached(token);
            return self.forget_refused(token).await;
        }
        self.drop_cached(token);
    }

    /// Drops the cached tokens while one of them is `token`.
    fn drop_cached(&self, token: &str) {
        // One lock for the look and the drop: a renewal between them would be dropped.
        let mut slots = crate::lock(&self.cached);
        if [&slots.own, &slots.read_only].into_iter().flatten().any(|cached| cached.token == token) {
            *slots = Slots::default();
        }
    }

    /// Whether `password` is the one the service refused last.
    fn is_refused(&self, password: &str) -> bool {
        crate::lock(&self.refused).as_deref() == Some(password)
    }

    /// The service refused the password `refused`: deleted, unless a sign-in has stored another
    /// since, and the account signed out. Under the refresh lock, so that no refresh reads the
    /// store meanwhile. Where it cannot be read or deleted it stays refused here, and a refresh
    /// that reads it signs the account out.
    async fn forget_refused(&self, refused: &str) {
        let _refreshing = self.refreshing.lock().await;
        match self.secrets.load().await {
            Ok(Some(kept)) if kept == refused => {}
            Ok(_) => return,
            Err(e) => return tracing::warn!("cannot read the password the service refused, to delete it: {e}"),
        }
        if let Err(e) = self.secrets.delete().await {
            tracing::warn!("cannot delete the password the service refused: {e}");
        }
        self.drop_cached(refused);
        self.state.signed_out(SESSION_EXPIRED);
    }

    /// Deletes the stored refresh token and clears the cached access tokens, holding the
    /// refresh lock across both so that an in-flight refresh (which holds the same lock
    /// while it stores a rotated refresh token) always commits before this deletes it,
    /// never after.
    pub async fn forget(&self) -> Result<(), SecretError> {
        let _refreshing = self.refreshing.lock().await;
        self.secrets.delete().await?;
        self.clear();
        Ok(())
    }

    /// Clears the cached access tokens and leaves the stored refresh token where it is, for
    /// the caller to delete: once an in-flight refresh has stored its rotated token, as
    /// [`forget`](Self::forget) waits for it. The refresh lock is returned: until the caller
    /// drops it, no refresh starts, so none reads the token from one secret store and stores
    /// its rotated one in another while the caller changes which one is in use.
    pub async fn forget_cached(&self) -> tokio::sync::MutexGuard<'_, ()> {
        let refreshing = self.refreshing.lock().await;
        self.clear();
        refreshing
    }

    pub async fn access_token(&self) -> Result<String, AuthError> {
        self.access_token_and_scope().await.map(|(token, _)| token)
    }

    /// The account's access token, and what it is valid for. A cached token is used only if
    /// it was asked for under the scope installed now: after a switch, or a
    /// downgrade, to read-only, the next call refreshes down to `Files.Read`.
    pub async fn access_token_and_scope(&self) -> Result<(String, String), AuthError> {
        if let Some(own) = self.fresh_own(self.asked()) {
            return Ok(own);
        }
        let _refreshing = self.refreshing.lock().await;
        // Whoever held the lock may have refreshed it, or changed what is asked for.
        if let Some(own) = self.fresh_own(self.asked()) {
            return Ok(own);
        }
        let oauth = crate::lock(&self.oauth).clone().ok_or(AuthError::SignedOut)?;
        let (response, granted) = self.refresh_with(&oauth).await?;
        crate::lock(&self.cached).own = Some(Cached::from_response(&response, oauth.scope()));
        let hook = crate::lock(&self.on_granted).clone();
        if let Some(hook) = hook {
            hook(oauth.scope(), &granted);
        }
        Ok((response.access_token, granted))
    }

    /// An access token that can change nothing (`docs/design/desktop.md` §2.5;
    /// `docs/developing.md`, "Exporting an access token"): `TokenExport.ReadOnly`'s,
    /// whatever the account's mode. The account's own token when it is read-only already;
    /// otherwise one obtained by a refresh that asks for the read-only scope only — a subset
    /// of what was granted, which Microsoft allows — kept apart from the account's own, which
    /// stays what it was and is handed out meanwhile, and kept while it is fresh. Refused if
    /// the service answers with more than that.
    pub async fn read_only_token(&self) -> Result<String, AuthError> {
        let read_only = self.scopes.read_only;
        if self.asked() == read_only {
            // A read-only account: its own token, refreshed and cached as usual, is the one.
            let (token, scope) = self.access_token_and_scope().await?;
            if (self.scopes.is_read_only)(&scope) {
                return Ok(token);
            }
        }
        if let Some(token) = self.fresh_read_only() {
            return Ok(token);
        }
        let _refreshing = self.refreshing.lock().await;
        if let Some(token) = self.fresh_read_only() {
            return Ok(token);
        }
        let oauth = crate::lock(&self.oauth).clone().ok_or(AuthError::SignedOut)?.with_scope(read_only);
        let (response, granted) = self.refresh_with(&oauth).await?;
        if !(self.scopes.is_read_only)(&granted) {
            return Err(AuthError::Transient(format!(
                "{} answered a request for a read-only token with one valid for {granted:?}; it is not handed out",
                oauth.endpoints().issuer
            )));
        }
        crate::lock(&self.cached).read_only = Some(Cached::from_response(&response, read_only));
        Ok(response.access_token)
    }

    /// One refresh with `oauth`, under the refresh lock, which the caller holds: the rotated
    /// refresh token stored, and an `invalid_grant` turned into a sign-out. The response and
    /// what its token is valid for; the cache itself is the caller's to fill.
    async fn refresh_with(&self, oauth: &OAuthClient) -> Result<(TokenResponse, String), AuthError> {
        let locked = || {
            self.state.failed(STORE_LOCKED);
            AuthError::Locked
        };
        let refresh_token = match self.secrets.load().await {
            Ok(Some(token)) => token,
            Ok(None) => return Err(AuthError::SignedOut),
            Err(SecretError::Locked) => return Err(locked()),
            Err(e) => return Err(AuthError::Transient(e.to_string())),
        };
        if self.is_password {
            if self.is_refused(&refresh_token) {
                self.state.signed_out(SESSION_EXPIRED);
                return Err(AuthError::SignedOut);
            }
            return Ok((TokenResponse::of_password(refresh_token), oauth.scope().to_owned()));
        }
        // The app registration's secret, where its service has one: read with the token, kept
        // nowhere else.
        let with_secret;
        let oauth = match self.secrets.load_client_secret().await {
            Ok(Some(secret)) => {
                with_secret = oauth.clone().with_client_secret(secret);
                &with_secret
            }
            Ok(None) => oauth,
            Err(SecretError::Locked) => return Err(locked()),
            Err(e) => return Err(AuthError::Transient(e.to_string())),
        };
        match oauth.refresh(&refresh_token).await {
            Ok(response) => {
                if let Some(rotated) = response.refresh_token.as_deref() {
                    if rotated != refresh_token {
                        // A rotated refresh token keeps the grant of the one it replaces
                        // (RFC 6749 §6), whatever this refresh asked for.
                        self.secrets
                            .store(rotated)
                            .await
                            .map_err(|e| AuthError::Transient(e.to_string()))?;
                    }
                }
                let granted = response.granted(oauth.scope());
                Ok((response, granted))
            }
            Err(OAuthError::InvalidGrant(_)) => {
                if let Err(e) = self.secrets.delete().await {
                    tracing::warn!("cannot delete the stored refresh token after an invalid grant: {e}");
                }
                self.clear();
                self.state.signed_out(SESSION_EXPIRED);
                Err(AuthError::SignedOut)
            }
            Err(OAuthError::Rejected { error, description }) => {
                let message = format!("{} rejected the token refresh: {error}: {description}", oauth.endpoints().issuer);
                self.state.failed(&message);
                Err(AuthError::Transient(message))
            }
            Err(OAuthError::Unreachable(message)) => Err(AuthError::Unreachable(message)),
            Err(OAuthError::Transient(message)) => Err(AuthError::Transient(message)),
        }
    }
}

/// What a caller of the service needs from the account: a current access token, and a
/// way to say the one it got was refused. `TokenManager` in the daemon; a
/// fixed token in the VM suite and in tests.
#[async_trait::async_trait]
pub trait TokenSource: Send + Sync {
    async fn access_token(&self) -> Result<String, AuthError>;
    /// The service refused `token`, one `access_token` gave: the next is another, unless a
    /// request that ran beside it had it renewed already.
    async fn reject(&self, token: &str);
}

#[async_trait::async_trait]
impl TokenSource for TokenManager {
    async fn access_token(&self) -> Result<String, AuthError> {
        TokenManager::access_token(self).await
    }

    async fn reject(&self, token: &str) {
        TokenManager::reject(self, token).await
    }
}

/// A token handed in from outside — the short-lived read-only token the VM
/// suite runs with. It cannot be refreshed: once refused, it is signed out.
pub struct StaticToken {
    token: String,
    refused: std::sync::atomic::AtomicBool,
}

impl StaticToken {
    pub fn new(token: impl Into<String>) -> Self {
        Self { token: token.into(), refused: std::sync::atomic::AtomicBool::new(false) }
    }
}

#[async_trait::async_trait]
impl TokenSource for StaticToken {
    async fn access_token(&self) -> Result<String, AuthError> {
        if self.refused.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(AuthError::SignedOut);
        }
        Ok(self.token.clone())
    }

    async fn reject(&self, _token: &str) {
        self.refused.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests;
