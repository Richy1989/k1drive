//! An app registration of the user's own in Microsoft Entra, as the window asks for one and
//! shows it ([`AppRegistration`]): its Application (client) ID and its Directory (tenant) ID
//! checked by the daemon's rule as they are typed ([`check`]), and the line Account Settings
//! shows ([`line()`]). Pure.

use konedrive_dbus::app_registration::{check_app_registration, AppRegistrationProblem};

/// An app registration: its client ID, empty for KOneDrive's own; and its tenant, empty for
/// `common`. As an account has it (`Account.ClientId`, `Account.Tenant`), or as it is typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppRegistration {
    pub client_id: String,
    pub tenant: String,
}

/// What the dialog says of what is typed in it: why the client ID or the tenant cannot be one,
/// and whether Sign In… can be pressed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Check {
    pub client_id_problem: &'static str,
    pub tenant_problem: &'static str,
    pub ready: bool,
}

/// `typed` for adding an account (`has` is `None`), or for changing the registration the account
/// `has`, by the daemon's rule ([`check_app_registration`]), in the window's words. A problem is
/// said only for what is typed: an add with nothing typed is not ready, and says nothing.
pub fn check(typed: &AppRegistration, has: Option<&AppRegistration>) -> Check {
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
        // Only a change can leave the client ID empty: KOneDrive's own.
        "KOneDrive's own app registration takes no Directory (tenant) ID."
    } else {
        ""
    };
    // The tenant is compared as the daemon keeps it: empty for `common`.
    let ready = arguments.is_some_and(|arguments| match has {
        None => !arguments.client_id.is_empty(),
        Some(has) => arguments.client_id != has.client_id || arguments.tenant.unwrap_or_default() != has.tenant,
    });
    Check { client_id_problem, tenant_problem, ready }
}

/// What Account Settings says under App registration, for the registration an account `has`.
pub fn line(has: &AppRegistration) -> String {
    if has.client_id.is_empty() {
        "KOneDrive's own".to_owned()
    } else if has.tenant.is_empty() {
        format!("Your own: {}, tenant common (any organization and personal accounts)", has.client_id)
    } else {
        format!("Your own: {}, tenant {}", has.client_id, has.tenant)
    }
}

/// What the wait for a sign-in with an app registration of the user's own adds: what to do when
/// Microsoft refuses it.
pub const OWN_REGISTRATION_HINT: &str = "If Microsoft shows an error instead of its sign-in, the app registration does not fit: see \
                                         “Your own app registration” in the user guide, then Cancel.";

#[cfg(test)]
mod tests;
