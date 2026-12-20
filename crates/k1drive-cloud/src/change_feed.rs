//! The drive's feed of changes, as the listing reads it: where a read starts
//! ([`ChangeFeedFrom`]), the service's token of a place in the feed ([`ChangeCursor`]), and
//! one page of it ([`ChangePage`]) of item states ([`CloudChange`]).
//!
//! **State owned:** none; values the implementation makes of an answer.
//!
//! **Tested without the rest:** nothing to test: no function decides here.

use crate::cloud_item::{CloudItemId, CloudItemState, ItemTag};

/// One entry of the feed: an item as it is now, or one that is gone. An implementation whose
/// service gives events rather than states reads each item's state itself
/// (`docs/design/cloud-services.md` §6.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloudChange {
    /// The drive's root.
    Root(CloudItemState),
    /// An item the drive has, as it is now.
    Present(CloudItemState),
    /// An item the drive does not have any more.
    Removed(CloudItemId),
    /// A directory of the drive whose inside a full listing could not read: what was known to be
    /// in it and below it is not said to be gone.
    Unread(CloudItemId),
    /// A directory of the drive whose inside was read, and told whole by this page and those
    /// before it: the tag it had then. With no tag it is to be read again, for something that was
    /// in it is missing and not said to be gone. From a service whose changes are found by the tags
    /// of its directories alone.
    Listed { folder: CloudItemId, tag: Option<ItemTag> },
}

impl CloudChange {
    /// The item the change is of.
    pub fn item_id(&self) -> &CloudItemId {
        match self {
            CloudChange::Root(state) | CloudChange::Present(state) => &state.item.item_id,
            CloudChange::Removed(item) | CloudChange::Unread(item) | CloudChange::Listed { folder: item, .. } => item,
        }
    }
}

/// The service's own token of a place in the feed, kept as text: Graph's link, Google's page
/// token, Dropbox's cursor, Box's stream position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeCursor(String);

impl From<String> for ChangeCursor {
    fn from(text: String) -> Self {
        Self(text)
    }
}

impl From<&str> for ChangeCursor {
    fn from(text: &str) -> Self {
        Self(text.to_owned())
    }
}

impl ChangeCursor {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

/// Where a read of the feed starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeFeedFrom {
    /// The beginning: every item the drive has, a full listing.
    Beginning,
    /// A place the service gave before.
    Cursor(ChangeCursor),
}

/// What follows a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangePageEnd {
    /// Another page of the same read, from this place.
    NextPage(ChangeCursor),
    /// The read is up to date: the next read of what changed starts here.
    UpToDate(ChangeCursor),
}

/// One page of the feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangePage {
    pub changes: Vec<CloudChange>,
    pub end: ChangePageEnd,
}
