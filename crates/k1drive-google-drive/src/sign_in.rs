//! Google's sign-in values (`docs/design/google-drive.md` §4): where an app registration signs
//! in ([`Endpoints`]), what each access mode asks for and what a granted scope says
//! ([`ACCESS_SCOPES`]), the host the redirect names ([`REDIRECT_HOST`]) and the parameters of
//! the authorization address ([`AUTHORIZATION_PARAMETERS`]). The sign-in itself is
//! `k1drive-oauth`'s; Google takes only the person's own app registration, with its client
//! secret, and offers no device code for the drive's scopes.
//!
//! **Tested without the rest:** the scope of each mode, the reading of a granted scope, and the
//! addresses a sign-in goes to.
// test: each_mode_asks_for_its_own_scope
// test: granted_scopes_are_read_by_their_whole_name
// test: a_sign_in_goes_to_googles_addresses_with_no_device_code

use k1drive_oauth::access_scopes::AccessScopes;
use k1drive_oauth::oauth_client::{AuthorizationParameters, OAuthEndpoints};
use url::Url;

/// The host the redirect of a sign-in names, on the loopback listener's port: the form Google
/// recommends for desktop apps on Linux.
pub const REDIRECT_HOST: &str = "http://127.0.0.1";

/// Google's scopes and its reading of a granted one, as the token manager and the sign-in
/// take them. No consent of its own reaches all files: Drive's scopes reach every file the
/// person can open already.
pub static ACCESS_SCOPES: AccessScopes = AccessScopes { read_only: READ_ONLY_SCOPE, read_write: READ_WRITE_SCOPE, grants_writes, is_read_only, all_files: None };

/// What a read-only account asks for: every file of the drive, read.
pub const READ_ONLY_SCOPE: &str = "https://www.googleapis.com/auth/drive.readonly";

/// What a read-write account asks for: every file of the drive, read and changed.
pub const READ_WRITE_SCOPE: &str = "https://www.googleapis.com/auth/drive";

/// Google's own parameters of its authorization address: a sign-in that is not pinned offers
/// the account picker (`prompt=select_account`); a pinned one has the account's name filled in
/// (`login_hint`, which `k1drive-oauth` adds), and nothing more. Google's page for desktop
/// apps says "refresh tokens are always returned for installed applications".
pub const AUTHORIZATION_PARAMETERS: AuthorizationParameters = AuthorizationParameters { every: &[], picker: &[("prompt", "select_account")], pinned: &[] };

/// Whether a token valid for `scope` may change files: it holds the whole drive's scope.
pub fn grants_writes(scope: &str) -> bool {
    scope.split_whitespace().any(|one| one == READ_WRITE_SCOPE)
}

/// Whether a token valid for `scope` can change nothing: every scope it holds is a read-only
/// one (`….readonly`), or an identity's (`openid`, `email`, `profile` and their addresses).
pub fn is_read_only(scope: &str) -> bool {
    scope.split_whitespace().all(|one| {
        one.ends_with(".readonly") || matches!(one, "openid" | "email" | "profile") || one.ends_with("/auth/userinfo.email") || one.ends_with("/auth/userinfo.profile")
    })
}

/// Base addresses, each ending in `/` but the two sign-in addresses. Tests point them at a
/// mock server.
#[derive(Debug, Clone)]
pub struct Endpoints {
    /// `https://accounts.google.com/o/oauth2/v2/auth`: the authorization address.
    pub authorization: Url,
    /// `https://oauth2.googleapis.com/token`: the token endpoint.
    pub token: Url,
    /// `https://www.googleapis.com/`: the base of the Drive API (`drive/v3/…`) and of its
    /// uploads (`upload/drive/v3/…`).
    pub api: Url,
}

impl Endpoints {
    pub fn google() -> Self {
        Self {
            authorization: Url::parse("https://accounts.google.com/o/oauth2/v2/auth").unwrap(),
            token: Url::parse("https://oauth2.googleapis.com/token").unwrap(),
            api: Url::parse("https://www.googleapis.com/").unwrap(),
        }
    }

    /// The sign-in's endpoints: no device code is offered, and a refresh names no scope:
    /// Google refuses one narrower than the grant (`invalid_scope`, measured), so a token
    /// granted `drive` stays one after a switch to read-only (limitations log F311).
    pub fn oauth_endpoints(&self) -> OAuthEndpoints {
        OAuthEndpoints {
            issuer: "Google",
            authorization: self.authorization.clone(),
            token: self.token.clone(),
            device_authorization: None,
            parameters: AUTHORIZATION_PARAMETERS,
            refresh_names_scope: false,
        }
    }
}

#[cfg(test)]
mod tests;
