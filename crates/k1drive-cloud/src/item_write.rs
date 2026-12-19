//! What a write of an item carries: what the item must still be ([`WritePrecondition`]) for a
//! write of which kind ([`WriteKind`]) and the tag that guards it ([`WriteGuard`]), where a
//! content goes ([`UploadTarget`]) and the session it goes through ([`UploadSession`],
//! [`UploadProgress`], [`UploadPartAnswer`]), and a move ([`ItemMove`]).
//!
//! **State owned:** none; values a step makes of its row and the implementation of an answer.
//!
//! **Answers for:** which tag guards a write (`docs/design/writes.md` §4): a content is guarded
//! by the content tag of the content the cloud has, which a rename does not move, else the
//! synced content's, else the item tag; any other write by the item tag, else the synced
//! content's tag. A precondition that gives neither guards nothing: the step that plans the
//! write sends none such. Each service holds a write to the guard its own way: OneDrive in the
//! request (`If-Match`), Google Drive by a read just before it.
//!
//! **Tested without the rest:**
// test: an_items_write_is_guarded_by_its_item_tag_else_the_synced_content_tag
// test: a_content_is_guarded_by_the_clouds_content_tag_else_the_synced_one_else_the_item_tag
// test: a_found_item_meets_a_precondition_by_the_tag_its_write_is_guarded_with

use crate::cloud_item::{CloudItemId, CloudItemState, ContentTag, ItemTag};

/// What a write changes, which says what of a [`WritePrecondition`] guards it: a content
/// (an upload into an existing file), or the item itself (a move, a removal, a revision
/// restored).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteKind {
    Content,
    Item,
}

/// What the item must still be for a write to be made, as the step's row knows it. An
/// implementation enforces it in the request where the service can, and by reading the item
/// just before the write where it cannot (`docs/design/cloud-services.md` §4); a write it
/// does not hold for is [`CloudError::ItemChanged`](crate::cloud_error::CloudError::ItemChanged).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WritePrecondition {
    /// The item's tag the step was planned from.
    pub item_tag: Option<ItemTag>,
    /// The content tag of the item's cloud version, as the row knows it.
    pub cloud_content_tag: Option<ContentTag>,
    /// The content tag of the content the two sides agreed on.
    pub synced_content_tag: Option<ContentTag>,
}

impl WritePrecondition {
    /// The tag a write of `kind` under this precondition is guarded with; `None` where it gives
    /// none.
    pub fn guard(&self, kind: WriteKind) -> Option<WriteGuard> {
        let content_tag = |tag: &Option<ContentTag>| tag.clone().map(WriteGuard::ContentTag);
        let item_tag = || self.item_tag.clone().map(WriteGuard::ItemTag);
        match kind {
            WriteKind::Content => content_tag(&self.cloud_content_tag).or_else(|| content_tag(&self.synced_content_tag)).or_else(item_tag),
            WriteKind::Item => item_tag().or_else(|| content_tag(&self.synced_content_tag)),
        }
    }

    /// Whether `found` still has what a write of `kind` under this precondition is guarded
    /// with; never where nothing guards it.
    pub fn is_met_by(&self, found: &CloudItemState, kind: WriteKind) -> bool {
        self.guard(kind).is_some_and(|guard| guard.is_held_by(found))
    }
}

/// The tag a write is guarded with, and which of the item's it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteGuard {
    ItemTag(ItemTag),
    ContentTag(ContentTag),
}

impl WriteGuard {
    pub fn as_str(&self) -> &str {
        match self {
            Self::ItemTag(tag) => tag.as_str(),
            Self::ContentTag(tag) => tag.as_str(),
        }
    }

    /// Whether `found` still has the tag.
    pub fn is_held_by(&self, found: &CloudItemState) -> bool {
        match self {
            Self::ItemTag(tag) => found.item_tag.as_ref() == Some(tag),
            Self::ContentTag(tag) => found.content.as_ref().and_then(|content| content.content_tag.as_ref()) == Some(tag),
        }
    }
}

/// Where an uploaded content goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadTarget {
    /// A new file of the name in the directory: refused where the name is taken and the
    /// service tells names apart ([`NameRule::Unique`](crate::cloud_capabilities::NameRule::Unique)).
    /// Made with `requested_id` where the step asked for one
    /// ([`CloudDrive::request_item_id`](crate::cloud_drive::CloudDrive::request_item_id)).
    NewFile { parent: CloudItemId, name: String, requested_id: Option<CloudItemId> },
    /// The content of a file the service has, while it is what `precondition` says.
    Existing { item: CloudItemId, precondition: WritePrecondition },
}

/// An upload session the service opened: where its parts go, and until when it is kept. The
/// address is a credential: it is never logged whole.
#[derive(Clone, PartialEq, Eq)]
pub struct UploadSession {
    pub address: String,
    /// When the service ends the session by itself, Unix seconds, where it said.
    pub expires_at: Option<i64>,
    /// The size of the content the session sends: Google Drive's question of where a session
    /// stands names it.
    pub size: u64,
}

impl std::fmt::Debug for UploadSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UploadSession").field("expires_at", &self.expires_at).field("size", &self.size).finish_non_exhaustive()
    }
}

/// Where a session stands: the offset it expects next, and when it ends, where the service
/// said it (Unix seconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UploadProgress {
    pub next_offset: u64,
    pub expires_at: Option<i64>,
}

/// What the service answered a part of an upload, or a read of where its session stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadPartAnswer {
    /// The session wants more.
    More(UploadProgress),
    /// The content is whole: the item as the service has it now.
    Done(Box<CloudItemState>),
}

/// What a move changes of an item: any of a new name, a new directory, a new time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemMove {
    /// The name the service is to store: a web link's without the extension the folder shows it
    /// with.
    pub name: Option<String>,
    pub parent: Option<CloudItemId>,
    /// The content's time to set, Unix seconds.
    pub mtime: Option<i64>,
}

#[cfg(test)]
mod tests;
