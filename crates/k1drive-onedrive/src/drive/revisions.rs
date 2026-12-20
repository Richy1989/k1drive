//! Microsoft Graph's drive API, a file's revisions: the earlier contents OneDrive keeps of a
//! file (Graph's `driveItemVersion`; `version` is the store's word here), listed newest first,
//! and the restore of one, which makes it the file's current content and keeps the rest.
//!
//! The list is a read, and waits out a throttle as every read does ([`Throttle::Wait`]). The
//! restore is a write: it carries `If-Match` (`docs/design/writes.md` §4.2), which OneDrive
//! personal ignores on a restore (measured 2026-12-13, `docs/limitations/F305.md`), so the
//! caller reads the eTag just before it; a throttle comes back as [`WriteError::Throttled`]
//! for the caller to wait out ([`Throttle::Return`]).
//!
//! **Tested without the rest** (wiremock):
// test: revisions_follow_graph_pages_in_order_and_allow_missing_metadata
// test: revisions_refuse_a_next_link_to_another_host_or_one_repeated
// test: a_restore_is_one_post_with_its_guard_and_an_empty_body
// test: a_restore_answers_what_the_guard_and_onedrive_said

use std::collections::HashSet;

use reqwest::header;
use serde::Deserialize;

use k1drive_cloud::timestamps::parse_rfc3339;
use super::item::valid_size;
use super::send::{Auth, Bound, Throttle};
use super::write::{done, WriteError};
use super::{DriveClient, DriveError, API_TIMEOUT};

/// One revision of a file, as OneDrive describes it. Each field but the id may be missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRevision {
    /// OneDrive's id of the revision ("3.0"): what a restore names.
    pub id: String,
    /// When the revision was saved, in Unix seconds; `None` when Graph said nothing it
    /// could be read from.
    pub modified_at: Option<i64>,
    /// Who saved it: the user's, else the application's, else the device's display name.
    pub modified_by: Option<String>,
    /// Its size in bytes; `None` when Graph gave none, or one below 0.
    pub size: Option<u64>,
}

/// A `driveItemVersion` as Graph sends it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphRevision {
    id: String,
    last_modified_date_time: Option<String>,
    last_modified_by: Option<IdentitySet>,
    size: Option<i64>,
}

#[derive(Deserialize)]
struct IdentitySet {
    user: Option<Identity>,
    application: Option<Identity>,
    device: Option<Identity>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Identity {
    display_name: Option<String>,
}

impl From<GraphRevision> for FileRevision {
    fn from(revision: GraphRevision) -> Self {
        let modified_by = revision.last_modified_by.and_then(|set| {
            [set.user, set.application, set.device]
                .into_iter()
                .flatten()
                .filter_map(|identity| identity.display_name)
                .find(|name| !name.is_empty())
        });
        let modified_at = revision.last_modified_date_time.as_deref().and_then(parse_rfc3339);
        FileRevision { id: revision.id, modified_at, modified_by, size: valid_size(revision.size) }
    }
}

#[derive(Deserialize)]
struct Page {
    value: Vec<GraphRevision>,
    #[serde(rename = "@odata.nextLink")]
    next_link: Option<String>,
}

impl DriveClient {
    /// The revisions OneDrive keeps of file `item_id`, newest first: the first is its current
    /// content. Every page, followed only to Graph itself.
    pub async fn list_revisions(&self, item_id: &str) -> Result<Vec<FileRevision>, DriveError> {
        let mut url = self.item_url(item_id, Some("versions"))?;
        let mut revisions = Vec::new();
        let mut asked = HashSet::new();
        loop {
            if !asked.insert(url.clone()) {
                return Err(DriveError::Failed("Graph gave the same page of a file's revisions twice".into()));
            }
            let page: Page = self.get_json(url).await?;
            revisions.extend(page.value.into_iter().map(FileRevision::from));
            let Some(link) = page.next_link else { return Ok(revisions) };
            url = self.same_host(&link)?;
        }
    }

    /// Makes revision `revision_id` the current content of file `item_id`, guarded by
    /// `if_match`: the file's eTag as it was read. OneDrive keeps the content it replaces as
    /// a revision. The empty body is sent with its length: Graph can answer `411` without one.
    pub async fn restore_revision(&self, item_id: &str, revision_id: &str, if_match: &str) -> Result<(), WriteError> {
        let mut url = self.item_url(item_id, Some("versions"))?;
        url.path_segments_mut()
            .map_err(|()| DriveError::Failed("the Graph base URL cannot take a path".into()))?
            .push(revision_id)
            .push("restoreVersion");
        let response = self
            .send(&url, Auth::Account, Throttle::Return, Bound::Whole(API_TIMEOUT), |client| {
                client
                    .post(url.clone())
                    .header(header::IF_MATCH, if_match)
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::CONTENT_LENGTH, "0")
                    .body(Vec::new())
            })
            .await?;
        done(response).await
    }
}

#[cfg(test)]
mod tests;
