//! The rule of an app registration of the user's own in Microsoft Entra, as `Accounts.SignIn`
//! and `Account.SetAppRegistration` take it: its Application (client) ID and the Directory
//! (tenant) ID it signs in at, read and checked as a pair ([`check_app_registration`]), and how
//! a tenant is read ([`read_tenant`]); and of one in Google Cloud, as
//! `Accounts.SignInToService` and `Account.SetAppRegistrationWithSecret` take it: its client ID
//! and its secret ([`check_google_registration`]). The daemon refuses what breaks the rule, and
//! the window says so as it is typed: each in its own words, and the window when it chooses to.

/// What is wrong with an app registration as given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppRegistrationProblem {
    /// A client ID that is not a GUID in its canonical form,
    /// `00000000-0000-0000-0000-000000000000`, its hexadecimal digits in any case.
    ClientIdNotGuid,
    /// A tenant with a character other than an ASCII letter, a digit, `.` and `-`.
    TenantCharacter,
    /// A tenant other than `common`, with no client ID: KOneDrive's own app registration signs
    /// in at `common`.
    TenantWithoutClientId,
}

/// An app registration as given, read: the client ID trimmed, empty for KOneDrive's own app
/// registration, and the tenant as [`read_tenant`] reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppRegistrationArguments<'a> {
    pub client_id: &'a str,
    /// `None` for `common`.
    pub tenant: Option<&'a str>,
}

/// The tenant `text` names, trimmed: `None` for `common`, which the empty text and `common` in
/// any case are. No check: what `config.toml` keeps is read so too.
pub fn read_tenant(text: &str) -> Option<&str> {
    let text = text.trim();
    (!text.is_empty() && !text.eq_ignore_ascii_case("common")).then_some(text)
}

/// `client_id` and `tenant` read, when they are an app registration; otherwise every problem,
/// never none, in the order of [`AppRegistrationProblem`]. The client ID and the tenant are each
/// asked alone, so both can be wrong at once; a tenant without a client ID is asked only of a
/// pair that is right in each.
pub fn check_app_registration<'a>(client_id: &'a str, tenant: &'a str) -> Result<AppRegistrationArguments<'a>, Vec<AppRegistrationProblem>> {
    let client_id = client_id.trim();
    let tenant = read_tenant(tenant);
    let mut problems = Vec::new();
    if !client_id.is_empty() && !is_valid_client_id(client_id) {
        problems.push(AppRegistrationProblem::ClientIdNotGuid);
    }
    if tenant.is_some_and(|tenant| !tenant.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-')) {
        problems.push(AppRegistrationProblem::TenantCharacter);
    }
    if problems.is_empty() && client_id.is_empty() && tenant.is_some() {
        problems.push(AppRegistrationProblem::TenantWithoutClientId);
    }
    if problems.is_empty() {
        Ok(AppRegistrationArguments { client_id, tenant })
    } else {
        Err(problems)
    }
}

/// What every client ID of Google's ends in.
pub const GOOGLE_CLIENT_ID_END: &str = ".apps.googleusercontent.com";

/// What is wrong with an app registration of Google's as given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoogleRegistrationProblem {
    /// A client ID that does not end in [`GOOGLE_CLIENT_ID_END`] after a name of letters,
    /// digits, `-` and `.`.
    ClientIdNotGoogles,
    /// No client secret.
    NoClientSecret,
}

/// `client_id` and `client_secret`, each trimmed, when they are an app registration of
/// Google's; otherwise every problem, never none, in the order of [`GoogleRegistrationProblem`].
pub fn check_google_registration<'a>(client_id: &'a str, client_secret: &'a str) -> Result<(&'a str, &'a str), Vec<GoogleRegistrationProblem>> {
    let (client_id, client_secret) = (client_id.trim(), client_secret.trim());
    let mut problems = Vec::new();
    let name = client_id.strip_suffix(GOOGLE_CLIENT_ID_END).unwrap_or_default();
    if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.') {
        problems.push(GoogleRegistrationProblem::ClientIdNotGoogles);
    }
    if client_secret.is_empty() {
        problems.push(GoogleRegistrationProblem::NoClientSecret);
    }
    if problems.is_empty() {
        Ok((client_id, client_secret))
    } else {
        Err(problems)
    }
}

/// Whether `text` is a GUID in its canonical form, its hexadecimal digits in any case.
fn is_valid_client_id(text: &str) -> bool {
    let groups: Vec<&str> = text.split('-').collect();
    groups.len() == 5 && groups.iter().zip([8, 4, 4, 4, 12]).all(|(group, length)| group.len() == length && group.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests;
