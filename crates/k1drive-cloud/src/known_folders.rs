//! What the folder knows of the drive from the listings before ([`KnownFolders`]), asked by a
//! service that has no feed of changes and finds them by comparing (Nextcloud): its tags of
//! folders, and what was in each. The answers are the rows of the folder's store, so a service
//! that asks here keeps no second copy of the drive, and knows after a restart what it knew before.
//!
//! **State owned:** none.
//!
//! **Tested without the rest:** nothing to test: no function decides here.

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;

use crate::cloud_error::CloudError;
use crate::cloud_item::{CloudItemId, ItemTag, Placement};

/// The drive's root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownRoot {
    pub item_id: CloudItemId,
    /// The tag it had when it was listed ([`CloudChange::Listed`](crate::CloudChange::Listed));
    /// `None` when it is to be listed.
    pub listed_tag: Option<ItemTag>,
}

/// A folder of the drive, where it is as far as is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownFolder {
    pub item_id: CloudItemId,
    /// The folders it is in, from the one that holds it up to the root.
    pub above: Vec<CloudItemId>,
    /// The names from the root down, as the service has them.
    pub path: Vec<String>,
}

/// An item of a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownChild {
    pub item_id: CloudItemId,
    pub item_tag: Option<ItemTag>,
    pub placement: Placement,
    /// As [`KnownRoot::listed_tag`], for a folder.
    pub listed_tag: Option<ItemTag>,
}

/// Folders [`KnownFolders::list_unlisted`] leaves out.
#[derive(Debug, Clone, Default)]
pub struct LeftOut {
    /// These, and not what is below them.
    pub folders: Arc<HashSet<CloudItemId>>,
    /// These and all that is below them.
    pub with_all_below: Arc<HashSet<CloudItemId>>,
}

/// What the server says of its own state, beside what it said when the rows were first listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerState {
    /// It is the one the rows are of.
    Same,
    /// The server was put back to an older state since.
    Another,
    /// It said one before, and does not now.
    NotSaid,
}

/// The folder's store, as it was last written. Every answer is of one moment.
#[async_trait]
pub trait KnownFolders: Send + Sync {
    /// Compares the mark the server gives its state with the one the rows are of; the first is kept.
    /// Asked before anything is compared with the rows or told of the drive.
    /// Only a fresh root request starting a listing may clear a previously detected restore.
    async fn compare_server_state(&self, mark: Option<&str>, starts_listing: bool) -> Result<ServerState, CloudError>;
    /// The root; `None` before a listing named it.
    async fn find_root(&self) -> Result<Option<KnownRoot>, CloudError>;
    /// At most `limit` of the folders to be listed, but for the root and those `left_out`.
    async fn list_unlisted(&self, left_out: LeftOut, limit: usize) -> Result<Vec<KnownFolder>, CloudError>;
    /// What is in `folder`.
    async fn list_children(&self, folder: &CloudItemId) -> Result<Vec<KnownChild>, CloudError>;
    /// The names from the root down to `item`; `None` where the drive has no such item.
    async fn find_path(&self, item: &CloudItemId) -> Result<Option<Vec<String>>, CloudError>;
    /// The tag `folder` was listed at, when every folder below it was listed too and no listing is
    /// under way: while the folder has this tag, all that is in it is known.
    async fn find_tag_known_whole(&self, folder: &CloudItemId) -> Result<Option<ItemTag>, CloudError>;
}
