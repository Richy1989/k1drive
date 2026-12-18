//! The content source of a folder that shows a cloud drive: a download reads the content
//! with what the drive says of it — its tag and the hash the bytes are checked against —
//! and a program's read asks a range as cheaply as the drive serves it
//! (`CloudDrive::read_content`, `CloudDrive::read_content_range`).
//!
//! **State owned:** none; the drive keeps what serves its ranges.
//!
//! **Tested without the rest:** what an answer says of the content's size, and the drive an
//! item is read from, over the cloud's implementation and a fake OneDrive.
// test: the_size_of_an_answer_is_the_one_cloud_said_and_none_when_it_said_none
// test: an_items_content_is_read_from_the_drive_of_its_binding

use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use k1drive_cloud::{ByteRange, CloudError, CloudItemReference, ContentHasher, ContentRead};

use super::source::{ContentSource, Fetched, SourceError, Version};
use crate::cloud_drives::CloudDrives;

/// The folder's drives as a content source: an item's content is read from the drive of its
/// binding (`docs/design/account-drives.md` §3).
pub(crate) struct CloudSource {
    drives: CloudDrives,
}

impl CloudSource {
    pub fn new(drives: CloudDrives) -> Self {
        Self { drives }
    }
}

#[async_trait]
impl ContentSource for CloudSource {
    async fn read_range(&self, item: &CloudItemReference, from: u64, end: u64) -> Result<Fetched, SourceError> {
        let read = self.drives.of(&item.drive_id).read_content_range(&item.item_id, ByteRange { from, end: Some(end) }).await.map_err(source_error)?;
        Ok(Fetched { served_from: read.served_from, size: None, mtime: SystemTime::UNIX_EPOCH, version: None, stream: read.stream })
    }

    fn forget(&self, item: &CloudItemReference) {
        self.drives.of(&item.drive_id).forget_content_range(&item.item_id);
    }

    async fn fetch(&self, item: &CloudItemReference, from: u64, end: Option<u64>) -> Result<Fetched, SourceError> {
        let read = self.drives.of(&item.drive_id).read_content(&item.item_id, ByteRange { from, end }).await.map_err(source_error)?;
        Ok(fetched_of(read))
    }

    /// The service's hasher, the same for every drive of it.
    fn content_hasher(&self) -> Box<dyn ContentHasher> {
        self.drives.own().content_hasher()
    }

    fn content_hasher_at(&self, offset: u64) -> Option<Box<dyn ContentHasher>> {
        self.drives.own().content_hasher_at(offset)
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
