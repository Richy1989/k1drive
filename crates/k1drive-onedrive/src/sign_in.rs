//! Microsoft's sign-in values (`docs/design/cloud-services.md` §3.3): where an app
//! registration signs in ([`Endpoints`]), what each access mode asks for and what a granted
//! scope says ([`ACCESS_SCOPES`]), and the host the redirect names ([`REDIRECT_HOST`]). The
//! sign-in itself is `k1drive-oauth`'s.
//!
//! **Tested without the rest:** the authority of each kind of tenant, the scope of each mode,
//! the reading of a granted scope, and the token requests going to the tenant's endpoint.
// test: each_tenant_has_its_own_authority
// test: each_mode_asks_for_its_own_scope
// test: granted_scopes_are_read_by_permission
// test: the_consent_to_reach_all_files_is_read_from_every_wider_permission_of_the_mode
// test: token_requests_go_to_the_tenants_endpoint

use k1drive_oauth::access_scopes::{AccessScopes, AllFilesScopes};
use k1drive_oauth::oauth_client::{AuthorizationParameters, OAuthEndpoints};
use url::Url;

/// The host the redirect of a sign-in names, on the loopback listener's port: what a person's
/// own app registration lists ([app-registration.md](../../../docs/app-registration.md)).
/// Entra matches the host, so it never changes.
pub const REDIRECT_HOST: &str = "http://localhost";

/// Microsoft's scopes and its reading of a granted one, as the token manager and the sign-in
/// take them.
pub static ACCESS_SCOPES: AccessScopes = AccessScopes {
    read_only: SCOPES,
    read_write: READ_WRITE_SCOPES,
    grants_writes,
    is_read_only,
    all_files: Some(AllFilesScopes { read_only: ALL_FILES_SCOPES, read_write: ALL_FILES_READ_WRITE_SCOPES, is_granted: is_all_files_granted }),
};

/// Microsoft's own parameters of its authorization address: the code comes back in the query
/// (`response_mode=query`); a sign-in that is not pinned offers the account picker
/// (`prompt=select_account`), a pinned one asks for the account's password again
/// (`prompt=login`).
pub const AUTHORIZATION_PARAMETERS: AuthorizationParameters =
    AuthorizationParameters { every: &[("response_mode", "query")], picker: &[("prompt", "select_account")], pinned: &[("prompt", "login")] };

/// What a read-only account asks for: reading its files, its profile, and a refresh token.
pub const SCOPES: &str = "Files.Read User.Read offline_access";

/// What a read-write account asks for: changing its files too (`docs/design/accounts.md` §10).
pub const READ_WRITE_SCOPES: &str = "Files.ReadWrite User.Read offline_access";

/// A scope of the consent to reach all files (`docs/design/account-drives.md` §4): `$files`, the
/// mode's `Files` permission with `.All`, beside the wider permissions every mode asks with it,
/// then what every scope asks. A wider permission for both modes (`Sites.Read.All`) is added
/// here, in this one line; a grant of before lacks it, and so reads as without the consent.
macro_rules! all_files_scope {
    ($files:literal) => {
        concat!($files, " User.Read offline_access")
    };
}

/// What a read-only account with the consent to reach all files asks for: every file the
/// person can open, folders shared with them and their organization's libraries.
pub const ALL_FILES_SCOPES: &str = all_files_scope!("Files.Read.All");

/// What a read-write account with the consent to reach all files asks for.
pub const ALL_FILES_READ_WRITE_SCOPES: &str = all_files_scope!("Files.ReadWrite.All");

/// Whether a token valid for `scope` has the consent to reach all files for the mode
/// `read_write` says: it names every permission ending in `.All` of that mode's scope, each
/// itself, in any case, with or without the resource. Itself, not a wider one: every refresh asks
/// for it once given, and a permission never consented, `Files.Read.All` where only
/// `Files.ReadWrite.All` was, may be refused, which signs the account out. So a read-only account
/// granted `Files.ReadWrite.All` alone has not given it, nor a read-write one granted
/// `Files.Read.All` alone.
pub fn is_all_files_granted(scope: &str, read_write: bool) -> bool {
    let asked = if read_write { ALL_FILES_READ_WRITE_SCOPES } else { ALL_FILES_SCOPES };
    let mut wider = asked.split_whitespace().filter(|permission| permission.ends_with(".All"));
    wider.all(|wanted| permissions(scope).any(|p| p.eq_ignore_ascii_case(wanted)))
}

