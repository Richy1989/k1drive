//! One part of an upload, read from its content while it is sent (`docs/design/writes.md`
//! §4.3): where the part lies in the content ([`UploadPart`]), the content it is read from
//! ([`UploadContent`]), and why a read failed ([`ContentNotRead`]). A part is never held whole:
//! the HTTP client takes its bytes in reads of at most [`UploadPart::READ`], each counted into
//! the account's transfer pool as it is taken, and a read is let go once it is written out.
//!
//! **State owned:** none beyond the part's place and its content's handle.
//!
//! **Tested without the rest:**
// test: a_part_of_no_bytes_is_refused
// test: a_part_is_read_in_reads_of_at_most_read_bytes_each_counted
// test: a_read_that_fails_ends_the_reads_with_why
// test: why_a_read_failed_is_found_among_an_errors_sources

use std::error::Error;
use std::sync::Arc;

use async_trait::async_trait;
use bytes::Bytes;
use futures_util::stream::{self, Stream};

use crate::transfer_pool::{Direction, TransferPool};

/// Why the content of a part could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ContentNotRead {
    /// The content is not the one the upload sends any more: its size or its time moved, or it
    /// ends before the part does.
    #[error("the content changed while it was read")]
    Changed,
    /// The read failed with the system's error `errno`.
    #[error("the content could not be read (errno {errno})")]
    Failed { errno: i32 },
    /// The read ended before it answered: its task panicked.
    #[error("the read of the content ended before it answered")]
    Ended,
}

impl ContentNotRead {
    /// Why a read failed, where `error` or one of its sources says it: a send whose body a
    /// failed read ended carries it below the HTTP client's errors.
    pub fn find_in<'a>(error: &'a (dyn Error + 'static)) -> Option<&'a ContentNotRead> {
        let mut next = Some(error);
        while let Some(error) = next {
            if let Some(found) = error.downcast_ref::<ContentNotRead>() {
                return Some(found);
            }
            next = error.source();
        }
        None
    }
}

/// The content an upload sends, read by offset: a local file, or bytes in memory.
#[async_trait]
pub trait UploadContent: Send + Sync {
    /// `len` bytes from `offset`: exactly so many, or why not.
    async fn read(&self, offset: u64, len: usize) -> Result<Bytes, ContentNotRead>;
}

/// Bytes in memory, read as slices of them, with no copy: what the tests and the test account's
/// harness send.
#[async_trait]
impl UploadContent for Bytes {
    async fn read(&self, offset: u64, len: usize) -> Result<Bytes, ContentNotRead> {
        let start = usize::try_from(offset).map_err(|_| ContentNotRead::Changed)?;
        let end = start.checked_add(len).filter(|end| *end <= self.len()).ok_or(ContentNotRead::Changed)?;
        Ok(self.slice(start..end))
    }
}

/// One part of an upload: where it lies in the content, and the content it is read from. Never
/// of no bytes.
#[derive(Clone)]
pub struct UploadPart {
    offset: u64,
    length: u64,
    content: Arc<dyn UploadContent>,
}

impl std::fmt::Debug for UploadPart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UploadPart").field("offset", &self.offset).field("length", &self.length).finish_non_exhaustive()
    }
}

impl UploadPart {
    /// The most one read of a part takes. What a part holds while it is sent is a few of these.
    pub const READ: usize = 256 * 1024;

    /// The `length` bytes of `content` from `offset`; `None` for no bytes, which no service
    /// takes as a part.
    pub fn new(content: Arc<dyn UploadContent>, offset: u64, length: u64) -> Option<Self> {
        (length > 0).then_some(Self { offset, length, content })
    }

    /// Where the part begins in the content.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// How many bytes the part has: never 0.
    pub fn length(&self) -> u64 {
        self.length
    }

    /// Where the part ends in the content: the byte after its last.
    pub fn end(&self) -> u64 {
        self.offset + self.length
    }

    /// The content from its first byte to this part's end: what a service that is told the hash
    /// of the whole content with its last part hashes.
    pub fn up_to_end(&self) -> Self {
        Self { offset: 0, length: self.end(), content: Arc::clone(&self.content) }
    }

    /// The part's bytes as the HTTP client takes them: reads of at most [`READ`](Self::READ)
    /// bytes, one at a time, each counted into `pool` as gone up when it is taken. Made anew for
    /// each send of the part, which so reads the content again. A read that fails ends the
    /// stream with why.
    pub fn reads(&self, pool: Arc<TransferPool>) -> impl Stream<Item = Result<Bytes, ContentNotRead>> + Send + 'static {
        let (content, end) = (Arc::clone(&self.content), self.end());
        stream::try_unfold(self.offset, move |at| {
            let (content, pool) = (Arc::clone(&content), Arc::clone(&pool));
            async move {
                if at >= end {
                    return Ok(None);
                }
                let len = (end - at).min(Self::READ as u64);
                let bytes = content.read(at, len as usize).await?;
                pool.moved(Direction::Up, len);
                Ok(Some((bytes, at + len)))
            }
        })
    }
}

#[cfg(test)]
mod tests;
