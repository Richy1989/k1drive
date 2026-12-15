//! OneDrive: everything that talks to Microsoft Graph, and Microsoft's sign-in values.
//!
//! What the crate offers, by module:
//!
//! - Microsoft's sign-in values, in [`sign_in`]: where an app registration signs in, the
//!   scopes of each access mode, the host of the redirect. The sign-in itself is
//!   `konedrive-oauth`'s.
//! - The drive API, in [`drive`]: [`drive::DriveClient`], its items, its errors, the
//!   change notifications.
//! - QuickXorHash, in [`quickxor`].
//! - The drive as a cloud drive, in [`cloud_drive`]: [`OneDrive`], `konedrive_cloud`'s
//!   `CloudDrive`; and the names OneDrive refuses, in [`names`].
//!
//! The account's transfer pool and whether the service answers are `konedrive-cloud`'s; the
//! client reports into them.

pub mod cloud_drive;
pub mod drive;
pub mod names;
pub mod quickxor;
pub mod sign_in;

pub use cloud_drive::OneDrive;

/// `mutex`, locked; also after a holder of it panicked. What is done under a lock of this
/// crate is one assignment or one reading, so the data is whole either way.
pub(crate) fn lock<T: ?Sized>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
