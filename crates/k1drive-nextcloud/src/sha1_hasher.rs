//! SHA-1, the hash Nextcloud's own clients send with a content (`oc:checksums`), in lower-case
//! hexadecimal ([`Sha1Hasher`]). The server makes none itself: a file uploaded another way has
//! no hash. Taken from a content's start only, so a download is hashed whole.
//!
//! **State owned:** the hash of the bytes taken so far.
//!
//! **Tested without the rest:** the digests of known contents.
// test: the_hash_is_sha1_in_lower_case_hexadecimal

use std::any::Any;

use k1drive_cloud::{ContentHash, ContentHasher};
use sha1::{Digest, Sha1};

/// SHA-1 of the bytes taken in order.
#[derive(Clone, Default)]
pub struct Sha1Hasher {
    sha1: Sha1,
}

impl Sha1Hasher {
    pub fn new() -> Self {
        Self::default()
    }
}

impl ContentHasher for Sha1Hasher {
    fn update(&mut self, bytes: &[u8]) {
        self.sha1.update(bytes);
    }

    fn finish(&self) -> ContentHash {
        ContentHash::new(self.sha1.clone().finalize().iter().map(|byte| format!("{byte:02x}")).collect::<String>())
    }

    /// Never called: Nextcloud's hash takes no part (`content_hasher_at` gives none).
    fn combine(&mut self, _part: &dyn ContentHasher) {
        unreachable!("SHA-1 is taken from a content's start only");
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
mod tests;
