//! A Nextcloud server, as one account asks it ([`WebDavClient`]): the one way a request leaves
//! (`send`), what an answer that is no success is ([`CloudError`]), and the requests
//! themselves: reads here, writes in [`writes`]. The answers that describe files are read in
//! [`multistatus`].
//!
//! Every request goes through the service's [`HttpClient`], which follows no redirect: the
//! password goes to the person's server and nowhere else. A password the server refuses is told
//! to its [`TokenSource`] and not sent again: the server slows down whoever keeps trying.
//!
//! **State owned:** who the account is at the server, once read; and until when the server asked to
//! wait, which whoever asks without being waited for goes by ([`WebDavClient::check_wait`]).
//!
//! **Tested without the rest**, against the fake server:
// test: a_refused_password_is_sent_once
// test: a_sign_in_the_server_sends_back_is_in_no_error
// test: the_signed_in_user_is_read_from_every_form_of_the_answer
// test: each_answer_of_the_server_is_its_cloud_error
// test: a_redirect_is_refused_and_not_followed
// test: a_content_is_read_whole_and_in_part
// test: a_content_is_not_waited_for_as_long_as_a_listing
// test: a_server_on_this_computer_is_asked_through_no_proxy
// test: a_reflected_value_is_not_in_a_profile_error
// test: verifying_an_upload_requires_exactly_the_advertised_bytes
// test: a_tag_or_hash_said_twice_in_a_write_answer_is_none
// test: a_receipt_is_read_as_the_id_it_names

pub mod multistatus;
pub(crate) mod writes;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use futures_util::TryStreamExt;
use k1drive_cloud::reachability::{Reachability, RequestEnd};
use k1drive_cloud::timestamps::read_retry_after;
use k1drive_cloud::transfer_pool::{Direction, TransferPool, DEFAULT_CEILING};
use k1drive_cloud::{CloudError, ContentNotRead};
use k1drive_oauth::token::{AuthError, TokenSource};
use k1drive_proxy::http_client::HttpClient;
use reqwest::{header, Method, Response, StatusCode};
use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt};
use url::Url;

use crate::server_address::ServerAddress;
use crate::sign_in::Credentials;
use multistatus::{decoded_path, is_all_done, read_etag, read_multistatus, DavEntry, DavKind, NAMESPACES, PROPERTIES, PROPERTIES_AND_STATE};

/// The longest a request waits for its answer: the first listing of a large folder takes the
/// server a while.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(120);

/// The longest a program that opens a file waits for an answer: one about the file, and one with
/// its content. As with the other services.
const CONTENT_ANSWER_TIMEOUT: Duration = Duration::from_secs(60);

/// The bound on a request that sends a content: 10 MiB in 10 minutes needs about 140 kbit/s.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(600);

/// The longest a body waits for its next piece.
const STALL_TIMEOUT: Duration = Duration::from_secs(60);

/// How long to wait where the server asks to and does not say how long.
const WAIT_NOT_SAID: Duration = Duration::from_secs(30);

/// The largest preview taken.
const MAX_PREVIEW_BYTES: u64 = 4 * 1024 * 1024;

/// Who the account is at the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedInUser {
    /// The user's id, which the addresses of their files hold. It may not be the name they sign
    /// in with.
    pub id: String,
    pub display_name: String,
    pub email: String,
    pub used: u64,
    /// The limit; `None` where there is none.
    pub limit: Option<u64>,
}

/// A folder, with what is directly in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderListing {
    pub folder: DavEntry,
    pub children: Vec<(String, DavEntry)>,
}

/// The bytes of a content, from `served_from`.
pub struct Download {
    pub served_from: u64,
    /// The tag of the content the bytes are of.
    pub etag: Option<String>,
    pub stream: Box<dyn AsyncRead + Send + Unpin>,
}

/// The requests of one account. A path is relative to the person's files, unescaped, its names
/// parted by `/`; the empty one is their root.
#[derive(Clone)]
pub struct WebDavClient {
    http: HttpClient,
    server: ServerAddress,
    /// Gives the account's name and app password, as one text ([`Credentials::to_secret`]).
    credentials: Arc<dyn TokenSource>,
    pool: Arc<TransferPool>,
    reachability: Arc<Reachability>,
    user: Arc<OnceLock<String>>,
    quiet_until: Arc<Mutex<Option<Instant>>>,
}

