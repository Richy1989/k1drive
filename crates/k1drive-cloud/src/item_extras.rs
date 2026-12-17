//! What a service may offer of an item beyond its content, each optional
//! ([`CloudError::Unsupported`](crate::cloud_error::CloudError::Unsupported) where it has none):
//! a thumbnail ([`Thumbnail`]), the revisions of a file ([`FileRevision`]), and a channel that
//! says when the drive changed ([`PushChannel`], [`PushHeard`]).
//!
//! **State owned:** none; values the implementation makes of an answer.
//!
//! **Tested without the rest:** nothing to test: no function decides here.

use async_trait::async_trait;

/// The size of a thumbnail asked for: its longer side, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThumbnailSize {
    pub pixels: u32,
}

/// What the service answered for a thumbnail, once the answer is final for this version of
/// the item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Thumbnail {
    /// The thumbnail's bytes, not yet decoded.
    Image(Vec<u8>),
    /// The service has none, or one too large to take.
    None,
    /// The service will not make one: why, as it said.
    Refused(String),
}

/// The service's id of a revision of a file: what a restore names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionId(String);

impl RevisionId {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One revision of a file, as the service describes it. Each field but the id may be missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRevision {
    pub id: RevisionId,
    /// When the revision was saved, in Unix seconds.
    pub modified_at: Option<i64>,
    /// Who saved it, as the service names them.
    pub modified_by: Option<String>,
    /// Its size in bytes.
    pub size: Option<u64>,
}

/// What a [`PushChannel`] heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushHeard {
    /// The drive changed, or may have changed unheard (the channel was renewed): a listing
    /// is due.
    Change,
    /// The service says the channel is alive, and nothing changed.
    Alive,
}

/// A channel over which the service says that the drive changed: OneDrive's notification
/// socket. Whoever holds it lists the changes when it speaks; while it is up, the listing
/// waits longer between cycles of its own. The channel keeps itself open: it renews what
/// the service gives for a time, and opens again when the account's proxy changes.
#[async_trait]
pub trait PushChannel: Send {
    /// What the channel hears next; `Err` with why when it ended: a new one is asked for
    /// then.
    async fn hear(&mut self) -> Result<PushHeard, String>;
    /// Where the channel goes to, for the journal.
    fn host(&self) -> String;
    /// Closes the channel, as the service asks to be told.
    async fn close(self: Box<Self>);
}
