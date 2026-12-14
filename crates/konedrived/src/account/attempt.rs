//! One sign-in attempt, whoever it is for, in either way: in the browser on this computer
//! ([`BrowserAttempt`]: the loopback listener, the wait for the browser, the exchange of the
//! code), or with a device code entered on any device ([`DeviceCodeAttempt`]: the code asked
//! of Microsoft, the polls); then the question of which drive and whose email the tokens are
//! for ([`confirm`]), the same for both. An account runs it to sign in again, to switch to
//! read-write and to change its app registration; the accounts manager runs it for a new
//! account, which is made only once the attempt has succeeded (`Accounts.SignIn`). What a
//! result leads to is its caller's business: nothing here touches an account, `config.toml`
//! or the wallet.

use std::time::Duration;

use konedrive_dbus::ANSWER_LIMIT;
use konedrive_graph::device_code::{DeviceAuthorization, DeviceCodeError};
use konedrive_graph::drive::DriveClient;
use konedrive_graph::loopback::{Answer, Callback, LoopbackError, LoopbackListener};
use konedrive_graph::oauth::{Endpoints, OAuthClient, TokenResponse};
use konedrive_graph::pkce::{random_token, Pkce};
use konedrive_graph::token::StaticToken;
use konedrive_proxy::http_client::HttpClient;
use tokio::sync::oneshot;

use crate::account::account_trouble::SignInFailure;
use crate::config::{AppRegistration, DriveId};

/// What a sign-in is refused with when Graph names no drive.
pub(crate) const NO_DRIVE: &str = "Microsoft Graph did not say which drive this is";

/// A client of `registration` at its tenant, asking for `scope`, for the authorization, the
/// code exchange or a refresh.
pub fn oauth_client(http: HttpClient, endpoints: &Endpoints, registration: &AppRegistration, scope: &'static str) -> OAuthClient {
    let authority = endpoints.authority(registration.tenant().as_segment());
    OAuthClient::new(http, authority, registration.client_id().to_owned()).with_scope(scope)
}

/// An attempt that has started, in either way: what waits for its tokens.
pub(crate) enum Attempt {
    Browser(BrowserAttempt),
    DeviceCode(DeviceCodeAttempt),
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

impl Attempt {
    /// The client the attempt signs in with.
    pub(crate) fn oauth(&self) -> &OAuthClient {
        match self {
            Attempt::Browser(attempt) => &attempt.oauth,
            Attempt::DeviceCode(attempt) => &attempt.oauth,
        }
    }

    /// The scope the attempt asks for.
    pub(crate) fn scope(&self) -> &'static str {
        self.oauth().scope()
    }

    /// Waits for the tokens, and `Cancelled` when `cancel` ends the wait: in the browser for
    /// at most `timeout`, with the browser's request still unanswered ([`BrowserAttempt::tokens`]);
    /// with a device code until the code expires, and no browser to answer.
    pub(crate) async fn tokens(self, timeout: Duration, cancel: oneshot::Receiver<()>) -> Result<(TokenResponse, Option<Answer>), SignInFailure> {
        match self {
            Attempt::Browser(attempt) => attempt.tokens(timeout, cancel).await.map(|(tokens, browser)| (tokens, Some(browser))),
            Attempt::DeviceCode(attempt) => attempt.tokens(cancel).await.map(|tokens| (tokens, None)),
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
            DeviceCodeError::Refused { error, description } => SignInFailure::MicrosoftRefused { error, description },
        })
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
}

impl BrowserAttempt {
    /// Binds the loopback listener the browser answers on. `Err` says why it cannot be.
    pub(crate) async fn bind(oauth: OAuthClient) -> Result<Self, SignInFailure> {
        let listener = LoopbackListener::bind().await.map_err(|e| SignInFailure::CannotListen { detail: e.to_string() })?;
        let redirect_uri = listener.redirect_uri();
        Ok(Self { oauth, listener, redirect_uri, pkce: Pkce::new(), csrf: random_token() })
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
        let BrowserAttempt { oauth, listener, redirect_uri, pkce, csrf } = self;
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
            Callback::Error { error, description } => Err(SignInFailure::MicrosoftRefused { error, description }),
        };
        match tokens {
            Ok(tokens) => Ok((tokens, browser)),
            Err(why) => {
                browser.say(&why.to_string());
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

/// A token response as a sign-in: its refresh token, and whose it is, asked of `graph`
/// with the new access token. Only the drive is needed: it is the check (§6.2). The email
/// names the account and its wallet item.
pub(crate) async fn confirm(tokens: TokenResponse, graph: &DriveClient) -> Result<SignedIn, SignInFailure> {
    let Some(refresh_token) = tokens.refresh_token.clone() else { return Err(SignInFailure::NoRefreshToken) };
    let (drive, profile) = tokio::join!(graph.drive(&tokens.access_token), graph.profile(&tokens.access_token));
    let drive = drive.map_err(|e| e.to_string()).and_then(|drive| DriveId::new(drive.id).ok_or_else(|| NO_DRIVE.to_owned()));
    let drive = drive.map_err(|detail| SignInFailure::Unidentified { detail })?;
    let identity = Identity { drive, email: profile.ok().map(|p| p.email).filter(|e| !e.is_empty()) };
    Ok(SignedIn { tokens, refresh_token, identity })
}

/// A Graph client for an attempt that belongs to no account, through the service's `http`:
/// every question [`confirm`] asks carries the token it is asked with.
pub(crate) fn graph(endpoints: &Endpoints, http: &HttpClient) -> DriveClient {
    DriveClient::new(endpoints.graph.clone(), std::sync::Arc::new(StaticToken::new(String::new())), http)
}

#[cfg(test)]
mod tests;
