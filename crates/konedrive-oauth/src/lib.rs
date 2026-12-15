//! Signing in to a cloud service with OAuth 2.0 as an installed app, and keeping its tokens:
//! whatever the service, with the values it gives (`docs/design/cloud-services.md` §3.3).
//!
//! What the crate offers, by module:
//!
//! - The sign-in, in [`oauth_client`], [`pkce`], [`loopback`] and [`device_code`]: the
//!   authorization address and the token endpoint, PKCE, the listener for the redirect, and
//!   the sign-in with a code entered on another device (RFC 8628).
//! - What a service's scopes are and what a granted one says, in [`access_scopes`].
//! - Access tokens for the service's callers, in [`token`], and the store the refresh token
//!   is kept in, in [`secret`].
//!
//! A service's own values — its addresses, its scopes, the host its redirect names — are its
//! implementation's (`konedrive-onedrive` for OneDrive). What only tests need (a secret store in
//! memory, a token seeded without a sign-in) is built with the feature `testing`, and in this
//! crate's own tests.

pub mod access_scopes;
pub mod device_code;
pub mod loopback;
pub mod oauth_client;
pub mod pkce;
pub mod secret;
pub mod token;

/// `mutex`, locked; also after a holder of it panicked. What is done under a lock of this
/// crate is one assignment or one reading, so the data is whole either way.
pub(crate) fn lock<T: ?Sized>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
