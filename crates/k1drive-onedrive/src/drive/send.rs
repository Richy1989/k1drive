//! The one way a request leaves [`DriveClient`]: who it is authorised as ([`Auth`]), and
//! what happens when the answer is `429` or `503` ([`Throttle`]).
//!
//! Reads wait here and ask again ([`Throttle::Wait`]). Writes get the answer back
//! ([`Throttle::Return`]) and come back as
//! [`WriteError::Throttled`](super::WriteError::Throttled): every step towards OneDrive
//! of the folder waits (`docs/design/writes.md` §6.2). A fragment of an upload session is
//! sent with [`Throttle::Return`] too, once: the step keeps the session, and asks it where it
//! stands at its next try.
//!
//! Each try tells the account's [`Reachability`](k1drive_cloud::reachability::Reachability) how
//! it ended: an answer of any status, or none — the request could not be sent, nothing came back,
//! or the token endpoint did not answer. A request whose body ended because its content could
//! not be read tells it nothing: that is the disk's, not Microsoft's
//! ([`DriveError::PartNotRead`]).
//!
//! Each try is sent with the client of the way its URL's host goes now
//! ([`k1drive_proxy::http_client::HttpClient::client_for`]): a change of the proxy takes the
//! next try the new way. Each try is bounded in time as its call asks ([`Bound`]).

use std::time::{Duration, Instant, SystemTime};

use url::Url;

use super::error::{classify, Detail, Kind, Status};
use super::write::retry_after;
use super::{DriveClient, DriveError};
use k1drive_cloud::reachability::RequestEnd;
use k1drive_cloud::ContentNotRead;
use k1drive_oauth::token::AuthError;

/// How long to wait out throttling (`429`, `503`): `Retry-After` when given,
/// capped, and how many answers of that kind to take before giving up.
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    pub attempts: u32,
    pub default_wait: Duration,
    pub max_wait: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self { attempts: 5, default_wait: Duration::from_secs(10), max_wait: Duration::from_secs(300) }
    }
}

/// What a request is authorised by.
#[derive(Debug, Clone, Copy)]
pub(super) enum Auth {
    /// The account's token, from the client's token source. A `401` is answered once by
    /// dropping the cached token and asking again; a second one is an error.
    Account,
    /// A pre-authenticated download URL: it carries its own authorisation, and never gets
    /// a token.
    Link,
    /// An upload session's URL: pre-authenticated as well.
    Session,
}

impl Auth {
    /// Who did not answer, for the error's text.
    fn service(self) -> &'static str {
        match self {
            Auth::Account => "Microsoft Graph",
            Auth::Link => "OneDrive",
            Auth::Session => "OneDrive's upload service",
        }
    }
}

/// What a `429` or a `503` does to a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Throttle {
    /// Wait as told (`Retry-After`, else the policy's wait; capped) and ask again, up to
    /// the policy's `attempts` answers of that kind. The pool is told of each wait.
    Wait,
    /// The answer goes back to the caller as it is, the pool told of it first.
    Return,
}

/// How long one try of a request may take.
#[derive(Debug, Clone, Copy)]
pub(super) enum Bound {
    /// The whole try, its answer's body read included.
    Whole(Duration),
    /// The answer within this; then each piece of its body, which its reader bounds
    /// (`stalling`, in the parent module). A download may take minutes, but never stalls
    /// this long.
    Stall(Duration),
}

impl DriveClient {
    /// Sends a request to `url`, built anew by `request` for each try on the client its host
    /// goes through, and bounded as `bound` says. The answer comes back whatever its status,
    /// except for what `auth` and `throttle` take care of here.
    pub(super) async fn send(
        &self,
        url: &Url,
        auth: Auth,
        throttle: Throttle,
        bound: Bound,
        request: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, DriveError> {
        let service = auth.service();
        let mut renewed = false;
        let mut throttled = 0;
        loop {
            // A client that cannot be made (the proxy's settings) sent nothing, and passes.
            let client = self
                .http
                .client_for(url)
                .await
                .map_err(|e| DriveError::Transient(format!("cannot make an HTTP client: {}", e.without_url()).into()))?;
            let (request, sent_token) = match auth {
                Auth::Account => {
                    let token = self.token().await?;
                    (request(&client).bearer_auth(&token), Some(token))
                }
                Auth::Link | Auth::Session => (request(&client), None),
            };
            let began = Instant::now();
            let sent = match bound {
                Bound::Whole(limit) => request.timeout(limit).send().await,
                Bound::Stall(limit) => match tokio::time::timeout(limit, request.send()).await {
                    Ok(sent) => sent,
                    Err(_) => {
                        self.reachability.note(RequestEnd::Unanswered { began });
                        return Err(DriveError::Transient(format!("{service} did not answer in {} s", limit.as_secs()).into()));
                    }
                },
            };
            let response = match sent {
                Ok(response) => response,
                Err(e) => {
                    // A body whose content could not be read was given up here, and so was a request that could not be built: neither says whether Microsoft answers.
                    if let Some(why) = ContentNotRead::find_in(&e) {
                        return Err(DriveError::PartNotRead(*why));
                    }
                    if !e.is_builder() {
                        self.reachability.note(RequestEnd::Unanswered { began });
                    }
                    return Err(DriveError::Transient(format!("cannot reach {service}: {}", e.without_url()).into()));
                }
            };
            self.reachability.note(RequestEnd::Answered);
            let status = Status::of(&response);
            match (classify(status, ""), auth, throttle) {
                (Kind::Unauthorized, Auth::Account, _) if !renewed => {
                    renewed = true;
                    if let Some(token) = &sent_token {
                        self.tokens.reject(token).await;
                    }
                }
                (Kind::Unauthorized, Auth::Account, _) => {
                    return Err(DriveError::Failed(Detail::answered("Microsoft Graph rejected the access token", status, "")))
                }
                (Kind::Throttled, _, Throttle::Wait) => {
                    throttled += 1;
                    if throttled >= self.retry.attempts {
                        return Err(DriveError::Transient(Detail::answered(
                            format!("{service} kept answering {status}"),
                            status,
                            "",
                        )));
                    }
                    let wait = self.wait_for(&response);
                    self.pool.throttled(Some(wait));
                    tokio::time::sleep(wait).await;
                }
                (Kind::Throttled, _, Throttle::Return) => {
                    self.pool.throttled(retry_after(response.headers(), SystemTime::now()));
                    return Ok(response);
                }
                _ => return Ok(response),
            }
        }
    }

    /// The account's access token. A token endpoint that does not answer is a try with no
    /// answer (`k1drive_cloud::reachability`).
    async fn token(&self) -> Result<String, DriveError> {
        let began = Instant::now();
        self.tokens.access_token().await.map_err(|e| match e {
            AuthError::SignedOut => DriveError::SignedOut,
            AuthError::Locked => DriveError::Transient("the secret storage is locked".into()),
            AuthError::Unreachable(message) => {
                self.reachability.note(RequestEnd::Unanswered { began });
                DriveError::Transient(message.into())
            }
            AuthError::Transient(message) => DriveError::Transient(message.into()),
        })
    }

    /// `Retry-After` in seconds or as an HTTP date, else the default; capped.
    pub(super) fn wait_for(&self, response: &reqwest::Response) -> Duration {
        retry_after(response.headers(), SystemTime::now()).unwrap_or(self.retry.default_wait).min(self.retry.max_wait)
    }
}
