//! Google's Drive API v3, as one account asks it ([`DriveApiClient`]): the one way a request
//! leaves ([`DriveApiClient::send`]), what an answer that is no success says ([`ApiError`]),
//! and the requests themselves — reads in [`reads`], changes of an item in [`writes`], uploads
//! in [`uploads`]; the resources they answer in [`file_resource`].
//!
//! Every request goes through the service's [`HttpClient`], and so through the proxy its host
//! goes through, bounded in time as it is sent ([`Bound`]). A request with the account's token
//! that Google answers `401` is sent once more with a fresh token. A request Google asks to wait
//! — `429`, `503`, or `403` with a reason of rate (`userRateLimitExceeded`, `rateLimitExceeded`,
//! `dailyLimitExceeded`) — waits and is asked again when it is a read ([`Throttle::Wait`]), up
//! to the policy's attempts, and comes back at once when it is a write ([`Throttle::Return`]): every step towards Google of the
//! folder waits (`docs/design/writes.md` §6.2). Each try tells the account's [`Reachability`]
//! how it ended, and each wait the account's [`TransferPool`]; a request whose body ended
//! because its content could not be read tells it nothing: that is the disk's, not Google's
//! ([`ApiError::PartNotRead`]).
//!
//! **State owned:** none of the drive's: the client's settings.
//!
//! **Tested without the rest**, against wiremock:
// test: a_refused_token_is_renewed_once_and_a_second_refusal_is_the_answer
// test: a_read_waits_out_googles_rate_limit_and_a_write_gets_it_back
// test: an_error_answer_is_read_for_its_reason_and_message
// test: a_part_whose_read_failed_leaves_the_service_reachable

pub mod file_resource;
pub mod reads;
pub mod uploads;
pub mod writes;

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use k1drive_cloud::reachability::{Reachability, RequestEnd};
use k1drive_cloud::timestamps::read_retry_after;
use k1drive_cloud::transfer_pool::TransferPool;
use k1drive_cloud::ContentNotRead;
use k1drive_oauth::token::{AuthError, TokenSource};
use k1drive_proxy::http_client::HttpClient;
use k1drive_proxy::json_answer;
use reqwest::header;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use url::Url;

/// The bound on a metadata call, its answer read: an answer is small.
const API_TIMEOUT: Duration = Duration::from_secs(60);

/// The bound on one part of an upload: 10 MiB in 10 minutes needs about 140 kbit/s.
const UPLOAD_REQUEST_TIMEOUT: Duration = Duration::from_secs(600);

/// The longest a download or a thumbnail waits for its answer, and then for each piece of its
/// body.
const STALL_TIMEOUT: Duration = Duration::from_secs(60);

/// The longest an error answer's body is read for.
const ERROR_BODY_TIMEOUT: Duration = Duration::from_secs(30);

/// How long to wait out Google's asking to wait, and how many such answers a read takes before
/// it gives up. Google gives no `Retry-After` on most of them: the default is waited then.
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
pub(crate) enum Auth {
    /// The account's token.
    Account,
    /// An upload session's address, which carries its own authorisation.
    Session,
}

/// What Google's asking to wait does to a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Throttle {
    /// Wait as told, else the policy's wait, and ask again, up to the policy's attempts.
    Wait,
    /// The answer comes back at once, the pool told of it first.
    Return,
}

/// How long one try of a request may take.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Bound {
    /// The whole try, its answer's body read included.
    Whole(Duration),
    /// The answer within this, and then each piece of its body.
    Stall(Duration),
}

/// A request that did not succeed, by what Google said of it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ApiError {
    /// The account's token cannot be had.
    #[error("signed out")]
    SignedOut,
    /// Nothing says whether the request reached Google: the network, a timeout, an answer
    /// that cannot be read.
    #[error("{0}")]
    Transient(String),
    /// Google answered with an error.
    #[error("Google Drive answered {}: {}", .0.status, .0.message)]
    Answered(Box<ApiRefusal>),
    /// The content of a part being sent could not be read, and the request was given up before
    /// its end: Google took no whole part.
    #[error("the part's content was not read: {0}")]
    PartNotRead(ContentNotRead),
}

/// What Google answered a request it did not do: its status, the reason of its first error
/// (`storageQuotaExceeded`, `notFound`…), its message, and the wait it asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiRefusal {
    pub status: u16,
    pub reason: String,
    pub message: String,
    pub retry_after: Option<Duration>,
}

impl ApiRefusal {
    /// Whether Google asks the account to wait: `429`, `503`, or `403` for a rate.
    pub fn is_wait(&self) -> bool {
        matches!(self.status, 429 | 503) || (self.status == 403 && matches!(self.reason.as_str(), "userRateLimitExceeded" | "rateLimitExceeded" | "dailyLimitExceeded"))
    }
}

impl ApiError {
    /// Google's refusal, where it answered one.
    pub fn refusal(&self) -> Option<&ApiRefusal> {
        match self {
            ApiError::Answered(refusal) => Some(refusal),
            _ => None,
        }
    }

