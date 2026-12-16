//! The one way out to the service: a forwarder on `127.0.0.1` that konedrive's own client of the
//! service (OneDrive's `DriveClient`, Google's `DriveApiClient`) and the harness's few requests of
//! its own are pointed at. It hands each request to the service's guard, a [`Gate`], before
//! anything of it is sent, and forwards only what the guard admits. So the guard sees every
//! request at the wire, whatever code made it.
//!
//! Answers come back unchanged but for what in them would otherwise lead past the guard, which
//! the guard points at the proxy or takes out ([`Gate::rewrite`]).

use std::convert::Infallible;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::{Response, StatusCode};
use reqwest::Method;
use serde_json::Value;
use tokio::net::TcpListener;
use url::Url;

/// The status a refused request is answered with: never one a service sends, so a refusal cannot
/// be taken for an answer of the service's.
pub const REFUSED: u16 = 599;

/// Where a request is going, as the proxy received it.
#[derive(Debug, Clone, Copy)]
pub enum Target<'a> {
    /// The service's API: `rel` is the path below its base, still percent-encoded.
    Api { rel: &'a str, query: Option<&'a str> },
    /// An upload session's URL the proxy handed out in place of the service's, by its key.
    Upload { key: &'a str },
}

#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub method: &'a Method,
    pub target: Target<'a>,
    pub body: &'a [u8],
    pub headers: &'a HeaderMap,
}

impl Request<'_> {
    /// The header `name`, where it is there and readable.
    pub fn header(&self, name: impl header::AsHeaderName) -> Option<&str> {
        self.headers.get(name).and_then(|value| value.to_str().ok())
    }
}

/// Where an admitted request goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Forward {
    /// To the service's API, at the same path below its base.
    Api,
    /// To the upload session's own URL.
    Upload(String),
}

/// A service's guard: what decides each request before anything of it is sent, and learns from
/// each answer the proxy passes on.
pub trait Gate: Send + Sync + 'static {
    /// Decides one request. A refusal is final for the run: only the cleanup is admitted after it.
    fn admit(&self, request: &Request<'_>) -> Result<Forward, String>;
    /// Records a refusal made before [`admit`](Self::admit) was asked (a path the proxy does not
    /// serve): it counts as the guard's own.
    fn record_refusal(&self, why: &str);
    /// The proxy passed on an answer of `status`.
    fn answered(&self, status: u16);
    /// Learns from a JSON answer to `method` at `rel` (the path below the API's base; none for an
    /// upload's).
    fn learn(&self, method: &Method, rel: Option<&str>, status: u16, answer: &Value);
    /// Points what an answer to `request` gives that would lead past the guard at the proxy, or
    /// takes it out: in its `headers`, and in `answer` when it is JSON.
    fn rewrite(&self, links: &Links<'_>, request: &Request<'_>, status: u16, headers: &mut HeaderMap, answer: Option<&mut Value>);
}

/// The proxy's addresses, as a guard points an answer's links at them.
pub struct Links<'a> {
    origin: &'a str,
    upstream: &'a Url,
}

impl<'a> Links<'a> {
    #[cfg(test)]
    pub fn for_tests(origin: &'a str, upstream: &'a Url) -> Self {
        Self { origin, upstream }
    }

    /// The proxy's address of the upload session kept under `key`.
    pub fn upload(&self, key: &str) -> String {
        format!("{}/upload/{key}", self.origin)
    }

    /// The proxy's address of `url` when it is below the service's API base.
    pub fn api(&self, url: &str) -> Option<String> {
        url.strip_prefix(self.upstream.as_str()).map(|rest| format!("{}/api/{rest}", self.origin))
    }
}

pub struct Proxy {
    /// The service's API base, as the harness's clients see it: `http://127.0.0.1:<port>/api/`.
    pub base: Url,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Shared {
    /// The service's own API base, ending in `/`.
    upstream: Url,
    /// `http://127.0.0.1:<port>`.
    origin: String,
    guard: Arc<dyn Gate>,
    http: reqwest::Client,
}

/// Starts the proxy in front of `upstream` (the service's API base, ending in `/`), each request
/// decided by `guard`.
pub async fn start(upstream: Url, guard: Arc<dyn Gate>) -> io::Result<Proxy> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let origin = format!("http://{}", listener.local_addr()?);
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(io::Error::other)?;
    let base = Url::parse(&format!("{origin}/api/")).map_err(io::Error::other)?;
    let shared = Arc::new(Shared { upstream, origin, guard, http });
    let task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { continue };
            let shared = Arc::clone(&shared);
            tokio::spawn(async move {
                let service = hyper::service::service_fn(move |request| {
                    let shared = Arc::clone(&shared);
                    async move { Ok::<_, Infallible>(handle(&shared, request).await) }
                });
                let io = hyper_util::rt::TokioIo::new(stream);
                let _ = hyper::server::conn::http1::Builder::new().serve_connection(io, service).await;
            });
        }
    });
    Ok(Proxy { base, task })
}

