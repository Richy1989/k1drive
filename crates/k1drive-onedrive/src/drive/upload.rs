//! Microsoft Graph's upload sessions (`docs/design/writes.md` §4.3): every
//! non-empty file goes through one, so that a new file carries
//! `conflictBehavior: fail`, a changed one `If-Match` — its precondition's
//! guard of a content ([`if_match`]) — and both their time as
//! `fileSystemInfo`. The calls take and answer the cloud interface's types
//! (`UploadTarget`, `UploadSession`, `UploadProgress`). The caller opens the session
//! ([`DriveClient::create_upload_session`]), persists it before its first
//! byte, and sends the file as fragments of at most [`FRAGMENT_SIZE`] — one
//! fragment up to that size — resuming from
//! [`DriveClient::upload_status`] after an interruption. A fragment's bytes
//! are read from its content while they go (`UploadPart::reads`): none is
//! held whole. An empty file, which
//! a session cannot carry, is a `PUT` followed by a `PATCH` for its time
//! ([`DriveClient::upload_empty`]).
//!
//! An open session holds its name in OneDrive with an empty file until
//! it completes or is cancelled, so a session is never simply
//! dropped: a fragment is sent once ([`DriveClient::send_fragment`]), and
//! one OneDrive refuses for now (`429`, `503`, a dropped connection, a
//! timeout) leaves the session open, which the caller asks where it stands
//! at its next try; a session given up is cancelled
//! ([`DriveClient::cancel_upload`]).
//!
//! The upload URL is pre-authenticated: it never gets the account's token
//! (Microsoft: that can cause a `401`), and, being a credential for that one
//! file until it expires, it is never logged (`UploadSession`'s `Debug`
//! leaves it out, and so do the errors).

use std::sync::Arc;
use std::time::Duration;

use k1drive_cloud::{UploadPart, UploadProgress, UploadSession, UploadTarget, WriteKind};
use reqwest::header;
use serde::Deserialize;
use serde_json::json;
use url::Url;

use super::error::{classify, Kind, Status};
use k1drive_cloud::timestamps::parse_rfc3339;
use super::send::{Auth, Bound, Throttle};
use super::write::{error_from, file_system_info, item_from, ItemChange, WriteError};
use super::write_guard::if_match;
use super::{DriveClient, DriveItem, API_TIMEOUT, UPLOAD_REQUEST_TIMEOUT};

/// Microsoft's unit for fragments: every one but the last is a multiple of it.
pub const FRAGMENT_UNIT: u64 = 320 * 1024;

/// The fragment the caller sends: 32 × 320 KiB = 10 MiB, the top of the 5–10
/// MiB Microsoft recommends. A file up to this size goes up in one request.
pub const FRAGMENT_SIZE: u64 = 32 * FRAGMENT_UNIT;

/// Microsoft's bound on one request's body: under 60 MiB.
const MAX_FRAGMENT: u64 = 60 * 1024 * 1024;

