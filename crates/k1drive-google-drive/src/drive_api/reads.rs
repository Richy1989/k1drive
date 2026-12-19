//! The Drive API's reads: who the account is and how full its drive ([`DriveApiClient::about`]),
//! one file ([`DriveApiClient::get_file`]), a page of a query of files
//! ([`DriveApiClient::list_files`]), the change feed ([`DriveApiClient::start_page_token`],
//! [`DriveApiClient::list_changes`]), a file's bytes from an offset
//! ([`DriveApiClient::download`]) and a thumbnail ([`DriveApiClient::thumbnail`]). Each waits
//! out Google's asking to wait ([`Throttle::Wait`]).
//!
//! **State owned:** none.
//!
//! **Tested without the rest:** through `GoogleDrive`'s tests, an operation each.

use std::sync::Arc;

use futures_util::TryStreamExt;
use k1drive_cloud::transfer_pool::Direction;
use reqwest::header;
use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt};
use url::Url;

use super::file_resource::{About, ChangeList, FileList, FileResource, FILE_FIELDS};
use super::{stalling, ApiError, Auth, Bound, DriveApiClient, Throttle, STALL_TIMEOUT};

/// The most files and changes one page asks for: Google's largest.
pub const PAGE_SIZE: u32 = 1000;

/// The cap on a thumbnail's body: far more than any real one, small enough to bound memory
/// against an oversized answer.
const MAX_THUMBNAIL_BYTES: u64 = 8 * 1024 * 1024;

/// A file's bytes, and the offset the first of them belongs at.
pub struct Download {
    pub served_from: u64,
    pub stream: Box<dyn AsyncRead + Send + Unpin>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartPageToken {
    start_page_token: String,
}

impl DriveApiClient {
    /// Who the account is, and how full its drive is.
    pub async fn about(&self) -> Result<About, ApiError> {
        let mut url = self.api_url(&["about"]);
        url.query_pairs_mut().append_pair("fields", "user(displayName,emailAddress),storageQuota(limit,usage,usageInDrive,usageInDriveTrash)");
        self.get_json(&url).await
    }

    /// The file `id` (`root` for My Drive's root), with [`FILE_FIELDS`], trashed or not.
    pub async fn get_file(&self, id: &str) -> Result<FileResource, ApiError> {
        self.get_file_fields(id, FILE_FIELDS).await
    }

    /// The file `id` with `fields` alone: Google answers no field not asked for, so `fields`
    /// names `id`, which a [`FileResource`] has always.
    pub async fn get_file_fields(&self, id: &str, fields: &str) -> Result<FileResource, ApiError> {
        let mut url = self.api_url(&["files", id]);
        url.query_pairs_mut().append_pair("fields", fields);
        self.get_json(&url).await
    }

    /// One page of the files `query` finds (Google's `q`), with [`FILE_FIELDS`], ordered by
    /// `order_by` where it is given: from the beginning, or from `page_token`.
    pub async fn list_files(&self, query: &str, order_by: Option<&str>, page_size: u32, page_token: Option<&str>) -> Result<FileList, ApiError> {
        let mut url = self.api_url(&["files"]);
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("q", query).append_pair("spaces", "drive").append_pair("pageSize", &page_size.to_string()).append_pair("fields", &format!("nextPageToken,files({FILE_FIELDS})"));
            if let Some(order_by) = order_by {
                pairs.append_pair("orderBy", order_by);
            }
            if let Some(token) = page_token {
                pairs.append_pair("pageToken", token);
            }
        }
        self.get_json(&url).await
    }

    /// Where the changes from now on start.
    pub async fn start_page_token(&self) -> Result<String, ApiError> {
        let url = self.api_url(&["changes", "startPageToken"]);
        let answer: StartPageToken = self.get_json(&url).await?;
        Ok(answer.start_page_token)
    }