/// The scope an account signs in and refreshes with: `read_write` says whether its mode is
/// read-write. A read-only account keeps asking for `Files.Read` at every refresh, so its access
/// tokens cannot write even when its grant is wider (`docs/design/writes.md` §2.1): Microsoft
/// allows a refresh to ask for "equivalent to or a subset of" what was granted, and so keeps
/// enforcing that nothing is written.
pub fn scopes_for(read_write: bool) -> &'static str {
    if read_write {
        READ_WRITE_SCOPES
    } else {
        SCOPES
    }
}

/// The permissions a token response's `scope` names, without the resource: Microsoft may
/// spell one `Files.Read` or `https://graph.microsoft.com/Files.Read`.
fn permissions(scope: &str) -> impl Iterator<Item = &str> {
    scope.split_whitespace().map(|one| one.rsplit('/').next().unwrap_or(one))
}

/// Whether a token valid for `scope` may change files: it carries `Files.ReadWrite` (or
/// `Files.ReadWrite.All`), in any case.
pub fn grants_writes(scope: &str) -> bool {
    permissions(scope).any(|p| p.eq_ignore_ascii_case("Files.ReadWrite") || p.eq_ignore_ascii_case("Files.ReadWrite.All"))
}

/// Whether a token valid for `scope` can change nothing: none of its permissions writes,
/// manages or fully controls anything. Wider than [`grants_writes`] on purpose — the read-only
/// token `TokenExport.ReadOnly` hands out must not carry `Sites.ReadWrite.All` either.
pub fn is_read_only(scope: &str) -> bool {
    !permissions(scope).any(|p| {
        let p = p.to_ascii_lowercase();
        p.contains("write") || p.contains("manage") || p.contains("fullcontrol")
    })
}

/// Base URLs, both ending in `/`. Tests point them at a mock server.
#[derive(Debug, Clone)]
pub struct Endpoints {
    /// `https://login.microsoftonline.com/`: the base of Microsoft's sign-in addresses, each
    /// under a tenant ([`authority`](Self::authority)).
    pub login: Url,
    /// `https://graph.microsoft.com/v1.0/`
    pub graph: Url,
}

impl Endpoints {
    pub fn microsoft() -> Self {
        Self {
            login: Url::parse("https://login.microsoftonline.com/").unwrap(),
            graph: Url::parse("https://graph.microsoft.com/v1.0/").unwrap(),
        }
    }

    /// `<login>/<tenant>/oauth2/v2.0/`, where an app registration signs in: `tenant` is
    /// `common`, `organizations`, `consumers`, a tenant ID or a domain. It is pushed as one
    /// encoded path segment, so whatever it holds cannot change the rest of the address;
    /// Microsoft refuses a tenant it does not know.
    pub fn authority(&self, tenant: &str) -> Url {
        let mut url = self.login.clone();
        url.path_segments_mut()
            .expect("an http address has a path")
            .pop_if_empty()
            .push(tenant)
            .extend(["oauth2", "v2.0", ""]);
        url
    }

    /// The sign-in's endpoints under `tenant`'s [`authority`](Self::authority): `authorize`,
    /// `token` and `devicecode`.
    pub fn oauth_endpoints(&self, tenant: &str) -> OAuthEndpoints {
        let authority = self.authority(tenant);
        let under = |endpoint: &str| authority.join(endpoint).expect("an endpoint's name is a relative address");
        OAuthEndpoints {
            issuer: "Microsoft",
            authorization: under("authorize"),
            token: under("token"),
            device_authorization: Some(under("devicecode")),
            parameters: AUTHORIZATION_PARAMETERS,
            refresh_names_scope: true,
        }
    }
}

#[cfg(test)]
mod tests;
