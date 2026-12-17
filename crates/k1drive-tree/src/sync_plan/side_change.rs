//! What one side did to one item since the two sides last agreed, read off its row: the
//! local version against the synced one, and the cloud version against the synced one.
//! Whether the item exists there, and when it does, its place and its content.

use crate::model::{ContentHash, ContentTag};
use crate::model::{ContentVersion, Item, ItemVersion};

/// What a side did to an item, against what the two sides last agreed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SideChange {
    /// The side does not have the item, and nothing was agreed on: it never had it.
    NeverWas,
    /// The side does not have the item, and something was agreed on: it removed it.
    Removed,
    /// The side has the item. When nothing was agreed on it is new there: its place then
    /// reads as moved, and a file's content as changed.
    IsThere { place: PlaceChange, content: ContentChange },
}

/// The place a side has an item at, against the synced place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlaceChange {
    Same,
    /// Another directory or another name, compared as the names were given.
    Moved,
}

/// The content a side has of a file, against another content. A directory has none, and
/// reads as the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContentChange {
    Same,
    Changed,
    /// A program changed the content here and no hash of it is known, while the other
    /// content has one: only hashing the local content tells whether the bytes are the
    /// same.
    NotKnownWithoutHash,
}

impl SideChange {
    /// What was done here: the local version of `item` against what was agreed on.
    pub(crate) fn of_local(item: &Item) -> Self {
        Self::of(item, item.local.as_ref(), compare_local_content)
    }

    /// What was done in the cloud: the cloud version of `item` against what was agreed on.
    pub(crate) fn of_cloud(item: &Item) -> Self {
        Self::of(item, item.cloud.as_ref(), compare_cloud_content)
    }

    fn of(item: &Item, version: Option<&ItemVersion>, compare_content: fn(Option<&ContentVersion>, Option<&ContentVersion>) -> ContentChange) -> Self {
        let was_agreed_on = item.synced_place.is_some() || item.synced_content.is_some();
        match version {
            None if was_agreed_on => SideChange::Removed,
            None => SideChange::NeverWas,
            Some(version) => SideChange::IsThere {
                place: if version.place == item.synced_place { PlaceChange::Same } else { PlaceChange::Moved },
                content: compare_content(version.content.as_ref(), item.synced_content.as_ref()),
            },
        }
    }
}

/// The hash of a content, when one is known.
fn hash_of(content: &ContentVersion) -> Option<&ContentHash> {
    match content {
        ContentVersion::Hashed { hash, .. } => hash.as_ref(),
        ContentVersion::ChangedHere { .. } => None,
    }
}

/// The content tag of a content, when the cloud gave one.
fn content_tag_of(content: &ContentVersion) -> Option<&ContentTag> {
    match content {
        ContentVersion::Hashed { content_tag, .. } => content_tag.as_ref(),
        ContentVersion::ChangedHere { .. } => None,
    }
}

/// The local content of a file against another content, the synced one or the cloud's. The
/// first that holds:
///
/// - the same content version, whole: the same;
/// - another size: changed, and no hash is needed to know it;
/// - no hash here and the content tag of the other, with its time in whole seconds: the same. Such
///   a local content was taken from the mark of a copy on disk, and the mark survives an
///   edit in place, so the content tag alone does not say it;
/// - a hash on both: the same when the hashes are, whatever the times and the content tags say;
/// - no hash here and one there: not known without hashing the local content;
/// - no hash there: changed. No hash of what the cloud has can be computed here, so a local
///   content that is not that content version is kept as another content.
pub(crate) fn compare_local_content(local: Option<&ContentVersion>, other: Option<&ContentVersion>) -> ContentChange {
    match (local, other) {
        (None, None) => ContentChange::Same,
        (None, Some(_)) | (Some(_), None) => ContentChange::Changed,
        (Some(local), Some(other)) if local == other => ContentChange::Same,
        (Some(local), Some(other)) if local.size() != other.size() => ContentChange::Changed,
        (Some(local), Some(other)) if hash_of(local).is_none() && content_tag_of(local).is_some() && content_tag_of(local) == content_tag_of(other) && local.mtime().0 == other.mtime().0 => ContentChange::Same,
        (Some(local), Some(other)) => match (hash_of(local), hash_of(other)) {
            (Some(local), Some(other)) if local == other => ContentChange::Same,
            (Some(_), Some(_)) => ContentChange::Changed,
            (None, Some(_)) => ContentChange::NotKnownWithoutHash,
            (_, None) => ContentChange::Changed,
        },
    }
}

/// Whether two contents are one content version but for the time: the same size, the same
/// hash and content tag, each there or not on both, and for a content changed here the same count
/// of changes. A time by itself tells no content from another: it is set here on a clean
/// copy without a byte changing, and changed in the cloud likewise.
pub(crate) fn is_same_content_but_for_time(one: Option<&ContentVersion>, other: Option<&ContentVersion>) -> bool {
    match (one, other) {
        (None, None) => true,
        (None, Some(_)) | (Some(_), None) => false,
        (Some(ContentVersion::Hashed { size, hash, content_tag, .. }), Some(ContentVersion::Hashed { size: other_size, hash: other_hash, content_tag: other_tag, .. })) => (size, hash, content_tag) == (other_size, other_hash, other_tag),
        (Some(ContentVersion::ChangedHere { size, change_count, .. }), Some(ContentVersion::ChangedHere { size: other_size, change_count: other_count, .. })) => (size, change_count) == (other_size, other_count),
        (Some(ContentVersion::Hashed { .. }), Some(ContentVersion::ChangedHere { .. })) | (Some(ContentVersion::ChangedHere { .. }), Some(ContentVersion::Hashed { .. })) => false,
    }
}

/// The content the cloud has of a file against the synced one: the same, or changed. The
/// same content version, whatever its time ([`is_same_content_but_for_time`]), a hash on
/// both that is the same, or, where a hash is missing, a content tag on both that is the same,
/// with the same size: the same. Never "not known": what the cloud has cannot be hashed
/// here. A row whose two contents are one but for the time is not among those the store
/// reads as changed in the cloud (`item_row::CHANGED_IN_CLOUD`), so it must read as the
/// same here too: a plan given every row says what a plan given what differs says.
pub(crate) fn compare_cloud_content(cloud: Option<&ContentVersion>, synced: Option<&ContentVersion>) -> ContentChange {
    match (cloud, synced) {
        (None, None) => ContentChange::Same,
        (None, Some(_)) | (Some(_), None) => ContentChange::Changed,
        (Some(cloud), Some(synced)) if is_same_content_but_for_time(Some(cloud), Some(synced)) => ContentChange::Same,
        (Some(cloud), Some(synced)) if cloud.size() != synced.size() => ContentChange::Changed,
        (Some(cloud), Some(synced)) => {
            let same = match (hash_of(cloud), hash_of(synced)) {
                (Some(cloud), Some(synced)) => cloud == synced,
                _ => content_tag_of(cloud).is_some() && content_tag_of(cloud) == content_tag_of(synced),
            };
            if same {
                ContentChange::Same
            } else {
                ContentChange::Changed
            }
        }
    }
}

#[cfg(test)]
mod tests;
