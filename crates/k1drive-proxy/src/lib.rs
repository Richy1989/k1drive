//! Which proxy each connection of K1Drive goes through, the HTTP clients that follow it
//! (`docs/design/accounts.md` §12), and the JSON of their answers. The service alone uses it: every
//! connection is its own.
//!
//! What the crate offers, by module:
//!
//! - The person's choice, in [`proxy_setting`]: the system's settings, no proxy, or one
//!   address of their own.
//! - What the system says for one host, in [`system_proxy`]: the desktop portal's list or the
//!   environment's variables, read as one proxy or none. The portal is asked in [`portal`]:
//!   no desktop's own files are ever read.
//! - [`proxy_resolver::ProxyResolver`]: the choice, and what the system said for each host
//!   lately; it answers which proxy, if any, one URL goes through.
//! - [`http_client::HttpClient`]: the HTTP client that sends each request through the proxy its
//!   host goes through, and follows no redirect.
//! - [`json_answer::read_json`]: the JSON of an answer, and what of one could not be read.
//!
//! A small HTTP proxy, a small SOCKS5 proxy and a portal's proxy resolver, for tests, are built
//! with the feature `testing`, and in this crate's own tests.

pub mod http_client;
pub mod json_answer;
pub mod portal;
pub mod proxy_resolver;
pub mod proxy_setting;
pub mod system_proxy;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

/// `mutex`, locked; also after a holder of it panicked. What is done under a lock of this
/// crate is one reading or one change of a map, so the data is whole either way.
pub(crate) fn lock<T: ?Sized>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