    /// The status Google answered, where it answered.
    pub fn status(&self) -> Option<u16> {
        self.refusal().map(|refusal| refusal.status)
    }
}

#[derive(Deserialize)]
struct ErrorBody {
    error: ErrorDetail,
}

#[derive(Deserialize)]
struct ErrorDetail {
    #[serde(default)]
    message: String,
    #[serde(default)]
    errors: Vec<ErrorItem>,
}

#[derive(Deserialize)]
struct ErrorItem {
    #[serde(default)]
    reason: String,
}

/// The Drive API's requests of one account.
#[derive(Clone)]
pub struct DriveApiClient {
    http: HttpClient,
    /// `https://www.googleapis.com/`: the base of `drive/v3/…` and `upload/drive/v3/…`.
    base: Url,
    tokens: Arc<dyn TokenSource>,
    retry: RetryPolicy,
    /// The account's transfer pool, told of every wait Google asks for and of the bytes that
    /// move; one of its own until the account's is set ([`with_pool`](Self::with_pool)).
    pool: Arc<TransferPool>,
    /// Whether Google answers the account's requests, told how each try ended; one of its
    /// own until the account's is set ([`with_reachability`](Self::with_reachability)).
    reachability: Arc<Reachability>,
}

impl DriveApiClient {
    /// `base` is the API's root, ending in `/` (`https://www.googleapis.com/`); `http` is the
    /// service's client, whose connections it shares.
    pub fn new(base: Url, tokens: Arc<dyn TokenSource>, http: &HttpClient) -> Self {
        let pool = TransferPool::new(k1drive_cloud::transfer_pool::DEFAULT_CEILING);
        Self { http: http.clone(), base, tokens, retry: RetryPolicy::default(), pool, reachability: Reachability::new() }
    }

    /// The client its requests go through.
    pub fn http(&self) -> &HttpClient {
        &self.http
    }

    /// This client reports into `pool`, the account's.
    pub fn with_pool(mut self, pool: Arc<TransferPool>) -> Self {
        self.pool = pool;
        self
    }

    /// The account's transfer pool.
    pub fn pool(&self) -> &Arc<TransferPool> {
        &self.pool
    }

    /// This client tells `reachability`, the account's, how each try of a request ended.
    pub fn with_reachability(mut self, reachability: Arc<Reachability>) -> Self {
        self.reachability = reachability;
        self
    }

    /// Whether Google answers the account's requests.
    pub fn reachability(&self) -> &Arc<Reachability> {
        &self.reachability
    }