impl WebDavClient {
    pub fn new(server: ServerAddress, credentials: Arc<dyn TokenSource>, http: &HttpClient) -> Self {
        Self { http: http.clone(), server, credentials, pool: TransferPool::new(DEFAULT_CEILING), reachability: Reachability::new(), user: Arc::default(), quiet_until: Arc::default() }
    }

    /// This client reports into `pool`, the account's.
    pub fn with_pool(mut self, pool: Arc<TransferPool>) -> Self {
        self.pool = pool;
        self
    }

    /// This client tells `reachability`, the account's, how each request ended.
    pub fn with_reachability(mut self, reachability: Arc<Reachability>) -> Self {
        self.reachability = reachability;
        self
    }

    pub fn http(&self) -> &HttpClient {
        &self.http
    }

    pub fn server(&self) -> &ServerAddress {
        &self.server
    }

    /// Refused while the time the server asked to wait for is not over: what nobody waits for is not
    /// asked then.
    pub(crate) fn check_wait(&self) -> Result<(), CloudError> {
        let left = crate::lock(&self.quiet_until).map(|until| until.saturating_duration_since(Instant::now())).filter(|left| !left.is_zero());
        match left {
            Some(left) => Err(CloudError::Throttled { retry_after: Some(left) }),
            None => Ok(()),
        }
    }

    /// Who is signed in, and how full their drive is.
    pub async fn read_user(&self) -> Result<SignedInUser, CloudError> {
        let mut url = self.server.under(["ocs", "v2.php", "cloud", "user"]);
        url.set_query(Some("format=json"));
        let response = self.send(&url, |client| client.get(url.clone()).header("OCS-APIRequest", "true")).await?;
        let answer = decode_user(&self.read_body(response).await?)?;
        let data = answer.ocs.data;
        if data.id.is_empty() {
            return Err(CloudError::Failed("Nextcloud did not say who is signed in".into()));
        }
        let _ = self.user.set(data.id.clone());
        let size = |value: f64| if value > 0.0 { value as u64 } else { 0 };
        let used = size(data.quota.used);
        // A limit below zero is none, one not known or one not computed.
        let limit = data.quota.quota.filter(|limit| *limit >= 0.0).map(size);
        let display_name = data.display_name.or(data.displayname).unwrap_or_else(|| data.id.clone());
        Ok(SignedInUser { id: data.id, display_name, email: data.email.unwrap_or_default(), used, limit })
    }

    /// The user's id, read when first needed.
    pub async fn user_id(&self) -> Result<String, CloudError> {
        match self.user.get() {
            Some(id) => Ok(id.clone()),
            None => Ok(self.read_user().await?.id),
        }
    }

    /// The item at `path`.
    pub async fn read_entry(&self, path: &str) -> Result<DavEntry, CloudError> {
        let url = self.file_url(path).await?;
        let wanted = decoded_path(&url);
        let entries = self.propfind(CONTENT_ANSWER_TIMEOUT, &url, "0", PROPERTIES_AND_STATE).await?;
        entries.into_iter().find(|entry| Some(&entry.path) == wanted.as_ref()).ok_or_else(|| CloudError::Transient("Nextcloud's answer does not hold the item asked for".into()))
    }

