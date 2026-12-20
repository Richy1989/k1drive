//! MD5, Google Drive's hash of a content (`md5Checksum`), in lower-case hexadecimal
//! ([`Md5Hasher`]). Taken from a content's start only: MD5 has no part that begins at an
//! offset, so a download is hashed whole.
//!
//! **State owned:** the hash of the bytes taken so far.
//!
//! **Tested without the rest:** the digests of known contents.
// test: the_hash_is_md5_in_lower_case_hexadecimal

use std::any::Any;

use k1drive_cloud::{ContentHash, ContentHasher};
use md5::{Digest, Md5};

/// MD5 of the bytes taken in order.
#[derive(Clone, Default)]
pub struct Md5Hasher {
    md5: Md5,
}

impl Md5Hasher {
    pub fn new() -> Self {
        Self::default()
    }

    /// The hash of `bytes`, whole.
    pub fn of(bytes: &[u8]) -> ContentHash {
        let mut hasher = Self::new();
        hasher.update(bytes);
        hasher.finish()
    }
}

impl ContentHasher for Md5Hasher {
    fn update(&mut self, bytes: &[u8]) {
        self.md5.update(bytes);
    }

    fn finish(&self) -> ContentHash {
        let hash = self.md5.clone().finalize();
        ContentHash::new(hash.iter().map(|byte| format!("{byte:02x}")).collect::<String>())
    }

    /// Never called: Google Drive's hash takes no part (`content_hasher_at` gives none).
    fn combine(&mut self, _part: &dyn ContentHasher) {
        unreachable!("MD5 is taken from a content's start only");
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
mod tests;
