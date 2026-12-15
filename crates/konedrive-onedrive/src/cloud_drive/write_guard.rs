//! What OneDrive guards a write with (`If-Match`), out of the write's precondition: an item's
//! eTag, which any change of the item moves, or a content's cTag, which only a change of the
//! content moves (`docs/design/writes.md` §4).
//!
//! **State owned:** none: pure functions.
//!
//! **Answers for:** a content is guarded by the cTag of the content the cloud has, which a
//! rename does not move, else the synced content's, else the eTag; any other write by the
//! eTag, else the synced content's cTag. A precondition that gives neither guards with an
//! empty tag: the step that plans the write sends none such.
//!
//! The eTag is enough for a write of the item: OneDrive moves an eTag with no change of
//! content (an image's moved twice within a minute of its upload), and the delta names an
//! item whose eTag alone moved, with the new eTag and the cTag it had (measured on a
//! personal account, 2026-10-11, by a change of the time of last change and of the
//! description). A content is guarded by its cTag, which none of that moves.
//!
//! **Tested without the rest:**
// test: an_items_write_is_guarded_by_its_etag_else_the_synced_ctag
// test: a_content_is_guarded_by_the_clouds_ctag_else_the_synced_one_else_the_etag
// test: a_found_item_meets_a_precondition_by_the_tag_its_write_is_guarded_with

use konedrive_cloud::{CloudItemState, WriteKind, WritePrecondition};

/// The tag of an `If-Match`, and which of the item's it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WriteGuard {
    ETag(String),
    CTag(String),
}

impl WriteGuard {
    pub(crate) fn as_str(&self) -> &str {
        match self {
            Self::ETag(tag) | Self::CTag(tag) => tag,
        }
    }

    /// Whether `found` still has the tag.
    fn is_held_by(&self, found: &CloudItemState) -> bool {
        match self {
            Self::ETag(tag) => found.item_tag.as_ref().is_some_and(|found| found.as_str() == tag),
            Self::CTag(tag) => found.content.as_ref().and_then(|content| content.content_tag.as_ref()).is_some_and(|found| found.as_str() == tag),
        }
    }
}

/// What a write of `kind` made under `precondition` is guarded with.
pub(crate) fn decide_guard(precondition: &WritePrecondition, kind: WriteKind) -> Option<WriteGuard> {
    let ctag = |tag: &Option<konedrive_cloud::ContentTag>| tag.as_ref().map(|tag| WriteGuard::CTag(tag.as_str().to_owned()));
    let etag = || precondition.item_tag.as_ref().map(|tag| WriteGuard::ETag(tag.as_str().to_owned()));
    match kind {
        WriteKind::Content => ctag(&precondition.cloud_content_tag).or_else(|| ctag(&precondition.synced_content_tag)).or_else(etag),
        WriteKind::Item => etag().or_else(|| ctag(&precondition.synced_content_tag)),
    }
}

/// The `If-Match` of a write of `kind` under `precondition`.
pub(crate) fn if_match(precondition: &WritePrecondition, kind: WriteKind) -> String {
    decide_guard(precondition, kind).map(|guard| guard.as_str().to_owned()).unwrap_or_default()
}

/// Whether `found` still has what a write of `kind` under `precondition` is guarded with;
/// never where nothing guards it.
pub(crate) fn meets_precondition(found: &CloudItemState, precondition: &WritePrecondition, kind: WriteKind) -> bool {
    decide_guard(precondition, kind).is_some_and(|guard| guard.is_held_by(found))
}

#[cfg(test)]
mod tests;
