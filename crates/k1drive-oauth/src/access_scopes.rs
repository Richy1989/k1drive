//! What a service's sign-in asks for in each access mode, and how it reads what a token was
//! granted ([`AccessScopes`]): the service's values, which the token manager and the sign-in
//! are given.
//!
//! **Tested without the rest:** the scope of each mode and grant, over a service of each kind;
//! the values themselves are the service's, which its own tests read (`k1drive-onedrive`'s
//! `sign_in` for Microsoft's).
// test: a_refresh_asks_the_all_files_scope_only_where_the_grant_has_it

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
    /// What each mode asks for with the consent to reach all files the person can open
    /// (`docs/design/account-drives.md` §4.2); `None` for a service whose scopes reach them
    /// already.
    pub all_files: Option<AllFilesScopes>,
}

/// The scopes of the consent to reach all files, by mode, and the reading of a granted scope
/// for it (`docs/design/account-drives.md` §4.2).
#[derive(Debug)]
pub struct AllFilesScopes {
    /// What a read-only account with the consent asks for.
    pub read_only: &'static str,
    /// What a read-write account with the consent asks for.
    pub read_write: &'static str,
    /// Whether a token valid for a scope (the first argument) has the consent for the mode the
    /// second says (`true`: read-write).
    pub is_granted: fn(&str, bool) -> bool,
}

impl AllFilesScopes {
    /// What an account with the consent asks for in its mode: `read_write` says whether it is
    /// read-write.
    pub fn for_mode(&self, read_write: bool) -> &'static str {
        if read_write {
            self.read_write
        } else {
            self.read_only
        }
    }
}

impl AccessScopes {
    /// The scope an account signs in with: `read_write` says whether its mode is read-write.
    pub fn for_mode(&self, read_write: bool) -> &'static str {
        if read_write {
            self.read_write
        } else {
            self.read_only
        }
    }

    /// The scope an account refreshes with: its mode's, or its mode's with the consent to
    /// reach all files where `is_all_files_granted` says its grant has that consent.
    pub fn for_grant(&self, read_write: bool, is_all_files_granted: bool) -> &'static str {
        match &self.all_files {
            Some(all_files) if is_all_files_granted => all_files.for_mode(read_write),
            _ => self.for_mode(read_write),
        }
    }
}

#[cfg(test)]
mod tests;
