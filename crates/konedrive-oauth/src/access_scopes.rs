//! What a service's sign-in asks for in each access mode, and how it reads what a token was
//! granted ([`AccessScopes`]): the service's values, which the token manager and the sign-in
//! are given.
//!
//! **Tested without the rest:** nothing to test here: a service's values, which its own tests
//! read (`konedrive-onedrive`'s `sign_in` for Microsoft's).

/// A service's scopes and its reading of a granted scope. A read-only account asks for
/// `read_only` at every refresh, so that its tokens cannot write whatever its grant is
/// (`docs/design/writes.md` §2.1).
#[derive(Debug)]
pub struct AccessScopes {
    /// What a read-only account asks for.
    pub read_only: &'static str,
    /// What a read-write account asks for.
    pub read_write: &'static str,
    /// Whether a token valid for a scope may change files.
    pub grants_writes: fn(&str) -> bool,
    /// Whether a token valid for a scope can change nothing at all.
    pub is_read_only: fn(&str) -> bool,
}

impl AccessScopes {
    /// The scope an account signs in and refreshes with: `read_write` says whether its mode
    /// is read-write.
    pub fn for_mode(&self, read_write: bool) -> &'static str {
        if read_write {
            self.read_write
        } else {
            self.read_only
        }
    }
}
