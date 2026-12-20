//! What a request to the service came back with, by what the daemon does next
//! ([`CloudError`], `docs/design/cloud-services.md` §3.4). Every implementation maps its
//! answers onto it; the daemon never reads a status.
//!
//! **State owned:** none.
//!
//! **Tested without the rest:** nothing to test: no function decides here.

use std::time::Duration;

use crate::upload_part::ContentNotRead;

/// The longest wait a service's "retry after" is taken at: a sanity bound against a garbled
/// or hostile answer, not a policy (`docs/design/writes.md` §6.2).
pub const MAX_RETRY_AFTER: Duration = Duration::from_secs(3600);

/// A request that did not do what was asked, by what follows.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CloudError {
    /// The account's token cannot be had: it signs in again.
    #[error("signed out: sign in again")]
    SignedOut,
    /// The service asked to wait, for the whole account: at least `retry_after` where it said
    /// how long (bounded by [`MAX_RETRY_AFTER`]).
    #[error("asked to wait before the next request")]
    Throttled { retry_after: Option<Duration> },
    /// The item is not what the write's precondition says: it changed since it was read.
    #[error("the item changed since it was last read")]
    ItemChanged,
    /// An item of that name is already there: on a make, at an upload's end, on a move.
    #[error("an item of that name is already there")]
    NameTaken,
    /// The item, or the directory the request names, is not there.
    #[error("the item is not there any more")]
    NotFound,
    /// The upload session takes no more: it expired, was cancelled or ended.
    #[error("the upload session has ended")]
    UploadSessionEnded,
    /// The part's content could not be read while it was sent, and the request was given up
    /// before its end: the service took no whole part. Never sent again by the service.
    #[error("the part's content was not read: {0}")]
    UploadPartNotRead(ContentNotRead),
    /// The drive is full.
    #[error("the drive is full")]
    NoSpace,
    /// The item is locked, most likely open elsewhere.
    #[error("the item is locked")]
    Locked,
    /// The service does not let this account make the change.
    #[error("the change is not allowed")]
    Forbidden,
    /// The file is larger than the service takes.
    #[error("the file is larger than the service takes")]
    TooLarge,
    /// The service refuses the request for good, most often for the name: its own message.
    #[error("refused: {0}")]
    Refused(String),
    /// The change feed's place is no longer served: the drive is listed again from the
    /// beginning.
    #[error("the change feed has expired and the drive must be listed again")]
    ChangeFeedExpired,
    /// The server was put back from a backup since the drive was listed: what it lacks was not
    /// deleted, and nothing is taken over from it.
    #[error("the server was restored from a backup")]
    ServerRestored,
    /// The service has no such operation (an optional one of `CloudDrive`).
    #[error("the service offers no such operation")]
    Unsupported,
    /// Nothing says whether the request reached the service: the network, a timeout, a
    /// server's failure, an answer that cannot be read. A write reads once what became of it.
    #[error("{0}")]
    Transient(String),
    /// The service answered, and refused for certain: the request changed nothing.
    #[error("{0}")]
    Failed(String),
}