    /// The folder at `path` with what is in it. An answer that holds anything not directly in
    /// the folder is refused.
    pub async fn list_folder(&self, path: &str) -> Result<FolderListing, CloudError> {
        let url = self.file_url(path).await?;
        let at = decoded_path(&url).unwrap_or_default();
        let (mut folder, mut children) = (None, Vec::new());
        for entry in self.propfind(ANSWER_TIMEOUT, &url, "1", PROPERTIES_AND_STATE).await? {
            if entry.path == at {
                folder = Some(entry);
                continue;
            }
            let name = entry.path.strip_prefix(&at).and_then(|rest| rest.strip_prefix('/')).filter(|name| !name.is_empty() && !name.contains('/'));
            match name.map(str::to_owned) {
                Some(name) => children.push((name, entry)),
                None => return Err(CloudError::Transient("Nextcloud's listing holds an item of another folder".into())),
            }
        }
        match folder {
            Some(folder) if matches!(folder.kind, DavKind::Folder { .. }) => Ok(FolderListing { folder, children }),
            // A file is at that path by now.
            Some(_) => Err(CloudError::NotFound),
            None => Err(CloudError::Transient("Nextcloud's listing does not hold the folder itself".into())),
        }
    }

    /// Where the item `id` is now; `None` where the person has none of that id.
    pub async fn find_path(&self, id: &str) -> Result<Option<String>, CloudError> {
        Ok(self.find_paths(&[id]).await?.remove(id))
    }

