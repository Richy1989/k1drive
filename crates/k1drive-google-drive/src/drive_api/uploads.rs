//! The Drive API's resumable uploads: a session opened for a new file or for a file's content
//! ([`DriveApiClient::open_session`]), a part of the content sent to it
//! ([`DriveApiClient::send_session_part`]), and where it stands
//! ([`DriveApiClient::session_status`]). Google takes the content only at its last part; a
//! session's address is a credential, sent no token and never logged; it is kept a week. A
//! part's bytes are read from its content while they go (`UploadPart::reads`): none is held
//! whole. Each request to a session says its length: a streamed body has none of its own, and
//! hyper says none for the status query's no bytes, which Google answers `411`.
//!
//! **State owned:** none.
//!
//! **Tested without the rest:** through `GoogleDrive`'s tests, and
// test: a_request_to_a_session_with_no_bytes_says_its_length_is_zero

use std::sync::Arc;

use k1drive_cloud::UploadPart;
use reqwest::header;
use serde_json::Value;
use url::Url;

use super::file_resource::{FileResource, FILE_FIELDS};
use super::writes::ContentTarget;
use super::{ApiError, Auth, Bound, DriveApiClient, Throttle, API_TIMEOUT, UPLOAD_REQUEST_TIMEOUT};

/// How long Google keeps a session: a week.
pub const SESSION_LIFETIME_SECONDS: i64 = 7 * 24 * 3600;

/// What a session answered: it wants the content from an offset, or the file is whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionAnswer {
    More { next_offset: u64 },
    Done(Box<FileResource>),
}

impl DriveApiClient {
    /// A session for `size` bytes into `target`, with `metadata`: its address.
    pub async fn open_session(&self, target: ContentTarget<'_>, metadata: &Value, size: u64) -> Result<String, ApiError> {
        let mut url = match target {
            ContentTarget::New => self.upload_url(&["files"]),
            ContentTarget::Existing { id } => self.upload_url(&["files", id]),
        };
        url.query_pairs_mut().append_pair("uploadType", "resumable").append_pair("fields", FILE_FIELDS);
        let response = self
            .send(&url, Auth::Account, Throttle::Return, Bound::Whole(API_TIMEOUT), |client| {
                let request = match target {
                    ContentTarget::New => client.post(url.clone()),
                    ContentTarget::Existing { .. } => client.patch(url.clone()),
                };
                request.header("X-Upload-Content-Type", "application/octet-stream").header("X-Upload-Content-Length", size).json(metadata)
            })
            .await?;
        let address = response.headers().get(header::LOCATION).and_then(|value| value.to_str().ok()).and_then(|value| Url::parse(value).ok());
        match address {
            Some(address) if self.is_googles(&address) => Ok(address.into()),
            _ => Err(ApiError::Transient("Google Drive opened an upload session at no address of its own".into())),
        }
    }

    /// `part` of a content of `size` bytes, sent to the session at `address`, once: its bytes
    /// read while they go, each read counted into the pool as it is taken. A read that fails
    /// gives the request up before its end ([`ApiError::PartNotRead`]).
    pub async fn send_session_part(&self, address: &str, size: u64, part: &UploadPart) -> Result<SessionAnswer, ApiError> {
        let url = session_url(address)?;
        let range = format!("bytes {}-{}/{size}", part.offset(), part.end() - 1);
        let response = self
            .send(&url, Auth::Session, Throttle::Return, Bound::Whole(UPLOAD_REQUEST_TIMEOUT), |client| {
                client
                    .put(url.clone())
                    .header(header::CONTENT_RANGE, range.as_str())
                    .header(header::CONTENT_LENGTH, part.length())
                    .body(reqwest::Body::wrap_stream(part.reads(Arc::clone(&self.pool))))
            })
            .await?;
        Self::session_answer(response).await
    }

    /// Where the session at `address` stands, for a content of `size` bytes.
    pub async fn session_status(&self, address: &str, size: u64) -> Result<SessionAnswer, ApiError> {
        let url = session_url(address)?;
        let range = format!("bytes */{size}");
        let response = self.send(&url, Auth::Session, Throttle::Wait, Bound::Whole(API_TIMEOUT), |client| client.put(url.clone()).header(header::CONTENT_RANGE, range.as_str()).header(header::CONTENT_LENGTH, 0).body(Vec::new())).await?;
        Self::session_answer(response).await
    }

    /// A session's answer: `308` with the bytes it has, or the file.
    async fn session_answer(response: reqwest::Response) -> Result<SessionAnswer, ApiError> {
        if response.status().as_u16() != 308 {
            return Ok(SessionAnswer::Done(Box::new(Self::read_json(response).await?)));
        }
        // `Range: bytes=0-<last>`; none when the session has nothing yet.
        let next_offset = response
            .headers()
            .get(header::RANGE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("bytes=0-"))
            .and_then(|last| last.trim().parse::<u64>().ok())
            .map_or(0, |last| last + 1);
        Ok(SessionAnswer::More { next_offset })
    }
}

fn session_url(address: &str) -> Result<Url, ApiError> {
    Url::parse(address).map_err(|e| ApiError::Transient(format!("an upload session's address cannot be read: {e}")))
}
