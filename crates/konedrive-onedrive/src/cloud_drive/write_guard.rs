//! What OneDrive guards a write with (`If-Match`): the tag of the write's precondition
//! ([`WritePrecondition::guard`]), an item's eTag, which any change of the item moves, or a
//! content's cTag, which only a change of the content moves (`docs/design/writes.md` §4).
//!
//! **State owned:** none: a pure function.
//!
//! The eTag is enough for a write of the item: OneDrive moves an eTag with no change of
//! content (an image's moved twice within a minute of its upload), and the delta names an
//! item whose eTag alone moved, with the new eTag and the cTag it had (measured on a
//! personal account, 2026-10-11, by a change of the time of last change and of the
//! description). A content is guarded by its cTag, which none of that moves.
//!
//! **Tested without the rest:**
// test: a_write_with_nothing_to_guard_it_sends_an_empty_if_match

use konedrive_cloud::{WriteKind, WritePrecondition};

/// The `If-Match` of a write of `kind` under `precondition`: empty where it gives no tag.
pub(crate) fn if_match(precondition: &WritePrecondition, kind: WriteKind) -> String {
    precondition.guard(kind).map(|guard| guard.as_str().to_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests;
