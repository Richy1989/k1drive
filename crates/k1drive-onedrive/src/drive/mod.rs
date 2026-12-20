//! Microsoft Graph's drive API, of one drive: the account's own or another its token reaches
//! ([`DriveAddress`]). Reads live here: the delta feed of the drive and of one folder, one item's
//! metadata, a file's bytes from an offset, and the `/content` redirect. Who may do what with an
//! item is read in [`permissions`].
//! Writes live in [`mod@write`] (folders, rename, move, delete) and [`upload`]
//! (upload sessions); the daemon's steps towards OneDrive call them, and the scope stays `Files.Read` until an account is switched
//! to read-write. A file's revisions, and the restore of one, are in [`revisions`]; what a write is
//! guarded with (`If-Match`), in [`write_guard`].

mod account;
mod drive_address;
mod error;
pub mod item;
mod permissions;
mod revisions;
mod send;
pub mod socket;
mod upload;
mod write;
mod write_guard;

use std::sync::Arc;
use std::time::Duration;

use futures_util::TryStreamExt;
use k1drive_proxy::http_client::HttpClient;
use k1drive_proxy::json_answer::read_json;
use reqwest::header;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt};
use url::Url;

pub use drive_address::DriveAddress;
pub use error::{Detail, DriveError, Status};
pub use item::{DriveItem, PackageFacet};
pub use permissions::Permission;
pub use revisions::FileRevision;
pub use send::RetryPolicy;
pub use upload::{FragmentOutcome, FRAGMENT_SIZE, FRAGMENT_UNIT};
pub use write::{ItemChange, WriteError};
pub(crate) use write_guard::if_match;

use error::{classify, graph_error, Kind};
use send::{Auth, Bound, Throttle};

use k1drive_cloud::transfer_pool::{Direction, TransferPool};
use k1drive_cloud::DriveId;
use k1drive_cloud::reachability::Reachability;
use k1drive_oauth::token::TokenSource;

/// Where a delta request starts: the beginning (a full listing), or a link
/// Graph handed out earlier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeltaFrom {
    Start,
    Link(String),
}

#[derive(Debug)]
pub struct DeltaPage {
    pub items: Vec<DriveItem>,
    pub next: DeltaNext,
}

/// What follows a page: another page, or the end of the feed with the link to
/// ask from next time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeltaNext {
    Page(String),
    Done(String),
}

/// A file's bytes, and the offset the first of them belongs at (`served_from`).
pub struct Download {
    pub served_from: u64,
    pub stream: Box<dyn AsyncRead + Send + Unpin>,
}

/// What Graph answered for a thumbnail, once the answer is final for this
/// version of the item ([`DriveClient::thumbnail`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Thumbnail {
    /// The thumbnail's bytes, not yet decoded.
    Image(Vec<u8>),
    /// Graph has none (`404`), or its body is over [`MAX_THUMBNAIL_BYTES`].
    None,
    /// Any other `4xx` but `401`, `408` and `429`: Graph will not make one
    /// at this size (`406` for some items at `c512x512`).
    Refused(Status),
}

/// The cap on `thumbnail`'s body: far more than any
/// real `c512x512` JPEG, small enough to bound memory against an oversized
/// or malicious answer.
const MAX_THUMBNAIL_BYTES: u64 = 8 * 1024 * 1024;

/// Graph's header that has a listing name the shortcuts the person added to their files
/// (`docs/design/shared-folders.md` §1.2): without it a work or school account leaves out a
/// shortcut into a library, and abraunegg found a personal one to leave them all out from
/// March 2025. Sent with every delta.
const SHORTCUTS_LISTED: (&str, &str) = ("Prefer", "Include-Feature=AddToOneDrive");

/// The bound on a metadata call, its answer read: an answer is small.
const API_TIMEOUT: Duration = Duration::from_secs(60);

/// The bound on one upload request: a 10 MiB fragment in 10 minutes needs
/// about 140 kbit/s. On the whole request rather than on a stall, since nothing comes
/// back while the body goes out.
const UPLOAD_REQUEST_TIMEOUT: Duration = Duration::from_secs(600);