/// A session's bookkeeping requests (status, cancel) are small: they get the
/// metadata calls' bound rather than a fragment's.
const SESSION_CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// What a fragment's answer says.
#[derive(Debug, Clone, PartialEq)]
pub enum FragmentOutcome {
    /// More is expected, from its `next_offset` on.
    More(UploadProgress),
    /// The last fragment landed: the item as it now is.
    Done(Box<DriveItem>),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionBody {
    upload_url: String,
    #[serde(default)]
    expiration_date_time: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProgressBody {
    #[serde(default)]
    expiration_date_time: Option<String>,
    #[serde(default)]
    next_expected_ranges: Vec<String>,
}

impl ProgressBody {
    fn expires(&self) -> Option<i64> {
        self.expiration_date_time.as_deref().and_then(parse_rfc3339)
    }

    /// The start of the first missing range (`"26-"`, `"12345-55232"`):
    /// fragments go in order, so the rest follows from it.
    fn next(&self) -> Option<u64> {
        self.next_expected_ranges.first()?.split('-').next()?.trim().parse().ok()
    }
}

impl DriveClient {
    /// Opens a session. The session request carries the guard and the time,
    /// but not the file's size: a personal drive answers `fileSize` with
    /// `400 invalidRequest` (measured on a test account, although Microsoft's
    /// documentation lists it), so a full drive shows itself only when a
    /// fragment is refused. The session it answers keeps `size`, for its
    /// fragments. Graph makes a new file's id itself: an id asked for is not
    /// sent.
    pub async fn create_upload_session(&self, target: &UploadTarget, size: u64, modified: i64) -> Result<UploadSession, WriteError> {
        let (url, item, guard) = match target {
            UploadTarget::NewFile { parent, name, .. } => (
                self.child_url(parent.as_str(), name, Some("createUploadSession"))?,
                json!({
                    "@microsoft.graph.conflictBehavior": "fail",
                    "name": name,
                    "fileSystemInfo": file_system_info(modified),
                }),
                None,
            ),
            // By id, the only item there is to replace is this one; `If-Match`
            // is the guard. Said explicitly because `fail` is the default.
            UploadTarget::Existing { item, precondition } => (
                self.item_url(item.as_str(), Some("createUploadSession"))?,
                json!({
                    "@microsoft.graph.conflictBehavior": "replace",
                    "fileSystemInfo": file_system_info(modified),
                }),
                Some(if_match(precondition, WriteKind::Content)),
            ),
        };
        let body = json!({ "item": item });
        let response = self
            .send(&url, Auth::Account, Throttle::Return, Bound::Whole(API_TIMEOUT), |client| {
                let request = client.post(url.clone()).json(&body);
                match &guard {
                    Some(tag) => request.header(header::IF_MATCH, tag.as_str()),
                    None => request,
                }
            })
            .await?;
        if !response.status().is_success() {
            return Err(error_from(response).await);
        }
        let session: SessionBody = response
            .json()
            .await
            .map_err(|e| WriteError::Transient(format!("an unreadable upload session from Graph: {}", e.without_url()).into()))?;
        Ok(UploadSession {
            address: session.upload_url,
            expires_at: session.expiration_date_time.as_deref().and_then(parse_rfc3339),
            size,
        })
    }

    /// Sends `part`, of the file of the session's size, to the session, once. Every
    /// fragment but the last must be a multiple of [`FRAGMENT_UNIT`], and each
    /// under 60 MiB; one that is not is refused before anything is sent. Its
    /// bytes are read while they go, each read counted into the pool's upload
    /// speed as it is taken, and the request says its length: a streamed body
    /// has none of its own. A fragment the session already has (`416`) is
    /// answered with where the session stands.
    ///
    /// A fragment refused for now — `429` or `503`, a dropped connection, a
    /// timeout — comes back as that refusal, and the session stays open: the
    /// caller keeps it, and asks it where it stands at its next try. One that
    /// ended (the last fragment went in, the answer lost) is then
    /// [`WriteError::SessionGone`]. A read of the fragment's content that
    /// fails gives the request up before its end: [`WriteError::PartNotRead`].
    pub async fn send_fragment(&self, session: &UploadSession, part: &UploadPart) -> Result<FragmentOutcome, WriteError> {
        check_fragment(part, session.size)?;
        let url = session_url_of(&session.address)?;
        let range = format!("bytes {}-{}/{}", part.offset(), part.end() - 1, session.size);
        let response = self
            .send(&url, Auth::Session, Throttle::Return, Bound::Whole(UPLOAD_REQUEST_TIMEOUT), |client| {
                client
                    .put(url.clone())
                    .header(header::CONTENT_RANGE, range.as_str())
                    .header(header::CONTENT_LENGTH, part.length())
                    .body(reqwest::Body::wrap_stream(part.reads(Arc::clone(self.pool()))))
            })
            .await?;
        let status = Status::of(&response);
        match (status.code(), classify(status, "")) {
            (202, _) => progress_from(response)
                .await
                .map(|body| FragmentOutcome::More(UploadProgress { next_offset: body.next().unwrap_or(part.end()), expires_at: body.expires() })),
            (200 | 201, _) => item_from(response).await.map(|item| FragmentOutcome::Done(Box::new(item))),
            (_, Kind::RangeNotSatisfiable) => self.upload_status(&session.address).await.map(FragmentOutcome::More),
            (_, kind) if session_ended(kind) => Err(WriteError::SessionGone),
            _ => Err(error_from(response).await),
        }
    }

    /// Where a session stands: what to resume from after an interruption.
    pub async fn upload_status(&self, session_url: &str) -> Result<UploadProgress, WriteError> {
        let url = session_url_of(session_url)?;
        let response =
            self.send(&url, Auth::Session, Throttle::Return, Bound::Whole(SESSION_CALL_TIMEOUT), |client| client.get(url.clone())).await?;
        let status = Status::of(&response);
        match (status.code(), classify(status, "")) {
            (200, _) => {
                let body = progress_from(response).await?;
                // Nothing missing, yet not completed: it takes no more fragments.
                let next = body.next().ok_or(WriteError::SessionGone)?;
                Ok(UploadProgress { next_offset: next, expires_at: body.expires() })
            }
            (_, kind) if session_ended(kind) => Err(WriteError::SessionGone),
            _ => Err(error_from(response).await),
        }
    }

    /// Abandons a session, dropping what it holds. One already gone is done.
    pub async fn cancel_upload(&self, session_url: &str) -> Result<(), WriteError> {
        let url = session_url_of(session_url)?;
        let response =
            self.send(&url, Auth::Session, Throttle::Return, Bound::Whole(SESSION_CALL_TIMEOUT), |client| client.delete(url.clone())).await?;
        let status = Status::of(&response);
        if status.is_success() || session_ended(classify(status, "")) {
            Ok(())
        } else {
            Err(error_from(response).await)
        }
    }

    /// An empty file: `PUT` its (lack of) content — guarded by
    /// `conflictBehavior=fail` in the URL for a new one, where `PUT`'s default
    /// is `replace`, or by `If-Match` — then `PATCH` its time. The content is
    /// what matters: a failed `PATCH` is logged and the `PUT`'s answer
    /// returned, leaving OneDrive's own time on the item.
    pub async fn upload_empty(&self, target: &UploadTarget, modified: i64) -> Result<DriveItem, WriteError> {
        let (url, guard) = match target {
            UploadTarget::NewFile { parent, name, .. } => {
                let mut url = self.child_url(parent.as_str(), name, Some("content"))?;
                url.set_query(Some("@microsoft.graph.conflictBehavior=fail"));
                (url, None)
            }
            UploadTarget::Existing { item, precondition } => (self.item_url(item.as_str(), Some("content"))?, Some(if_match(precondition, WriteKind::Content))),
        };
        let response = self
            .send(&url, Auth::Account, Throttle::Return, Bound::Whole(API_TIMEOUT), |client| {
                let request = client
                    .put(url.clone())
                    .header(header::CONTENT_TYPE, "application/octet-stream")
                    .header(header::CONTENT_LENGTH, "0")
                    .body(Vec::new());
                match &guard {
                    Some(tag) => request.header(header::IF_MATCH, tag.as_str()),
                    None => request,
                }
            })
            .await?;
        let item = item_from(response).await?;
        let Some(etag) = item.e_tag.clone() else { return Ok(item) };
        let change = ItemChange { modified: Some(modified), ..ItemChange::default() };
        match self.update_item(&item.id, &etag, &change).await {
            Ok(dated) => Ok(dated),
            Err(e) => {
                tracing::warn!(item = %item.id, "an empty file went up, but its time did not: {e}");
                Ok(item)
            }
        }
    }
}

/// `part` as a fragment of a file of `total`: refused, before anything is sent, if it does not
/// fit the file or Microsoft's bounds on a fragment.
fn check_fragment(part: &UploadPart, total: u64) -> Result<(), WriteError> {
    let (offset, len, end) = (part.offset(), part.length(), part.end());
    if end > total {
        return Err(WriteError::Failed(format!("{len} bytes at {offset} do not fit a file of {total}").into()));
    }
    if len >= MAX_FRAGMENT || (end < total && !len.is_multiple_of(FRAGMENT_UNIT)) {
        return Err(WriteError::Failed(
            format!("a fragment of {len} bytes: each must be under 60 MiB, and all but the last a multiple of 320 KiB").into(),
        ));
    }
    Ok(())
}

/// A session URL that answers these no longer takes fragments: gone (`404`,
/// `410`) or refused (`401`, `403`: its own authorisation has lapsed).
fn session_ended(kind: Kind) -> bool {
    matches!(kind, Kind::Unauthorized | Kind::Forbidden | Kind::NotFound | Kind::Gone)
}

fn session_url_of(url: &str) -> Result<Url, WriteError> {
    Url::parse(url).map_err(|_| WriteError::Failed("an upload URL from Graph cannot be parsed".into()))
}

async fn progress_from(response: reqwest::Response) -> Result<ProgressBody, WriteError> {
    response
        .json()
        .await
        .map_err(|e| WriteError::Transient(format!("an unreadable upload status: {}", e.without_url()).into()))
}

#[cfg(test)]
mod tests;
