//! One sign-in attempt, whoever it is for, in either way: in the browser on this computer
//! ([`BrowserAttempt`]: the loopback listener, the wait for the browser, the exchange of the
//! code), or with a device code entered on any device ([`DeviceCodeAttempt`]: the code asked
//! of Microsoft, the polls), or at the person's own server ([`ServerAttempt`]: the page to
//! approve it at asked of the server, which is then asked until it gives a password); then the question of which drive and whose email the tokens are
//! for ([`confirm`]), the same for both. An account runs it to sign in again, to switch to
//! read-write and to change its app registration; the accounts manager runs it for a new
//! account, which is made only once the attempt has succeeded (`Accounts.SignIn`). What a
//! result leads to is its caller's business: nothing here touches an account, `config.toml`
//! or the secret store.

use std::time::Duration;

use k1drive_dbus::ANSWER_LIMIT;
use k1drive_oauth::device_code::{DeviceAuthorization, DeviceCodeError};
use k1drive_oauth::loopback::{Answer, Callback, LoopbackError, LoopbackListener};
use k1drive_oauth::oauth_client::{OAuthClient, TokenResponse};
use k1drive_oauth::pkce::{random_token, Pkce};
use k1drive_oauth::token::StaticToken;
use k1drive_proxy::http_client::HttpClient;
use std::sync::Arc;
use tokio::sync::oneshot;

use crate::account::account_trouble::SignInFailure;
use crate::cloud_service::ForService;
use crate::cloud_service::{connect, oauth_endpoints, redirect_host, CloudService, LoginError, LoginFlow, ServiceEndpoints, ASK_EVERY};
use crate::config::{AppRegistration, DriveId};

/// A client of `registration` to `service`, at its tenant where the service has them, asking
/// for `scope`, for the authorization, the code exchange or a refresh. A client secret is the
/// caller's to add: for a sign-in, the one given or kept; a refresh reads the kept one itself.
pub fn oauth_client(http: HttpClient, service: CloudService, endpoints: &ServiceEndpoints, registration: &AppRegistration, scope: &'static str) -> OAuthClient {
    let endpoints = oauth_endpoints(service, endpoints, registration.tenant().as_segment());
    OAuthClient::new(http, endpoints, registration.client_id().to_owned(), scope)
}

/// An attempt that has started, in either way: what waits for its tokens.
pub(crate) enum Attempt {
    Browser(BrowserAttempt),
    DeviceCode(DeviceCodeAttempt),
    Server(ServerAttempt),
}

impl From<BrowserAttempt> for Attempt {
    fn from(attempt: BrowserAttempt) -> Self {
        Attempt::Browser(attempt)
    }
}

impl From<DeviceCodeAttempt> for Attempt {
    fn from(attempt: DeviceCodeAttempt) -> Self {
        Attempt::DeviceCode(attempt)
    }
}

impl From<ServerAttempt> for Attempt {
    fn from(attempt: ServerAttempt) -> Self {
        Attempt::Server(attempt)
    }
}

impl Attempt {
    /// The client the attempt signs in with.
    pub(crate) fn oauth(&self) -> &OAuthClient {
        match self {
            Attempt::Browser(attempt) => &attempt.oauth,
            Attempt::DeviceCode(attempt) => &attempt.oauth,
            Attempt::Server(attempt) => &attempt.oauth,
        }
    }

    /// The scope the attempt asks for.
    pub(crate) fn scope(&self) -> &'static str {
        self.oauth().scope()
    }

    /// Waits for the tokens, and `Cancelled` when `cancel` ends the wait: in the browser for
    /// at most `timeout`, with the browser's request still unanswered ([`BrowserAttempt::tokens`]);
    /// with a device code until the code expires, and no browser to answer; at the person's
    /// server for at most `timeout`, and the browser shows the server's page, not ours.
    pub(crate) async fn tokens(self, timeout: Duration, cancel: oneshot::Receiver<()>) -> Result<(TokenResponse, Option<Answer>), SignInFailure> {
        match self {
            Attempt::Browser(attempt) => attempt.tokens(timeout, cancel).await.map(|(tokens, browser)| (tokens, Some(browser))),
            Attempt::DeviceCode(attempt) => attempt.tokens(cancel).await.map(|tokens| (tokens, None)),
            Attempt::Server(attempt) => attempt.tokens(timeout, cancel).await.map(|tokens| (tokens, None)),
        }
    }
}

/// What the person is told for a sign-in with a device code: the code to enter, where, and
/// for how many seconds it works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserCode {
    pub code: String,
    pub verification_uri: String,
    pub expires_in: u32,
}

