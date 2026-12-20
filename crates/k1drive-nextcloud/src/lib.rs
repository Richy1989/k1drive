//! Nextcloud: everything that talks to a Nextcloud server, over WebDAV.
//!
//! What the crate offers, by module:
//!
//! - The address of a person's server, in [`server_address`].
//! - Signing in, in the browser, in [`sign_in`].
//! - The requests, in [`webdav`]: [`webdav::WebDavClient`], and the answers it reads.
//! - SHA-1, the hash most Nextcloud clients send with a content, in [`sha1_hasher`].
//! - The drive as a cloud drive, in [`cloud_drive`]: [`NextcloudDrive`], `k1drive_cloud`'s
//!   `CloudDrive`.

pub mod cloud_drive;
pub mod server_address;
pub mod sha1_hasher;
pub mod sign_in;
pub mod webdav;

pub use cloud_drive::NextcloudDrive;
pub use server_address::ServerAddress;
pub use webdav::WebDavClient;

/// A fake Nextcloud on wiremock: this crate's tests, and the VM suite (`testing`).
#[cfg(any(test, feature = "testing"))]
pub mod fake_nextcloud;

/// `mutex`, locked; also after a holder of it panicked. What is done under a lock of this
/// crate is one assignment or one reading, so the data is whole either way.
pub(crate) fn lock<T: ?Sized>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