/// The longest a download or a thumbnail waits for its answer, and then for each piece of
/// its body: a large file takes minutes, but a connection this still has stalled.
const STALL_TIMEOUT: Duration = Duration::from_secs(60);

/// Graph and OneDrive's requests of one account. They go through the service's
/// [`HttpClient`], and so through the proxy each host goes through; each one is bounded in
/// time as it is sent ([`send::Bound`]). No redirect is followed by the client: `/content`'s
/// `302` is read rather than followed with a token.
#[derive(Clone)]
pub struct DriveClient {
    http: HttpClient,
    base: Url,
    /// The drive every request of an item, the feed, the quota and the socket names.
    address: DriveAddress,
    tokens: Arc<dyn TokenSource>,
    retry: RetryPolicy,
    /// The account's transfer pool (`k1drive_cloud::transfer_pool`): told of every `429`/`503`
    /// and of the bytes that move. A pool of its own until the account's is set
    /// ([`with_pool`](Self::with_pool)).
    pool: Arc<TransferPool>,
    /// Whether Microsoft answers the account's requests (`k1drive_cloud::reachability`): told of
    /// how each try of a request ended. One of its own until the account's is set
    /// ([`with_reachability`](Self::with_reachability)).
    reachability: Arc<Reachability>,
}

#[derive(Deserialize)]
struct DeltaBody {
    value: Vec<DriveItem>,
    #[serde(rename = "@odata.nextLink")]
    next_link: Option<String>,
    #[serde(rename = "@odata.deltaLink")]
    delta_link: Option<String>,
}

#[derive(Deserialize)]
struct DriveBody {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveTypeBody {
    #[serde(default)]
    drive_type: String,
}

/// The drive's quota as Graph gives it (`GET /me/drive`): what the upload queue decides a full
/// OneDrive by. `remaining` is Graph's own figure, never `total - used`.
///
/// Work accounts are given figures below 0, and some are given none, where the organization
/// limits what is said. A figure below 0 is as one left out, `remaining` too: it says nothing of
/// what is left, and read as nothing left it would hold every upload of a drive that has space.
/// A full drive's `state` says so.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(from = "GraphQuota")]
pub struct DriveQuota {
    /// 0 when Graph left it out.
    pub total: u64,
    /// 0 when Graph left it out.
    pub used: u64,
    /// `None` when Graph left it out.
    pub remaining: Option<u64>,
    /// `normal`, `nearing`, `critical` or `exceeded`; empty when Graph left it out.
    pub state: String,
    /// What the recycle bin takes; `None` when Graph left it out.
    pub deleted: Option<u64>,
}

/// A `quota` as Graph sends it.
#[derive(Deserialize)]
struct GraphQuota {
    total: Option<i64>,
    used: Option<i64>,
    remaining: Option<i64>,
    state: Option<String>,
    deleted: Option<i64>,
}

impl From<GraphQuota> for DriveQuota {
    fn from(quota: GraphQuota) -> Self {
        DriveQuota {
            total: item::valid_size(quota.total).unwrap_or(0),
            used: item::valid_size(quota.used).unwrap_or(0),
            remaining: item::valid_size(quota.remaining),
            state: quota.state.unwrap_or_default(),
            deleted: item::valid_size(quota.deleted),
        }
    }
}

#[derive(Deserialize)]
struct QuotaBody {
    quota: Option<DriveQuota>,
}

impl DriveClient {
    /// `base` is Graph's root, ending in `/` (`https://graph.microsoft.com/v1.0/`); `http` is
    /// the service's client, whose connections it shares.
    pub fn new(base: Url, tokens: Arc<dyn TokenSource>, http: &HttpClient) -> Self {
        let pool = TransferPool::new(k1drive_cloud::transfer_pool::DEFAULT_CEILING);
        Self { http: http.clone(), base, address: DriveAddress::Own, tokens, retry: RetryPolicy::default(), pool, reachability: Reachability::new() }
    }

    /// This client asks the drive `id`, another one the account's token reaches, on the same
    /// tokens, pool and reachability.
    pub fn with_drive(mut self, id: DriveId) -> Self {
        self.address = DriveAddress::ById(id);
        self
    }