    /// Where each of `ids` is now, in one request; one the person has none of is left out. Of an item
    /// that is in two places, one. An answer that does not fit the question is refused: it says
    /// nothing of what it leaves out.
    pub async fn find_paths(&self, ids: &[&str]) -> Result<HashMap<String, String>, CloudError> {
        if let Some(id) = ids.iter().find(|id| id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit())) {
            return Err(CloudError::Failed(format!("{id:?} is no id of an item of Nextcloud")));
        }
        let asked: Vec<String> = ids.iter().map(|id| format!("<d:eq><d:prop><oc:fileid/></d:prop><d:literal>{id}</d:literal></d:eq>")).collect();
        let condition = match &asked[..] {
            [] => return Ok(HashMap::new()),
            [one] => one.clone(),
            several => format!("<d:or>{}</d:or>", several.concat()),
        };
        let user = self.user_id().await?;
        let root = decoded_path(&self.file_url("").await?).unwrap_or_default();
        let url = self.server.under(["remote.php", "dav", ""]);
        let user_url = self.server.under([user.as_str()]);
        let escaped_user = user_url.path().rsplit('/').next().unwrap_or_default();
        let body = format!(
            r#"<?xml version="1.0"?><d:searchrequest {NAMESPACES}><d:basicsearch><d:select>{PROPERTIES}</d:select><d:from><d:scope><d:href>/files/{}</d:href><d:depth>infinity</d:depth></d:scope></d:from><d:where>{condition}</d:where><d:orderby/></d:basicsearch></d:searchrequest>"#,
            escape_xml(escaped_user),
        );
        // An HTTP failure concerns the SEARCH endpoint. Only an answer can omit an id.
        let entries = self.read_entries(ANSWER_TIMEOUT, &url, method("SEARCH"), None, body).await.map_err(|error| match error {
            CloudError::NotFound => CloudError::Transient("Nextcloud could not search for the requested items".into()),
            error => error,
        })?;
        let asked: HashSet<&str> = ids.iter().copied().collect();
        let mut paths = HashMap::new();
        for entry in entries {
            let path = entry.path.strip_prefix(&root).filter(|path| path.is_empty() || path.starts_with('/')).filter(|_| asked.contains(entry.id.as_str()));
            let path = path.ok_or_else(|| CloudError::Transient("Nextcloud's answer holds an item that was not looked for".into()))?.trim_start_matches('/').to_owned();
            paths.insert(entry.id, path);
        }
        Ok(paths)
    }

    /// The bytes of the file at `path` from `from` up to `end` (not included), or to its end.
    pub async fn download(&self, path: &str, from: u64, end: Option<u64>) -> Result<Download, CloudError> {
        let url = self.file_url(path).await?;
        // `Range` names the last byte wanted, not the first one past it.
        let range = match end {
            Some(end) if end <= from => return Ok(Download { served_from: from, etag: None, stream: Box::new(tokio::io::empty()) }),
            Some(end) => Some(format!("bytes={from}-{}", end - 1)),
            None if from > 0 => Some(format!("bytes={from}-")),
            None => None,
        };
        let response = self
            .send_within(CONTENT_ANSWER_TIMEOUT, &url, |client| match &range {
                Some(range) => client.get(url.clone()).header(header::RANGE, range.as_str()),
                None => client.get(url.clone()),
            })
            .await?;
        let etag = one_header(&response, header::ETAG).and_then(read_etag);
        let is_part = response.status() == StatusCode::PARTIAL_CONTENT;
        let served_from = if is_part { content_range_start(&response).ok_or_else(|| CloudError::Transient("a partial answer without a readable Content-Range".into()))? } else { from };
        let mut stream = self.body(response);
        if !is_part && from > 0 {
            // The server ignored the range, as it may: what is before it is skipped.
            let skipped = tokio::io::copy(&mut (&mut stream).take(from), &mut tokio::io::sink()).await.map_err(|e| CloudError::Transient(e.to_string()))?;
            if skipped != from {
                return Err(CloudError::Transient(format!("the body ended after {skipped} of the {from} bytes to skip")));
            }
        }
        // No more than was asked for, whatever the server sends.
        let stream = match end {
            Some(end) => Box::new(stream.take(end.saturating_sub(served_from))),
            None => stream,
        };
        Ok(Download { served_from, etag, stream })
    }

    /// The server's small picture of the file `id`, at most `pixels` wide and high; `None` where
    /// it makes none.
    pub async fn preview(&self, id: &str, pixels: u32) -> Result<Option<Vec<u8>>, CloudError> {
        let mut url = self.server.under(["index.php", "core", "preview"]);
        url.query_pairs_mut().append_pair("fileId", id).append_pair("x", &pixels.to_string()).append_pair("y", &pixels.to_string()).append_pair("a", "1").append_pair("forceIcon", "0");
        let response = match self.send(&url, |client| client.get(url.clone())).await {
            Ok(response) => response,
            Err(CloudError::NotFound | CloudError::Refused(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut bytes = Vec::new();
        self.body(response).take(MAX_PREVIEW_BYTES + 1).read_to_end(&mut bytes).await.map_err(|e| CloudError::Transient(format!("the preview stopped: {e}")))?;
        Ok((!bytes.is_empty() && bytes.len() as u64 <= MAX_PREVIEW_BYTES).then_some(bytes))
    }

    async fn file_url(&self, path: &str) -> Result<Url, CloudError> {
        let user = self.user_id().await?;
        Ok(self.server.under(["remote.php", "dav", "files", &user].into_iter().chain(path.split('/').filter(|name| !name.is_empty()))))
    }

    async fn propfind(&self, limit: Duration, url: &Url, depth: &'static str, properties: &str) -> Result<Vec<DavEntry>, CloudError> {
        let body = format!(r#"<?xml version="1.0"?><d:propfind {NAMESPACES}>{properties}</d:propfind>"#);
        self.read_entries(limit, url, method("PROPFIND"), Some(depth), body).await
    }

    async fn read_entries(&self, limit: Duration, url: &Url, method: Method, depth: Option<&'static str>, body: String) -> Result<Vec<DavEntry>, CloudError> {
        let response = self
            .send_within(limit, url, |client| {
                let request = client.request(method.clone(), url.clone()).header(header::CONTENT_TYPE, "text/xml; charset=utf-8").body(body.clone());
                match depth {
                    Some(depth) => request.header("Depth", depth),
                    None => request,
                }
            })
            .await?;
        if response.status() != StatusCode::MULTI_STATUS {
            return Err(CloudError::Transient(format!("Nextcloud answered a question about files with status {}", response.status().as_u16())));
        }
        let answer = self.read_body(response).await?;
        let answer = std::str::from_utf8(&answer).map_err(|_| CloudError::Transient("unreadable answer of Nextcloud: it is no UTF-8".into()))?;
        read_multistatus(answer, url).map_err(|e| CloudError::Transient(format!("unreadable answer of Nextcloud: {e}")))
    }

    /// Whether the write of the item at `url` answered with `response` is done: a server may carry
    /// out a part of it, and says so in an answer that is a success by its status.
    async fn finish(&self, response: Response, url: &Url) -> Result<(), CloudError> {
        self.finish_setting(response, url, &[]).await
    }

    /// [`finish`](Self::finish), where the write sets `properties`: each must be said to be set.
    async fn finish_setting(&self, response: Response, url: &Url, properties: &[(&str, &str)]) -> Result<(), CloudError> {
        if response.status() != StatusCode::MULTI_STATUS {
            return check_done(response.status());
        }
        let answer = self.read_body(response).await?;
        let answer = std::str::from_utf8(&answer).map_err(|_| CloudError::Transient("unreadable write answer from Nextcloud".into()))?;
        match is_all_done(answer, url, properties) {
            Ok(true) => Ok(()),
            Ok(false) => Err(CloudError::Transient("Nextcloud did not do all that was asked".into())),
            Err(e) => Err(CloudError::Transient(format!("unreadable answer of Nextcloud: {e}"))),
        }
    }

    /// [`send_within`](Self::send_within) the time a question takes.
    async fn send(&self, url: &Url, request: impl FnOnce(&reqwest::Client) -> reqwest::RequestBuilder) -> Result<Response, CloudError> {
        self.send_within(ANSWER_TIMEOUT, url, request).await
    }

    /// Sends what `request` makes, once, with the account's name and password, its answer within
    /// `limit`. Anything but a success is its [`CloudError`].
    async fn send_within(&self, limit: Duration, url: &Url, request: impl FnOnce(&reqwest::Client) -> reqwest::RequestBuilder) -> Result<Response, CloudError> {
        let client = ServerAddress::client_for(&self.http, url).await.map_err(|e| CloudError::Transient(format!("cannot make an HTTP client: {}", e.without_url())))?;
        let secret = self.credentials.access_token().await.map_err(|e| match e {
            AuthError::SignedOut => CloudError::SignedOut,
            AuthError::Locked => CloudError::Transient("the secret storage is locked".into()),
            AuthError::Unreachable(message) | AuthError::Transient(message) => CloudError::Transient(message),
        })?;
        let credentials = Credentials::from_secret(&secret).ok_or(CloudError::SignedOut)?;
        let began = Instant::now();
        let response = match tokio::time::timeout(limit, request(&client).basic_auth(credentials.login(), Some(credentials.password())).send()).await {
            Ok(Ok(response)) => response,
            Ok(Err(e)) => {
                // A content that could not be read is the disk's trouble, not the server's.
                if let Some(why) = ContentNotRead::find_in(&e) {
                    return Err(CloudError::UploadPartNotRead(*why));
                }
                if !e.is_builder() {
                    self.reachability.note(RequestEnd::Unanswered { began });
                }
                return Err(CloudError::Transient(format!("cannot reach Nextcloud: {}", e.without_url())));
            }
            Err(_) => {
                self.reachability.note(RequestEnd::Unanswered { began });
                return Err(CloudError::Transient(format!("Nextcloud did not answer in {} s", limit.as_secs())));
            }
        };
        self.reachability.note(RequestEnd::Answered);
        if response.status().is_success() {
            return Ok(response);
        }
        if response.status() == StatusCode::UNAUTHORIZED {
            self.credentials.reject(&secret).await;
            return Err(CloudError::SignedOut);
        }
        Err(self.refusal(response))
    }

    /// The status and retry interval suffice. A body can repeat credentials in any encoding.
    fn refusal(&self, response: Response) -> CloudError {
        let status = response.status().as_u16();
        let retry_after = response.headers().get(header::RETRY_AFTER).and_then(|value| value.to_str().ok()).and_then(|value| read_retry_after(value, SystemTime::now()));
        let message = format!("status {status}");
        let said = format!("Nextcloud answered with {message}");
        match status {
            300..=399 => CloudError::Failed("the server sends requests on to another address: use that address for the account".into()),
            429 => {
                self.pool.throttled(retry_after);
                *crate::lock(&self.quiet_until) = Some(Instant::now() + retry_after.unwrap_or(WAIT_NOT_SAID));
                CloudError::Throttled { retry_after }
            }
            403 => CloudError::Forbidden,
            // 409: the folder a write names is not there.
            404 | 409 => CloudError::NotFound,
            413 => CloudError::TooLarge,
            412 => CloudError::ItemChanged,
            423 => CloudError::Locked,
            507 => CloudError::NoSpace,
            400 => CloudError::Refused(message),
            // 503 is the server in maintenance: nothing of what it answers then is the drive's state.
            408 | 416 | 500..=599 => CloudError::Transient(said),
            _ => CloudError::Failed(said),
        }
    }

    async fn read_body(&self, response: Response) -> Result<Vec<u8>, CloudError> {
        let mut bytes = Vec::new();
        self.body(response).read_to_end(&mut bytes).await.map_err(|e| CloudError::Transient(format!("Nextcloud's answer stopped: {e}")))?;
        Ok(bytes)
    }

    /// The body of `response`, every piece of it within [`STALL_TIMEOUT`], the pool told of it.
    fn body(&self, response: Response) -> Box<dyn AsyncRead + Send + Unpin> {
        let pool = Arc::clone(&self.pool);
        let stream = stalling(response).inspect_ok(move |chunk| pool.moved(Direction::Down, chunk.len() as u64));
        Box::new(tokio_util::io::StreamReader::new(Box::pin(stream)))
    }
}

fn stalling(response: Response) -> impl futures_util::Stream<Item = std::io::Result<bytes::Bytes>> + Send {
    futures_util::stream::try_unfold(response, |mut response| async move {
        match tokio::time::timeout(STALL_TIMEOUT, response.chunk()).await {
            Ok(Ok(Some(chunk))) => Ok(Some((chunk, response))),
            Ok(Ok(None)) => Ok(None),
            Ok(Err(e)) => Err(std::io::Error::other(e.without_url())),
            Err(_) => Err(std::io::Error::new(std::io::ErrorKind::TimedOut, format!("nothing came for {} s", STALL_TIMEOUT.as_secs()))),
        }
    })
}

/// The first byte a `Content-Range: bytes <first>-<last>/<size>` says the body starts at.
fn content_range_start(response: &Response) -> Option<u64> {
    let value = response.headers().get(header::CONTENT_RANGE)?.to_str().ok()?;
    value.strip_prefix("bytes ")?.split('-').next()?.trim().parse().ok()
}

/// Whether `status`, a success, says of itself that a write is done.
/// The field `name` of `response`, where it is said once and readable: two would be two answers.
fn one_header(response: &Response, name: impl header::AsHeaderName) -> Option<&str> {
    let mut values = response.headers().get_all(name).iter();
    let value = values.next()?;
    values.next().is_none().then(|| value.to_str().ok()).flatten()
}

fn check_done(status: StatusCode) -> Result<(), CloudError> {
    match status {
        StatusCode::OK | StatusCode::CREATED | StatusCode::NO_CONTENT => Ok(()),
        _ => Err(CloudError::Transient(format!("Nextcloud answered a write with status {}", status.as_u16()))),
    }
}

/// A method of WebDAV, which `reqwest` has no constant for.
fn method(name: &'static str) -> Method {
    Method::from_bytes(name.as_bytes()).expect("a method's name is letters")
}

fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Decoder diagnostics can include the rejected value verbatim.
fn decode_user(body: &[u8]) -> Result<OcsAnswer, CloudError> {
    serde_json::from_slice(body).map_err(|_| CloudError::Transient("unreadable account information from Nextcloud".into()))
}

#[derive(Deserialize)]
struct OcsAnswer {
    ocs: OcsBody,
}

#[derive(Deserialize)]
struct OcsBody {
    data: OcsUser,
}

#[derive(Deserialize)]
struct OcsUser {
    #[serde(default)]
    id: String,
    /// The server writes the name under both words, or under one of them.
    #[serde(default, rename = "display-name")]
    display_name: Option<String>,
    #[serde(default)]
    displayname: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    quota: OcsQuota,
}

/// Figures the server writes as whole numbers or, when they are large, as fractions.
#[derive(Deserialize, Default)]
struct OcsQuota {
    #[serde(default)]
    used: f64,
    #[serde(default)]
    quota: Option<f64>,
}

#[cfg(test)]
mod tests;