/// How long Microsoft is given to answer the request for a device code: less than a client
/// waits for the method that asked ([`ANSWER_LIMIT`]), so that no code comes once nobody is
/// told it any more, and no sign-in waits for it.
const CODE_REQUEST_LIMIT: Duration = Duration::from_secs(10);
const _: () = assert!(CODE_REQUEST_LIMIT.as_secs() + 10 <= ANSWER_LIMIT.as_secs());

/// An attempt with a device code: Microsoft gave the code, and is polled until the person has
/// signed in with it.
pub(crate) struct DeviceCodeAttempt {
    oauth: OAuthClient,
    authorization: DeviceAuthorization,
}

impl DeviceCodeAttempt {
    /// Asks Microsoft for a device code. `Err` says why it gave none: a registration that does
    /// not allow public client flows, or no answer within [`CODE_REQUEST_LIMIT`].
    pub(crate) async fn request(oauth: OAuthClient) -> Result<Self, SignInFailure> {
        let not_issued = |detail: String| SignInFailure::DeviceCodeNotIssued { detail };
        let authorization = tokio::time::timeout(CODE_REQUEST_LIMIT, oauth.request_device_code())
            .await
            .map_err(|_| not_issued(format!("no answer within {} seconds", CODE_REQUEST_LIMIT.as_secs())))?
            .map_err(|e| not_issued(e.to_string()))?;
        Ok(Self { oauth, authorization })
    }

    /// What the person is told: the code, where to enter it, and how long it works.
    pub(crate) fn user_code(&self) -> UserCode {
        let authorization = &self.authorization;
        UserCode {
            code: authorization.user_code.clone(),
            verification_uri: authorization.verification_uri.clone(),
            expires_in: u32::try_from(authorization.expires_in).unwrap_or(u32::MAX),
        }
    }

    /// Polls until the person has signed in, the sign-in is over, or `cancel` ends it.
    async fn tokens(self, cancel: oneshot::Receiver<()>) -> Result<TokenResponse, SignInFailure> {
        let ended = tokio::select! {
            ended = self.oauth.wait_for_device_code(&self.authorization) => ended,
            _ = cancel => return Err(SignInFailure::Cancelled),
        };
        ended.map_err(|why| match why {
            DeviceCodeError::Declined => SignInFailure::DeviceCodeDeclined,
            DeviceCodeError::Expired => SignInFailure::DeviceCodeExpired,
            DeviceCodeError::Refused { error, description } => SignInFailure::ServiceRefused { error, description },
        })
    }
}

/// An attempt at the person's own server: it gave the page they approve the sign-in at, and is
/// asked until they have.
pub(crate) struct ServerAttempt {
    /// Never asks anything: it carries the scope of the account's mode.
    oauth: OAuthClient,
    flow: LoginFlow,
}

impl ServerAttempt {
    /// Asks the server of `endpoints` to begin a sign-in. `Err` says why it did not, or did not
    /// within [`CODE_REQUEST_LIMIT`], for the reason a device code is waited for no longer.
    pub(crate) async fn begin(oauth: OAuthClient, endpoints: &ServiceEndpoints, http: &HttpClient) -> Result<Self, SignInFailure> {
        let not_begun = |detail: String| SignInFailure::ServerNotAsked { detail };
        let flow = tokio::time::timeout(CODE_REQUEST_LIMIT, LoginFlow::begin(&endpoints.nextcloud, http))
            .await
            .map_err(|_| not_begun(format!("the server did not answer within {} seconds", CODE_REQUEST_LIMIT.as_secs())))?
            .map_err(|e| not_begun(e.to_string()))?;
        Ok(Self { oauth, flow })
    }

    /// The page the person approves the sign-in at.
    pub(crate) fn page(&self) -> String {
        self.flow.page().to_string()
    }

    /// Asks until the person has approved, `timeout` is over, or `cancel` ends it. A server that
    /// cannot answer now is asked again.
    async fn tokens(self, timeout: Duration, cancel: oneshot::Receiver<()>) -> Result<TokenResponse, SignInFailure> {
        let approved = async {
            loop {
                tokio::time::sleep(ASK_EVERY).await;
                match self.flow.ask().await {
                    Ok(Some(credentials)) => return Ok(TokenResponse::of_password(credentials.to_secret())),
                    Ok(None) | Err(LoginError::Unreachable(_) | LoginError::Answered(429 | 500..)) => {}
                    Err(e) => return Err(SignInFailure::ServerNotAsked { detail: e.to_string() }),
                }
            }
        };
        tokio::select! {
            ended = tokio::time::timeout(timeout, approved) => ended.unwrap_or(Err(SignInFailure::BrowserTimedOut)),
            _ = cancel => Err(SignInFailure::Cancelled),
        }
    }
}