    /// The drive this client asks.
    pub fn address(&self) -> &DriveAddress {
        &self.address
    }

    /// The client its requests go through, and the notification socket
    /// ([`socket::NotificationSocket::connect`]).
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

    /// Whether Microsoft answers the account's requests.
    pub fn reachability(&self) -> &Arc<Reachability> {
        &self.reachability
    }

    pub fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    /// The drive's id: its id alone is asked for. A drive the token does not reach is refused.
    pub async fn drive_id(&self) -> Result<String, DriveError> {
        let body: DriveBody = self.get_json(self.drive_url(&[], Some("$select=id"))?).await?;
        Ok(body.id)
    }

    /// The `driveType` of the signed-in account's own drive, whatever drive this client asks:
    /// `personal`, `business`, or what else Graph says.
    pub async fn own_drive_type(&self) -> Result<String, DriveError> {
        let url = DriveAddress::Own.url(&self.base, &[], Some("$select=driveType")).map_err(|e| DriveError::Failed(e.into()))?;
        let body: DriveTypeBody = self.get_json(url).await?;
        Ok(body.drive_type)
    }

    /// The drive's quota: one request, which asks for the quota alone.
    pub async fn quota(&self) -> Result<DriveQuota, DriveError> {
        let body: QuotaBody = self.get_json(self.drive_url(&[], Some("$select=quota"))?).await?;
        Ok(body.quota.unwrap_or_default())
    }

    /// A page of the drive's delta, from its root.
    pub async fn delta(&self, from: &DeltaFrom) -> Result<DeltaPage, DriveError> {
        let start = self.drive_url(&["root", "delta"], None)?;
        self.delta_page(start, from).await
    }

    /// A page of the delta of the folder `id` and of what is below it: a shared folder's,
    /// in its owner's drive (`docs/design/shared-folders.md` §3.4).
    pub async fn folder_delta(&self, id: &str, from: &DeltaFrom) -> Result<DeltaPage, DriveError> {
        let start = self.item_url(id, Some("delta"))?;
        self.delta_page(start, from).await
    }

    /// A page of a delta that starts at `start`, or goes on from a link Graph gave.
    async fn delta_page(&self, start: Url, from: &DeltaFrom) -> Result<DeltaPage, DriveError> {
        let url = match from {
            DeltaFrom::Start => start,
            DeltaFrom::Link(link) => self.same_host(link)?,
        };
        let body: DeltaBody = self.get_json_with(url, Some(SHORTCUTS_LISTED)).await?;
        let next = match (body.next_link, body.delta_link) {
            (Some(next), _) => DeltaNext::Page(next),
            (None, Some(done)) => DeltaNext::Done(done),
            (None, None) => {
                return Err(DriveError::Failed(
                    "a delta page carried neither a next link nor a delta link".into(),
                ))
            }
        };
        Ok(DeltaPage { items: body.value, next })
    }

    pub async fn item(&self, id: &str) -> Result<DriveItem, DriveError> {
        self.get_json(self.item_url(id, None)?).await
    }

    /// The drive's root folder: what the account's folder itself shows.
    pub async fn root_item(&self) -> Result<DriveItem, DriveError> {
        self.get_json(self.drive_url(&["root"], None)?).await
    }

    /// The item called `name` in the folder `parent_id`: what a create that
    /// found the name taken looks at.
    pub async fn child(&self, parent_id: &str, name: &str) -> Result<DriveItem, DriveError> {
        self.get_json(self.child_url(parent_id, name, None)?).await
    }