    /// The page of My Drive's changes from `page_token`, removals included.
    pub async fn list_changes(&self, page_token: &str) -> Result<ChangeList, ApiError> {
        let mut url = self.api_url(&["changes"]);
        url.query_pairs_mut()
            .append_pair("pageToken", page_token)
            .append_pair("restrictToMyDrive", "true")
            .append_pair("includeRemoved", "true")
            .append_pair("spaces", "drive")
            .append_pair("pageSize", &PAGE_SIZE.to_string())
            .append_pair("fields", &format!("nextPageToken,newStartPageToken,changes(changeType,removed,fileId,file({FILE_FIELDS}))"));
        self.get_json(&url).await
    }

    /// The bytes of the file `id` from `from` up to `end` (not included), or to its end.
    pub async fn download(&self, id: &str, from: u64, end: Option<u64>) -> Result<Download, ApiError> {
        if end.is_some_and(|end| end <= from) {
            return Ok(Download { served_from: from, stream: Box::new(tokio::io::empty()) });
        }
        let mut url = self.api_url(&["files", id]);
        url.query_pairs_mut().append_pair("alt", "media");
        // `Range` names the last byte wanted, not the first one past it.
        let range = match end {
            Some(end) => Some(format!("bytes={from}-{}", end - 1)),
            None if from > 0 => Some(format!("bytes={from}-")),
            None => None,
        };
        let response = self
            .send(&url, Auth::Account, Throttle::Wait, Bound::Stall(STALL_TIMEOUT), |client| {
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
        if response.status().as_u16() == 206 {
            let start = content_range_start(response.headers()).ok_or_else(|| ApiError::Transient("a partial answer without a readable Content-Range".into()))?;
            return Ok(Download { served_from: start, stream: bounded(self.body(response), start) });
        }
        let mut stream = self.body(response);
        if from > 0 {
            // The server ignored the range, as it may: what is before it is skipped, so that
            // the stream starts where this says it does.
            let skipped = tokio::io::copy(&mut (&mut stream).take(from), &mut tokio::io::sink()).await.map_err(|e| ApiError::Transient(e.to_string()))?;
            if skipped != from {
                return Err(ApiError::Transient(format!("the body ended after {skipped} of the {from} bytes to skip")));
            }
        }
        Ok(Download { served_from: from, stream: bounded(stream, from) })
    }

    /// The thumbnail at `link`, a file's `thumbnailLink`, fetched with the account's token as
    /// Google asks for a file not shared publicly. `None` for a link not on Google's hosts, an
    /// answer of none, or one over [`MAX_THUMBNAIL_BYTES`].
    pub async fn thumbnail(&self, link: &Url) -> Result<Option<Vec<u8>>, ApiError> {
        if !self.is_googles(link) {
            return Ok(None);
        }
        let response = match self.send(link, Auth::Account, Throttle::Wait, Bound::Stall(STALL_TIMEOUT), |client| client.get(link.clone())).await {
            Err(error) if error.status() == Some(404) => return Ok(None),
            answered => answered?,
        };
        if response.content_length().is_some_and(|length| length > MAX_THUMBNAIL_BYTES) {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        let read = self.body(response).take(MAX_THUMBNAIL_BYTES + 1).read_to_end(&mut bytes).await;
        read.map_err(|e| ApiError::Transient(format!("the thumbnail's body stopped: {e}")))?;
        Ok((bytes.len() as u64 <= MAX_THUMBNAIL_BYTES).then_some(bytes))
    }

    /// The body of a download, the pool told of every piece.
    fn body(&self, response: reqwest::Response) -> Box<dyn AsyncRead + Send + Unpin> {
        let pool = Arc::clone(&self.pool);
        let stream = stalling(response).inspect_ok(move |chunk| pool.moved(Direction::Down, chunk.len() as u64));
        Box::new(tokio_util::io::StreamReader::new(Box::pin(stream)))
    }
}

/// The first byte a `Content-Range: bytes <first>-<last>/<size>` says the body starts at.
fn content_range_start(headers: &header::HeaderMap) -> Option<u64> {
    let value = headers.get(header::CONTENT_RANGE)?.to_str().ok()?;
    value.strip_prefix("bytes ")?.split('-').next()?.trim().parse().ok()
}
