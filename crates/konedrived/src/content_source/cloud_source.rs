//! The content source of a folder that shows a cloud drive: a download reads the content
//! with what the drive says of it — its tag and the hash the bytes are checked against —
//! and a program's read asks a range as cheaply as the drive serves it
//! (`CloudDrive::read_content`, `CloudDrive::read_content_range`).
//!
//! **State owned:** none; the drive keeps what serves its ranges.
//!
//! **Tested without the rest:** what an answer says of the content's size, over the cloud's
//! implementation and a fake OneDrive.
// test: the_size_of_an_answer_is_the_one_cloud_said_and_none_when_it_said_none

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use konedrive_cloud::{ByteRange, CloudDrive, CloudError, CloudItemId, ContentHasher, ContentRead};

use super::source::{ContentSource, Fetched, SourceError, Version};

pub(crate) struct CloudSource {
    drive: Arc<dyn CloudDrive>,
}

impl CloudSource {
    pub fn new(drive: Arc<dyn CloudDrive>) -> Self {
        Self { drive }
    }
}

#[async_trait]
impl ContentSource for CloudSource {
    async fn read_range(&self, item_id: &str, from: u64, end: u64) -> Result<Fetched, SourceError> {
        let read = self.drive.read_content_range(&CloudItemId::new(item_id), ByteRange { from, end: Some(end) }).await.map_err(source_error)?;
        Ok(Fetched { served_from: read.served_from, size: None, mtime: SystemTime::UNIX_EPOCH, version: None, stream: read.stream })
    }

    fn forget(&self, item_id: &str) {
        self.drive.forget_content_range(&CloudItemId::new(item_id));
    }

    async fn fetch(&self, item_id: &str, from: u64, end: Option<u64>) -> Result<Fetched, SourceError> {
        let read = self.drive.read_content(&CloudItemId::new(item_id), ByteRange { from, end }).await.map_err(source_error)?;
        Ok(fetched_of(read))
    }

    fn content_hasher(&self) -> Box<dyn ContentHasher> {
        self.drive.content_hasher()
    }

    fn content_hasher_at(&self, offset: u64) -> Option<Box<dyn ContentHasher>> {
        self.drive.content_hasher_at(offset)
    }
}

/// What a download is given of `read`. With no content tag there is no version at all: the
/// download checks the tag and the hash together.
fn fetched_of(read: ContentRead) -> Fetched {
    let ContentRead { served_from, size, mtime, content_tag, hash, stream } = read;
    let mtime = match u64::try_from(mtime) {
        Ok(seconds) if seconds > 0 => SystemTime::UNIX_EPOCH + Duration::from_secs(seconds),
        _ => SystemTime::UNIX_EPOCH,
    };
    // As the cloud said it: a size it left out is not a size of 0.
    Fetched { served_from, size, mtime, version: content_tag.map(|content_tag| Version { content_tag, hash }), stream }
}

/// A missing item — and a signed-out account, which no retry can fix — ends the download at
/// once; everything else is worth another try. A throttle is told apart from the rest of
/// what passes, with the time the cloud named where the drive did not wait it out.
fn source_error(error: CloudError) -> SourceError {
    match error {
        CloudError::NotFound => SourceError::NotFound(error.to_string()),
        CloudError::SignedOut => SourceError::SignedOut(error.to_string()),
        CloudError::Throttled { retry_after } => SourceError::Throttled { detail: error.to_string(), retry_after },
        other => SourceError::Transient(other.to_string()),
    }
}

#[cfg(test)]
mod tests;