    /// Where `/items/{id}/content` redirects to — for an item whose metadata
    /// carried no download URL.
    pub async fn content_url(&self, id: &str) -> Result<String, DriveError> {
        let url = self.item_url(id, Some("content"))?;
        let response = self.send(&url, Auth::Account, Throttle::Wait, Bound::Whole(API_TIMEOUT), |client| client.get(url.clone())).await?;
        let status = Status::of(&response);
        if status.is_redirection() {
            return response
                .headers()
                .get(header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
                .ok_or_else(|| DriveError::Failed("a redirect without a Location".into()));
        }
        match classify(status, "") {
            Kind::NotFound => Err(DriveError::NotFound),
            _ => Err(refused(format!("content returned {status}"), status, "")),
        }
    }

    /// The bytes behind a pre-authenticated download URL, from `from` on — to
    /// the end of the file, or up to `end` (the first byte not wanted: a piece
    /// of a download in parts). The URL carries its own
    /// authorisation; the account's token is never sent to it.
    pub async fn download(&self, url: &str, from: u64, end: Option<u64>) -> Result<Download, DriveError> {
        let url = Url::parse(url)
            .map_err(|e| DriveError::Failed(format!("a download URL from Graph cannot be parsed: {e}").into()))?;
        if end.is_some_and(|end| end <= from) {
            return Ok(Download { served_from: from, stream: Box::new(tokio::io::empty()) });
        }
        // `Range` names the last byte wanted, not the first one past it.
        let range = match end {
            Some(end) => Some(format!("bytes={from}-{}", end - 1)),
            None if from > 0 => Some(format!("bytes={from}-")),
            None => None,
        };
        let response = self
            .send(&url, Auth::Link, Throttle::Wait, Bound::Stall(STALL_TIMEOUT), |client| {
                let request = client.get(url.clone());
                match &range {
                    Some(range) => request.header(header::RANGE, range.as_str()),
                    None => request,
                }
            })
            .await?;
        // No more than was asked for, whatever the server sends.
        let bounded = |stream: Box<dyn AsyncRead + Send + Unpin>, start: u64| -> Box<dyn AsyncRead + Send + Unpin> {
            match end {
                Some(end) => Box::new(stream.take(end.saturating_sub(start))),
                None => stream,
            }
        };
        let status = Status::of(&response);
        match status.code() {
            206 => {
                let start = content_range_start(response.headers())
                    .ok_or_else(|| DriveError::Failed("a partial answer without a readable Content-Range".into()))?;
                Ok(Download { served_from: start, stream: bounded(self.body(response), start) })
            }
            200 => {
                let mut stream = self.body(response);
                if from > 0 {
                    // The server ignored the range, as it may.
                    // Skip what is already on disk, so that the stream starts
                    // where this says it does.
                    let skipped = tokio::io::copy(&mut (&mut stream).take(from), &mut tokio::io::sink())
                        .await
                        .map_err(|e| DriveError::Transient(e.to_string().into()))?;
                    if skipped != from {
                        return Err(DriveError::Transient(
                            format!("the body ended after {skipped} of the {from} bytes to skip").into(),
                        ));
                    }
                }
                Ok(Download { served_from: from, stream: bounded(stream, from) })
            }
            _ => match classify(status, "") {
                // Asked from the end of the file or past it: nothing to serve.
                Kind::RangeNotSatisfiable => Ok(Download { served_from: from, stream: Box::new(tokio::io::empty()) }),
                Kind::Unauthorized | Kind::Forbidden | Kind::NotFound | Kind::Gone => Err(DriveError::UrlExpired),
                _ => Err(refused(format!("the download returned {status}"), status, "")),
            },
        }
    }

    /// Graph's own thumbnail of an item at `size` (`c512x512`: fits in 512
    /// by 512, aspect kept; `large`: Graph's named size, up to 800 px).
    /// Answers that settle the question for this version of the item come
    /// back as `Ok` — the bytes, [`Thumbnail::None`] (a 404, or a body too
    /// large to be worth decoding) or [`Thumbnail::Refused`] (any other 4xx
    /// but `401`, `408` and `429`); a passing trouble (no answer, `401`,
    /// `408`, `429`, 5xx) is an `Err`, worth asking again later. Graph may
    /// redirect to the bytes on another host (a CDN, not Graph): followed by
    /// hand, on the `content` client — which never redirects on its own,
    /// same as `content_url`/`download` — so the bearer token is never
    /// sent past Graph itself.
    pub async fn thumbnail(&self, id: &str, size: &str) -> Result<Thumbnail, DriveError> {
        let mut url = self.item_url(id, Some("thumbnails"))?;
        url.path_segments_mut().map_err(|()| DriveError::Failed("the Graph base URL cannot take a path".into()))?.push("0").push(size).push("content");
        let response = self.send(&url, Auth::Account, Throttle::Wait, Bound::Stall(STALL_TIMEOUT), |client| client.get(url.clone())).await?;
        let response = if response.status().is_redirection() {
            let location = response
                .headers()
                .get(header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or_else(|| DriveError::Failed("a thumbnail redirect without a Location".into()))?
                .to_owned();
            let redirected = Url::parse(&location)
                .map_err(|e| DriveError::Failed(format!("a thumbnail redirect cannot be parsed: {e}").into()))?;
            self.send(&redirected, Auth::Link, Throttle::Wait, Bound::Stall(STALL_TIMEOUT), |client| client.get(redirected.clone())).await?
        } else {
            response
        };
        let status = Status::of(&response);
        if status.is_success() {
            return self.bounded_thumbnail_body(response).await;
        }
        let passing = || DriveError::Transient(Detail::answered(format!("a thumbnail returned {status}"), status, ""));
        match classify(status, "") {
            Kind::NotFound => Ok(Thumbnail::None),
            Kind::Unauthorized | Kind::Timeout | Kind::Throttled => Err(passing()),
            _ if status.is_client_error() => Ok(Thumbnail::Refused(status)),
            _ => Err(refused(format!("a thumbnail returned {status}"), status, "")),
        }
    }

    /// [`thumbnail`](Self::thumbnail)'s body, capped at
    /// [`MAX_THUMBNAIL_BYTES`]: too large by
    /// `Content-Length`, or while streaming (a missing or dishonest
    /// `Content-Length`), comes back as `None` rather than an error — a
    /// body this size for a `c512x512` request is not a transient condition
    /// worth retrying, so the caller treats it exactly like a 404.
    async fn bounded_thumbnail_body(&self, response: reqwest::Response) -> Result<Thumbnail, DriveError> {
        if response.content_length().is_some_and(|len| len > MAX_THUMBNAIL_BYTES) {
            return Ok(Thumbnail::None);
        }
        let mut stream = Box::pin(stalling(response));
        let mut buf = Vec::new();
        while let Some(chunk) = stream.try_next().await.map_err(|e| DriveError::Transient(e.to_string().into()))? {
            self.pool.moved(Direction::Down, chunk.len() as u64);
            buf.extend_from_slice(&chunk);
            if buf.len() as u64 > MAX_THUMBNAIL_BYTES {
                return Ok(Thumbnail::None);
            }
        }
        Ok(Thumbnail::Image(buf))
    }

    async fn get_json<T: DeserializeOwned>(&self, url: Url) -> Result<T, DriveError> {
        self.get_json_with(url, None).await
    }

    /// [`get_json`](Self::get_json), with the header `extra` where one is given.
    async fn get_json_with<T: DeserializeOwned>(&self, url: Url, extra: Option<(&str, &str)>) -> Result<T, DriveError> {
        let response = self
            .send(&url, Auth::Account, Throttle::Wait, Bound::Whole(API_TIMEOUT), |client| match extra {
                Some((name, value)) => client.get(url.clone()).header(name, value),
                None => client.get(url.clone()),
            })
            .await?;
        let status = Status::of(&response);
        if status.is_success() {
            return read_json(response).await.map_err(|e| DriveError::Transient(format!("an unreadable answer from Graph: {e}").into()));
        }
        match classify(status, "") {
            Kind::NotFound => Err(DriveError::NotFound),
            Kind::Gone => Err(resync(response).await),
            _ => {
                let code = graph_error(response).await.code;
                Err(refused(format!("Graph returned {status}"), status, &code))
            }
        }
    }

    /// A download's body, its bytes counted into the pool's speed as they are read.
    fn body(&self, response: reqwest::Response) -> Box<dyn AsyncRead + Send + Unpin> {
        let pool = Arc::clone(&self.pool);
        let stream = stalling(response).inspect_ok(move |chunk| pool.moved(Direction::Down, chunk.len() as u64));
        Box::new(tokio_util::io::StreamReader::new(Box::pin(stream)))
    }

    fn route(&self, route: &str) -> Result<Url, DriveError> {
        self.base.join(route).map_err(|e| DriveError::Failed(format!("{route}: {e}").into()))
    }

    /// The drive's address with `segments` after it and `query`
    /// ([`DriveAddress::url`]).
    fn drive_url(&self, segments: &[&str], query: Option<&str>) -> Result<Url, DriveError> {
        self.address.url(&self.base, segments, query).map_err(|e| DriveError::Failed(e.into()))
    }

    /// `<drive>/items/<id>[/<tail>]`, the id as one path segment whatever it
    /// holds (personal ids contain `!`).
    fn item_url(&self, id: &str, tail: Option<&str>) -> Result<Url, DriveError> {
        match tail {
            Some(tail) => self.drive_url(&["items", id, tail], None),
            None => self.drive_url(&["items", id], None),
        }
    }

    /// `<drive>/items/<parent>:/<name>`, an item by its name in a folder, or
    /// with a tail `<drive>/items/<parent>:/<name>:/<tail>`; the id and the
    /// name each one path segment whatever they hold.
    fn child_url(&self, parent_id: &str, name: &str, tail: Option<&str>) -> Result<Url, DriveError> {
        let parent = format!("{parent_id}:");
        match tail {
            Some(tail) => self.drive_url(&["items", &parent, &format!("{name}:"), tail], None),
            None => self.drive_url(&["items", &parent, name], None),
        }
    }

    /// A link Graph handed out, followed only to Graph itself: the token goes
    /// with it.
    fn same_host(&self, link: &str) -> Result<Url, DriveError> {
        let url = Url::parse(link).map_err(|e| DriveError::Failed(format!("a link from Graph cannot be parsed: {e}").into()))?;
        if url.scheme() != self.base.scheme() || url.host_str() != self.base.host_str() || url.port_or_known_default() != self.base.port_or_known_default() {
            return Err(DriveError::Failed(format!("refusing to follow a link to another host: {}", url.host_str().unwrap_or("none")).into()));
        }
        Ok(url)
    }
}

/// An answer no call has a meaning for: passing if the service failed (`5xx`), final
/// otherwise.
fn refused(message: String, status: Status, code: &str) -> DriveError {
    let detail = Detail::answered(message, status, code);
    if status.is_server_error() {
        DriveError::Transient(detail)
    } else {
        DriveError::Failed(detail)
    }
}

/// The first byte of `Content-Range: bytes <first>-<last>/<size>`.
/// `response`'s body, piece by piece: a piece that does not come within [`STALL_TIMEOUT`]
/// ends it with an error. An error is told without the URL, which may carry a token.
fn stalling(response: reqwest::Response) -> impl futures_util::Stream<Item = std::io::Result<tokio_util::bytes::Bytes>> + Send {
    futures_util::stream::try_unfold(response, |mut response| async move {
        match tokio::time::timeout(STALL_TIMEOUT, response.chunk()).await {
            Ok(Ok(Some(chunk))) => Ok(Some((chunk, response))),
            Ok(Ok(None)) => Ok(None),
            Ok(Err(e)) => Err(std::io::Error::other(e.without_url())),
            Err(_) => Err(std::io::Error::new(std::io::ErrorKind::TimedOut, format!("nothing came for {} s", STALL_TIMEOUT.as_secs()))),
        }
    })
}

fn content_range_start(headers: &header::HeaderMap) -> Option<u64> {
    let value = headers.get(header::CONTENT_RANGE)?.to_str().ok()?;
    let range = value.strip_prefix("bytes ")?;
    range.split('-').next()?.trim().parse().ok()
}

/// Which `410` Graph answered (`docs/design/sync.md` §5.4): the two resync codes
/// Microsoft names are told apart by the body; anything else is the plain
/// resync.
async fn resync(response: reqwest::Response) -> DriveError {
    let body = response.text().await.unwrap_or_default();
    if body.contains("resyncChangesUploadDifferences") {
        DriveError::ResyncUpload
    } else {
        DriveError::ResyncRequired
    }
}

#[cfg(test)]
mod tests;
