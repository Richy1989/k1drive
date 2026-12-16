//! The Drive API's changes of an item: ids asked for before an item is made
//! ([`DriveApiClient::generate_ids`]), a folder or a file made of its metadata
//! ([`DriveApiClient::create_file`]), an item renamed, moved, timed or trashed
//! ([`DriveApiClient::update_file`]), and a small content sent whole with its metadata
//! ([`DriveApiClient::send_whole`]). A write comes back at once when Google asks to wait
//! ([`Throttle::Return`]); none is guarded by the request, which Google has no way of: the
//! caller reads the item just before (`docs/design/google-drive.md` §3.2).
//!
//! **State owned:** none.
//!
//! **Tested without the rest:** through `GoogleDrive`'s tests, an operation each.

use konedrive_cloud::transfer_pool::Direction;
use reqwest::header;
use serde::Deserialize;
use serde_json::Value;

use super::file_resource::{FileResource, FILE_FIELDS};
use super::{ApiError, Auth, Bound, DriveApiClient, Throttle, API_TIMEOUT, UPLOAD_REQUEST_TIMEOUT};

/// The boundary between the parts of a content sent whole: no JSON and no part of the
/// request's own holds it.
const BOUNDARY: &str = "konedrive-part-boundary-7c1e";

/// Where a content sent whole goes: a new file of the metadata, or the content of a file.
#[derive(Debug, Clone, Copy)]
pub enum ContentTarget<'a> {
    New,
    Existing { id: &'a str },
}

#[derive(Deserialize)]
struct GeneratedIds {
    ids: Vec<String>,
}

impl DriveApiClient {
    /// `count` ids a new file or folder of My Drive can be made with.
    pub async fn generate_ids(&self, count: u32) -> Result<Vec<String>, ApiError> {
        let mut url = self.api_url(&["files", "generateIds"]);
        url.query_pairs_mut().append_pair("count", &count.to_string()).append_pair("space", "drive").append_pair("type", "files");
        let answer: GeneratedIds = self.get_json(&url).await?;
        Ok(answer.ids)
    }

    /// A new file or folder of `metadata` (`name`, `parents`, `mimeType`, `id`…), no bytes.
    pub async fn create_file(&self, metadata: &Value) -> Result<FileResource, ApiError> {
        let mut url = self.api_url(&["files"]);
        url.query_pairs_mut().append_pair("fields", FILE_FIELDS);
        let response = self.send(&url, Auth::Account, Throttle::Return, Bound::Whole(API_TIMEOUT), |client| client.post(url.clone()).json(metadata)).await?;
        Self::read_json(response).await
    }

    /// The item `id` changed as `metadata` says (`name`, `modifiedTime`, `trashed`), and moved
    /// from `remove_parent` to `add_parent` where they are given.
    pub async fn update_file(&self, id: &str, metadata: &Value, add_parent: Option<&str>, remove_parent: Option<&str>) -> Result<FileResource, ApiError> {
        let mut url = self.api_url(&["files", id]);
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("fields", FILE_FIELDS);
            if let Some(parent) = add_parent {
                pairs.append_pair("addParents", parent);
            }
            if let Some(parent) = remove_parent {
                pairs.append_pair("removeParents", parent);
            }
        }
        let response = self.send(&url, Auth::Account, Throttle::Return, Bound::Whole(API_TIMEOUT), |client| client.patch(url.clone()).json(metadata)).await?;
        Self::read_json(response).await
    }

    /// `bytes` sent whole into `target`, with `metadata`, in one request (`uploadType=multipart`):
    /// for a content too small for a session, the empty one.
    pub async fn send_whole(&self, target: ContentTarget<'_>, metadata: &Value, bytes: &[u8]) -> Result<FileResource, ApiError> {
        let mut url = match target {
            ContentTarget::New => self.upload_url(&["files"]),
            ContentTarget::Existing { id } => self.upload_url(&["files", id]),
        };
        url.query_pairs_mut().append_pair("uploadType", "multipart").append_pair("fields", FILE_FIELDS);
        let body = multipart_body(metadata, bytes);
        let content_type = format!("multipart/related; boundary={BOUNDARY}");
        let response = self
            .send(&url, Auth::Account, Throttle::Return, Bound::Whole(UPLOAD_REQUEST_TIMEOUT), |client| {
                let request = match target {
                    ContentTarget::New => client.post(url.clone()),
                    ContentTarget::Existing { .. } => client.patch(url.clone()),
                };
                request.header(header::CONTENT_TYPE, content_type.as_str()).body(body.clone())
            })
            .await?;
        self.pool.moved(Direction::Up, bytes.len() as u64);
        Self::read_json(response).await
    }
}

/// The body of a content sent whole: its metadata as JSON, then its bytes.
fn multipart_body(metadata: &Value, bytes: &[u8]) -> Vec<u8> {
    let mut body = format!("--{BOUNDARY}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{metadata}\r\n--{BOUNDARY}\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes();
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    body
}