    pub fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    /// Sends a request to `url`, built anew by `request` for each try on the client its host
    /// goes through, bounded as `bound` says. A success (`2xx`, or `308`, an upload session's
    /// "more") comes back as it is; anything else as [`ApiError`], after what `auth` and
    /// `throttle` take care of here.
    pub(crate) async fn send(
        &self,
        url: &Url,
        auth: Auth,
        throttle: Throttle,
        bound: Bound,
        request: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, ApiError> {
        let mut renewed = false;
        let mut waits = 0;
        loop {
            // A client that cannot be made (the proxy's settings) sent nothing.
            let client = self.http.client_for(url).await.map_err(|e| ApiError::Transient(format!("cannot make an HTTP client: {}", e.without_url())))?;
            let (request, sent_token) = match auth {
                Auth::Account => {
                    let token = self.token().await?;
                    (request(&client).bearer_auth(&token), Some(token))
                }
                Auth::Session => (request(&client), None),
            };
            let began = Instant::now();
            let sent = match bound {
                Bound::Whole(limit) => request.timeout(limit).send().await,
                Bound::Stall(limit) => match tokio::time::timeout(limit, request.send()).await {
                    Ok(sent) => sent,
                    Err(_) => {
                        self.reachability.note(RequestEnd::Unanswered { began });
                        return Err(ApiError::Transient(format!("Google Drive did not answer in {} s", limit.as_secs())));
                    }
                },
            };
            let response = match sent {
                Ok(response) => response,
                Err(e) => {
                    // A body whose content could not be read was given up here, and so was a request that could not be built: neither says whether Google answers.
                    if let Some(why) = ContentNotRead::find_in(&e) {
                        return Err(ApiError::PartNotRead(*why));
                    }
                    if !e.is_builder() {
                        self.reachability.note(RequestEnd::Unanswered { began });
                    }
                    return Err(ApiError::Transient(format!("cannot reach Google Drive: {}", e.without_url())));
                }
            };
            self.reachability.note(RequestEnd::Answered);
            let status = response.status();
            if status.is_success() || status.as_u16() == 308 {
                return Ok(response);
            }
            let refusal = read_refusal(response).await;
            match (refusal.status, auth) {
                (401, Auth::Account) if !renewed => {
                    renewed = true;
                    if let Some(token) = &sent_token {
                        self.tokens.reject(token).await;
                    }
                    continue;
                }
                _ if !refusal.is_wait() => return Err(ApiError::Answered(Box::new(refusal))),
                _ => {}
            }
            match throttle {
                Throttle::Return => {
                    self.pool.throttled(refusal.retry_after);
                    return Err(ApiError::Answered(Box::new(refusal)));
                }
                Throttle::Wait => {
                    waits += 1;
                    // Asked too many times: the last answer, which says to wait.
                    if waits >= self.retry.attempts {
                        self.pool.throttled(refusal.retry_after);
                        return Err(ApiError::Answered(Box::new(refusal)));
                    }
                    let wait = refusal.retry_after.unwrap_or(self.retry.default_wait).min(self.retry.max_wait);
                    self.pool.throttled(Some(wait));
                    tokio::time::sleep(wait).await;
                }
            }
        }
    }

    /// The account's access token. A token endpoint that does not answer is a try with no
    /// answer.
    async fn token(&self) -> Result<String, ApiError> {
        let began = Instant::now();
        self.tokens.access_token().await.map_err(|e| match e {
            AuthError::SignedOut => ApiError::SignedOut,
            AuthError::Locked => ApiError::Transient("the secret storage is locked".into()),
            AuthError::Unreachable(message) => {
                self.reachability.note(RequestEnd::Unanswered { began });
                ApiError::Transient(message)
            }
            AuthError::Transient(message) => ApiError::Transient(message),
        })
    }

    /// The answer of a metadata request, read as a `T`.
    pub(crate) async fn read_json<T: DeserializeOwned>(response: reqwest::Response) -> Result<T, ApiError> {
        json_answer::read_json(response).await.map_err(|e| ApiError::Transient(format!("unreadable answer of Google Drive: {e}")))
    }

    /// A `GET` of `url` with the account's token, its answer read as a `T`.
    pub(crate) async fn get_json<T: DeserializeOwned>(&self, url: &Url) -> Result<T, ApiError> {
        let response = self.send(url, Auth::Account, Throttle::Wait, Bound::Whole(API_TIMEOUT), |client| client.get(url.clone())).await?;
        Self::read_json(response).await
    }

    /// `drive/v3/<path…>`, each segment escaped.
    pub(crate) fn api_url(&self, segments: &[&str]) -> Url {
        self.url_under(&["drive", "v3"], segments)
    }

    /// `upload/drive/v3/<path…>`, each segment escaped.
    pub(crate) fn upload_url(&self, segments: &[&str]) -> Url {
        self.url_under(&["upload", "drive", "v3"], segments)
    }

    fn url_under(&self, root: &[&str], segments: &[&str]) -> Url {
        let mut url = self.base.clone();
        url.path_segments_mut().expect("the API's base is an address with a path").pop_if_empty().extend(root).extend(segments);
        url
    }

    /// Whether `address`, one an answer of Google gave, is on a host the account's token or
    /// its uploads may be sent to: the API's own, or Google's host of thumbnails.
    pub(crate) fn is_googles(&self, address: &Url) -> bool {
        let host = address.host_str().unwrap_or_default();
        address.scheme() == self.base.scheme() && (Some(host) == self.base.host_str() || host.ends_with(".googleusercontent.com"))
    }
}

/// What an answer that is no success says: its status, the reason of its first error, its
/// message and its `Retry-After`. A body that cannot be read leaves the reason empty and the
/// status for the message.
async fn read_refusal(response: reqwest::Response) -> ApiRefusal {
    let status = response.status().as_u16();
    let retry_after = response.headers().get(header::RETRY_AFTER).and_then(|value| value.to_str().ok()).and_then(|value| read_retry_after(value, SystemTime::now()));
    let body = tokio::time::timeout(ERROR_BODY_TIMEOUT, response.bytes()).await.ok().and_then(Result::ok);
    let detail = body.as_deref().and_then(|body| serde_json::from_slice::<ErrorBody>(body).ok()).map(|body| body.error);
    let reason = detail.as_ref().and_then(|detail| detail.errors.first()).map(|error| error.reason.clone()).unwrap_or_default();
    let message = detail.map(|detail| detail.message).filter(|message| !message.is_empty()).unwrap_or_else(|| format!("status {status}"));
    ApiRefusal { status, reason, message, retry_after }
}

/// The body of `response` as a stream whose every piece comes within [`STALL_TIMEOUT`].
fn stalling(response: reqwest::Response) -> impl futures_util::Stream<Item = std::io::Result<bytes::Bytes>> + Send {
    futures_util::stream::try_unfold(response, |mut response| async move {
        match tokio::time::timeout(STALL_TIMEOUT, response.chunk()).await {
            Ok(Ok(Some(chunk))) => Ok(Some((chunk, response))),
            Ok(Ok(None)) => Ok(None),
            Ok(Err(e)) => Err(std::io::Error::other(e.without_url())),
            Err(_) => Err(std::io::Error::new(std::io::ErrorKind::TimedOut, format!("nothing came for {} s", STALL_TIMEOUT.as_secs()))),
        }
    })
}

#[cfg(test)]
mod tests;