/// An attempt that waits for the browser: its listener is bound, and its authorization URL
/// can be made.
pub(crate) struct BrowserAttempt {
    pub(crate) oauth: OAuthClient,
    listener: LoopbackListener,
    pub(crate) redirect_uri: String,
    pub(crate) pkce: Pkce,
    pub(crate) csrf: String,
    /// The service it signs in to, whose words the browser is told a failure in.
    service: CloudService,
}

impl BrowserAttempt {
    /// Binds the loopback listener the browser answers on, for a sign-in to `service`. `Err`
    /// says why it cannot be.
    pub(crate) async fn bind(oauth: OAuthClient, service: CloudService) -> Result<Self, SignInFailure> {
        let listener = LoopbackListener::bind().await.map_err(|e| SignInFailure::CannotListen { detail: e.to_string() })?;
        let redirect_uri = listener.redirect_uri(redirect_host(service));
        Ok(Self { oauth, listener, redirect_uri, pkce: Pkce::new(), csrf: random_token(), service })
    }

    /// The scope the attempt asks for.
    pub(crate) fn scope(&self) -> &'static str {
        self.oauth.scope()
    }

    /// The authorization URL with Microsoft's account picker, so that any account can be
    /// chosen.
    pub(crate) fn picker_url(&self) -> String {
        self.oauth.picker_authorize_url(&self.redirect_uri, &self.pkce, &self.csrf).to_string()
    }

    /// Waits for the browser, for at most `timeout`, and exchanges the code. The tokens
    /// come with the browser's request, still unanswered: whoever decides what the tokens
    /// lead to says it there. `Err` says why there are no tokens, and a browser that
    /// asked was told the same; `Cancelled` when `cancel` ended the wait.
    pub(crate) async fn tokens(self, timeout: Duration, cancel: oneshot::Receiver<()>) -> Result<(TokenResponse, Answer), SignInFailure> {
        let BrowserAttempt { oauth, listener, redirect_uri, pkce, csrf, service } = self;
        let callback = tokio::select! {
            result = listener.wait(&csrf, timeout) => result,
            _ = cancel => return Err(SignInFailure::Cancelled),
        };
        let (callback, browser) = match callback {
            Ok(answered) => answered,
            Err(LoopbackError::TimedOut) => return Err(SignInFailure::BrowserTimedOut),
            Err(e) => return Err(SignInFailure::Browser { detail: e.to_string() }),
        };
        let tokens = match callback {
            Callback::Code(code) => oauth
                .exchange_code(&code, &pkce.verifier, &redirect_uri)
                .await
                .map_err(|e| SignInFailure::CodeNotExchanged { detail: e.to_string() }),
            Callback::Error { error, .. } if error == "access_denied" => Err(SignInFailure::AccessDenied),
            Callback::Error { error, description } => Err(SignInFailure::ServiceRefused { error, description }),
        };
        match tokens {
            Ok(tokens) => Ok((tokens, browser)),
            Err(why) => {
                browser.say(&why.said(service).to_string());
                Err(why)
            }
        }
    }
}

/// Who a sign-in turned out to be (`docs/design/accounts.md` §6.2): the drive, and the email when `/me`
/// answered.
pub(crate) struct Identity {
    pub(crate) drive: DriveId,
    pub(crate) email: Option<String>,
}

/// What an attempt that succeeded has: these tokens, this drive, this email.
pub(crate) struct SignedIn {
    pub(crate) tokens: TokenResponse,
    pub(crate) refresh_token: String,
    pub(crate) identity: Identity,
}

/// A token response as a sign-in: its refresh token, and whose it is, asked of `service`
/// at `endpoints` through `http`, on a drive made with the new access token. Only the drive
/// is needed: it is the check (§6.2). The email names the account and its secret.
pub(crate) async fn confirm(tokens: TokenResponse, service: CloudService, endpoints: &ServiceEndpoints, http: &HttpClient) -> Result<SignedIn, SignInFailure> {
    let Some(refresh_token) = tokens.refresh_token.clone() else { return Err(SignInFailure::NoRefreshToken) };
    let drive = connect(service, endpoints, Arc::new(StaticToken::new(tokens.access_token.clone())), http).open_alone();
    let (drive_id, identity) = tokio::join!(drive.read_drive_id(), drive.read_identity());
    let drive = drive_id.map_err(|e| SignInFailure::Unidentified { detail: e.to_string() })?;
    let identity = Identity { drive, email: identity.ok().map(|identity| identity.address).filter(|e| !e.is_empty()) };
    Ok(SignedIn { tokens, refresh_token, identity })
}

#[cfg(test)]
mod tests;
