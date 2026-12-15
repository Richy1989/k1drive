//! Why a service refuses a name ([`NameRefusal`]), found before a request is spent on it
//! (`docs/design/writes.md` §3).
//!
//! **State owned:** none.
//!
//! **Tested without the rest:** nothing to test: no function decides here.

/// Why the service would refuse a name. The service decides in the end: what its
/// implementation does not know is refused by the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameRefusal {
    /// A character the service does not take.
    Characters,
    /// A leading or trailing space.
    Spaces,
    /// A name the service keeps for itself.
    Reserved,
    /// Linux allows it; the service's requests cannot carry it.
    NotUtf8,
}
