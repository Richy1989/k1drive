//! The local file whose content an upload sends, as its parts read it
//! (`k1drive_cloud::UploadContent`).
//!
//! **State owned:** none: the file the step opened (`LocalContentFile`), shared with the step.
//!
//! **Answers for:** every byte a part sends being read from that file between the checks of its
//! size and time (`LocalContentFile::read_part`), off the runtime; and why a read failed, as the
//! part says it (`ContentNotRead`): a read whose blocking task ended before it answered is
//! `Ended`.
//!
//! **Tested without the rest**, over the fixture (`item_fixture`):
// test: a_read_is_the_files_bytes_and_a_changed_file_says_so

use std::sync::Arc;

use async_trait::async_trait;
use bytes::Bytes;
use k1drive_cloud::{ContentNotRead, UploadContent};

use crate::mount::LocalContentFile;

/// The content of a local file, read for the parts of its upload.
pub(crate) struct UploadContentFile {
    file: Arc<LocalContentFile>,
}

impl UploadContentFile {
    pub(crate) fn new(file: Arc<LocalContentFile>) -> Self {
        Self { file }
    }
}

#[async_trait]
impl UploadContent for UploadContentFile {
    async fn read(&self, offset: u64, len: usize) -> Result<Bytes, ContentNotRead> {
        let file = Arc::clone(&self.file);
        match crate::task_start::blocking(move || file.read_part(offset, len)).await {
            Ok(read) => read.map(Bytes::from),
            Err(_) => Err(ContentNotRead::Ended),
        }
    }
}

#[cfg(test)]
mod tests;