async fn handle(shared: &Shared, request: hyper::Request<Incoming>) -> Response<Full<Bytes>> {
    let (parts, body) = request.into_parts();
    let body = match body.collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(e) => return plain(StatusCode::BAD_REQUEST, format!("the proxy could not read the request: {e}")),
    };
    let path = parts.uri.path();
    let query = parts.uri.query();
    let target = if let Some(rel) = path.strip_prefix("/api/") {
        Target::Api { rel, query }
    } else if let Some(key) = path.strip_prefix("/upload/") {
        Target::Upload { key }
    } else {
        return refuse(shared.guard.as_ref(), format!("{} {path} is not a path this proxy serves", parts.method));
    };
    let request = Request { method: &parts.method, target, body: &body, headers: &parts.headers };
    let forward = match shared.guard.admit(&request) {
        Ok(forward) => forward,
        Err(why) => return refuse(shared.guard.as_ref(), why),
    };
    let (url, to_upload) = match (&forward, target) {
        (Forward::Api, Target::Api { rel, query }) => {
            let mut url = format!("{}{rel}", shared.upstream);
            if let Some(query) = query {
                url.push('?');
                url.push_str(query);
            }
            (url, false)
        }
        (Forward::Upload(url), _) => (url.clone(), true),
        (Forward::Api, Target::Upload { .. }) => unreachable!("an upload key is never forwarded to the API"),
    };
    let Ok(url) = Url::parse(&url) else {
        return plain(StatusCode::BAD_GATEWAY, "the proxy could not form the address to forward to".into());
    };
    let mut headers = parts.headers.clone();
    strip_hop_by_hop(&mut headers);
    headers.remove(header::HOST);
    if to_upload {
        // An upload URL carries its own authorisation: the account's token never goes there.
        headers.remove(header::AUTHORIZATION);
    }
    let sent = shared.http.request(parts.method.clone(), url).headers(headers).body(body.clone()).send().await;
    let answer = match sent {
        Ok(answer) => answer,
        Err(e) => return plain(StatusCode::BAD_GATEWAY, format!("the proxy could not reach the service: {}", e.without_url())),
    };
    let status = answer.status();
    shared.guard.answered(status.as_u16());
    let mut headers = answer.headers().clone();
    strip_hop_by_hop(&mut headers);
    headers.remove(header::CONTENT_LENGTH);
    let json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("json"));
    let answer = match answer.bytes().await {
        Ok(bytes) => bytes,
        Err(e) => return plain(StatusCode::BAD_GATEWAY, format!("the proxy could not read the service's answer: {}", e.without_url())),
    };
    let rel = match target {
        Target::Api { rel, .. } => Some(rel),
        Target::Upload { .. } => None,
    };
    let links = Links { origin: &shared.origin, upstream: &shared.upstream };
    let answer = match serde_json::from_slice::<Value>(&answer) {
        Ok(mut value) if json => {
            shared.guard.learn(&parts.method, rel, status.as_u16(), &value);
            shared.guard.rewrite(&links, &request, status.as_u16(), &mut headers, Some(&mut value));
            Bytes::from(serde_json::to_vec(&value).unwrap_or_default())
        }
        _ => {
            shared.guard.rewrite(&links, &request, status.as_u16(), &mut headers, None);
            answer
        }
    };
    let mut response = Response::new(Full::new(answer));
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    response
}

fn strip_hop_by_hop(headers: &mut HeaderMap) {
    for name in [
        header::CONNECTION,
        header::TRANSFER_ENCODING,
        header::TE,
        header::TRAILER,
        header::UPGRADE,
        header::PROXY_AUTHORIZATION,
        header::PROXY_AUTHENTICATE,
    ] {
        headers.remove(name);
    }
    headers.remove("keep-alive");
}

fn refuse(guard: &dyn Gate, why: String) -> Response<Full<Bytes>> {
    guard.record_refusal(&why);
    eprintln!("  GUARD  refused: {why}");
    let body = serde_json::json!({ "error": { "code": "konedriveGuardRefused", "message": why } });
    let mut response = Response::new(Full::new(Bytes::from(body.to_string())));
    *response.status_mut() = StatusCode::from_u16(REFUSED).expect("a valid status");
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    response
}

fn plain(status: StatusCode, message: String) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(Bytes::from(message)));
    *response.status_mut() = status;
    response
}
