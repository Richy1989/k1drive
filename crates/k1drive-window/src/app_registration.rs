//! An app registration of the user's own, as the window asks for one and shows it
//! ([`AppRegistration`]): in Microsoft Entra its Application (client) ID and its Directory
//! (tenant) ID, in Google's console (an OAuth client) its client ID and its client secret;
//! checked by the daemon's rule as they are typed ([`check`]), and the line Account Settings
//! shows ([`line()`]). Pure.

use k1drive_dbus::app_registration::{check_app_registration, check_google_registration, AppRegistrationProblem, GoogleRegistrationProblem};
use k1drive_text::CloudService;

/// The page that says how to make the app registration a Google Drive account signs in with.
pub const GOOGLE_APP_PAGE: &str = "https://github.com/kartas39/k1drive/blob/main/docs/google-app-registration.md";

/// An app registration: its client ID, empty for K1Drive's own; its tenant, empty for
/// `common` and for Google's; and its client secret, Google's alone. As an account has it
/// (`Account.ClientId`, `Account.Tenant`; the secret is never said, so empty), or as it is typed.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct AppRegistration {
    pub client_id: String,
    pub tenant: String,
    pub secret: String,
    /// The address of the person's own server, where an account signs in at one: Nextcloud's,
    /// which has no app registration.
    pub server: String,
}

/// Says whether there is a secret, never the secret: a value may reach a log or a test's output.
impl std::fmt::Debug for AppRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let secret = if self.secret.is_empty() { "" } else { "(hidden)" };
        f.debug_struct("AppRegistration").field("client_id", &self.client_id).field("tenant", &self.tenant).field("secret", &secret).field("server", &self.server).finish()
    }
}

impl AppRegistration {
    /// What is typed, trimmed, as it is asked for.
    pub fn trimmed(&self) -> Self {
        Self { client_id: self.client_id.trim().to_owned(), tenant: self.tenant.trim().to_owned(), secret: self.secret.trim().to_owned(), server: self.server.trim().to_owned() }
    }
}

/// Whether the app registration of an account of `service` has a client secret: signed in with
/// `SignInToService` and changed with `SetAppRegistrationWithSecret`.
pub fn has_secret(service: CloudService) -> bool {
    match service {
        CloudService::OneDrive | CloudService::Nextcloud => false,
        CloudService::GoogleDrive => true,
    }
}

/// What the dialog says of what is typed in it: why the client ID or the tenant cannot be one,
/// and whether Sign In… can be pressed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Check {
    pub client_id_problem: &'static str,
    pub tenant_problem: &'static str,
    pub server_problem: &'static str,
    pub ready: bool,
}

/// `typed` for adding an account of `service` (`has` is `None`), or for changing the
/// registration the account `has`, by the daemon's rule, in the window's words. A problem is said
/// only for what is typed: an add with nothing typed is not ready, and says nothing.
pub fn check(typed: &AppRegistration, has: Option<&AppRegistration>, service: CloudService) -> Check {
    if service.signs_in_with_password() {
        return check_server(&typed.server);
    }
    if has_secret(service) {
        return check_google(typed);
    }
    let (arguments, problems) = match check_app_registration(&typed.client_id, &typed.tenant) {
        Ok(arguments) => (Some(arguments), Vec::new()),
        Err(problems) => (None, problems),
    };
    let client_id_problem = if problems.contains(&AppRegistrationProblem::ClientIdNotGuid) {
        "An Application (client) ID looks like 00000000-0000-0000-0000-000000000000."
    } else {
        ""
    };
    let tenant_problem = if problems.contains(&AppRegistrationProblem::TenantCharacter) {
        "A Directory (tenant) ID is a GUID, a domain such as contoso.onmicrosoft.com, organizations or consumers."
    } else if has.is_some() && problems.contains(&AppRegistrationProblem::TenantWithoutClientId) {
        // Only a change can leave the client ID empty: K1Drive's own.
        "K1Drive's own app registration takes no Directory (tenant) ID."
    } else {
        ""
    };
    // The tenant is compared as the daemon keeps it: empty for `common`.
    let ready = arguments.is_some_and(|arguments| match has {
        None => !arguments.client_id.is_empty(),
        Some(has) => arguments.client_id != has.client_id || arguments.tenant.unwrap_or_default() != has.tenant,
    });
    Check { client_id_problem, tenant_problem, ready, ..Check::default() }
}

/// The address of a server as it is typed: what is plainly none is said here, and the daemon,
/// which asks the server, says the rest.
fn check_server(typed: &str) -> Check {
    let typed = typed.trim();
    let server_problem = if typed.starts_with("http://") {
        "The address must begin with https://, so that your password is sent encrypted."
    } else if typed.contains(char::is_whitespace) || typed.contains('@') {
        "This is not the address of a server. It looks like cloud.example.org."
    } else {
        ""
    };
    Check { server_problem, ready: server_problem.is_empty() && !typed.is_empty(), ..Check::default() }
}

/// `typed` for Google, by [`check_google_registration`]: a client ID of Google's and a secret.
/// A change signs in again with any such, the registration the account has too: so is a new
/// secret of the same client taken.
fn check_google(typed: &AppRegistration) -> Check {
    let problems = check_google_registration(&typed.client_id, &typed.secret).err().unwrap_or_default();
    let client_id_problem = if !typed.client_id.trim().is_empty() && problems.contains(&GoogleRegistrationProblem::ClientIdNotGoogles) {
        "A client ID of Google's ends in .apps.googleusercontent.com."
    } else {
        ""
    };
    Check { client_id_problem, tenant_problem: "", ready: problems.is_empty(), ..Check::default() }
}

/// What Account Settings says under App registration, for the registration an account of
/// `service` `has`; empty for a service that has none, whose accounts show no such row.
pub fn line(has: &AppRegistration, service: CloudService) -> String {
    if service.signs_in_with_password() {
        String::new()
    } else if has_secret(service) {
        format!("Your own: {}", has.client_id)
    } else if has.client_id.is_empty() {
        "K1Drive's own".to_owned()
    } else if has.tenant.is_empty() {
        format!("Your own: {}, tenant common (any organization and personal accounts)", has.client_id)
    } else {
        format!("Your own: {}, tenant {}", has.client_id, has.tenant)
    }
}

/// What the wait for a sign-in with an app registration of the user's own adds: what to do when
/// the company of `service` refuses it.
pub fn own_registration_hint(service: CloudService) -> String {
    let (company, section) = match service {
        CloudService::Nextcloud => return String::new(),
        CloudService::OneDrive => ("Microsoft", "Your own app registration"),
        CloudService::GoogleDrive => ("Google", "Google Drive"),
    };
    format!("If {company} shows an error instead of its sign-in, the app registration does not fit: see “{section}” in the user guide, then Cancel.")
}

#[cfg(test)]
mod tests;
