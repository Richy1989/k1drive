//! Where a download gets its bytes from (`ContentSource`), and the download of a whole file
//! from one of those sources, in one stream or in parts.

use std::time::SystemTime;

use async_trait::async_trait;
use k1drive_cloud::{CloudItemReference, ContentHash, ContentHasher, ContentTag};
use tokio::io::AsyncRead;

mod download;
mod guards;
pub(crate) mod parts;
mod target;

pub(crate) use download::download_staged;

/// The item `id` of the drive `d0`: what the tests of a download ask a source for.
#[cfg(test)]
pub(crate) fn item_of_test_drive(id: &str) -> CloudItemReference {
    CloudItemReference { drive_id: k1drive_cloud::DriveId::new("d0").expect("a drive id"), item_id: k1drive_cloud::CloudItemId::new(id) }
}
pub(crate) use parts::{Share, Split};

#[derive(Debug, thiserror::Error)]
pub(crate) enum SourceError {
    #[error("{0}")]
    NotFound(String),
    /// The cloud answered with another content than the one that was asked for: nothing of
    /// it may be written, and no try again helps.
    #[error("{0}")]
    AnotherContent(String),
    #[error("{0}")]
    Transient(String),
    /// The account is signed out (401): no try again helps until the sign-in.
    #[error("{0}")]
    SignedOut(String),
    /// The cloud holds the account back (429, 503), with the time it named when the source
    /// was told one.
    #[error("{detail}")]
    Throttled { detail: String, retry_after: Option<std::time::Duration> },
}

pub(crate) struct Fetched {
    /// The offset this stream actually starts at.
    ///
    /// A download asks for `from` and writes what comes back at `from`; a source
    /// that silently serves something else corrupts the file and there is no
    /// way to notice after the fact. This is not a theoretical
    /// implementor: OneDrive's source issues HTTP `Range` requests, and a
    /// server that answers `200` instead of `206` — which is always allowed —
    /// restarts the body at 0. Reporting the served offset is the only thing
    /// that makes that case detectable, so every implementation must set it
    /// to the offset of the first byte of `stream`, not to the offset it was
    /// asked for.
    pub(crate) served_from: u64,
    /// The item's size by now, when the source said one. `None` is "not said", never an
    /// empty file: the cloud's metadata may leave the size out, and the answer to a range a
    /// program reads tells nothing of the item (`read_range`). Whoever reads it decides
    /// what an answer without a size is to them; a download refuses it
    /// (`guards::check_answer`), but for one of the very content it asked for, whose size it
    /// knows (`mount::item_downloader::download_source`).
    pub(crate) size: Option<u64>,
    pub(crate) mtime: SystemTime,
    /// `None` from a source that cannot say (`LocalDir`): nothing is then
    /// verified or checkpointed.
    pub(crate) version: Option<Version>,
    pub(crate) stream: Box<dyn AsyncRead + Send + Unpin>,
}

/// Which version of a file a source's bytes belong to, when it can say: the content's tag,
/// and the hash the whole file must match, of the source's kind
/// ([`ContentSource::content_hasher`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Version {
    pub(crate) content_tag: ContentTag,
    pub(crate) hash: Option<ContentHash>,
}

#[async_trait]
pub(crate) trait ContentSource: Send + Sync {
    /// Bytes of `item` starting at `from`, plus the item's current size and mtime.
    ///
    /// `end` is where the bytes wanted stop — the offset of the first byte not
    /// wanted — or `None` for the rest of the file: one piece of a download
    /// in parts asks for its own range only. A source may still
    /// serve more than that; the download reads no further than `end`.
    ///
    /// A `from` at the end of the item or past it is answered, not refused: an empty stream
    /// with the item's size and version. A download that continues from a checkpoint learns
    /// the item's size by now only from this answer, and drops a checkpoint the item has
    /// become too short for (`guards::resume`); a source that failed such a fetch would
    /// have it broken off three times with the checkpoint kept. OneDrive's
    /// `CloudDrive::read_content` answers a `416` this way, and a file read past its end is empty.
    async fn fetch(&self, item: &CloudItemReference, from: u64, end: Option<u64>) -> Result<Fetched, SourceError>;

    /// Bytes `from`..`end` of `item` for a program that reads the file, not for a download
    /// of it: a folder served through FUSE answers a read of a file that is not downloaded
    /// with them (`crate::mount`). Nothing is verified against them, so only `served_from`
    /// and the stream of the answer count; a source may leave the rest empty. A source that
    /// asks for an address before it asks for the bytes may remember the address between
    /// reads ([`forget`](Self::forget)).
    async fn read_range(&self, item: &CloudItemReference, from: u64, end: u64) -> Result<Fetched, SourceError> {
        self.fetch(item, from, Some(end)).await
    }

    /// The item changed or is gone: whatever the source remembered of it is dropped.
    fn forget(&self, _item: &CloudItemReference) {}

    /// How far a download in parts has come as a whole: `done` bytes of the
    /// file's `size` are on disk. No one of its streams can tell, so the
    /// download says it here; a source that shows progress
    /// (`tracked::Tracked`) shows this one.
    fn progress(&self, _done: u64, _size: u64) {}

    /// The download does not trust what is on disk of the file any more — the hash of
    /// the bytes it wrote does not match, the file changed in the cloud between two
    /// answers, or the checkpoint it was to go on from cannot be continued: nothing of
    /// it counts from this moment. Said before the download starts over or gives up
    /// (`guards::StartOver`); a source that tells readers how far the file is written
    /// takes that back here.
    fn reject_written(&self) {}

    /// A hasher of the kind of the hashes the source's versions carry, for bytes from the
    /// content's start: what a download checks its bytes with.
    fn content_hasher(&self) -> Box<dyn ContentHasher>;

    /// A hasher of the part of a content that begins at `offset`, to be combined with the
    /// others; `None` where the kind allows no part, and a download is not split then.
    fn content_hasher_at(&self, _offset: u64) -> Option<Box<dyn ContentHasher>> {
        None
    }
}
