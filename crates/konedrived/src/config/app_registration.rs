//! The app registration in Microsoft Entra an account signs in with ([`AppRegistration`]), and
//! the tenant of its sign-in address ([`Tenant`]): what `config.toml` keeps for each account,
//! built over the rule of what `Accounts.SignIn` and `Account.SetAppRegistration` take
//! ([`konedrive_dbus::app_registration`]), and the words `InvalidArgs` says it in.

use konedrive_dbus::app_registration::{check_app_registration, read_tenant, AppRegistrationProblem};

/// konedrive's own app registration in Microsoft Entra (personal accounts and work or school
/// accounts, the loopback redirect), at `common`. A public client's ID is not a secret: it is
/// sent in every sign-in URL. An account added with an app registration of its own keeps that
/// one in `config.toml` instead.
pub const DEFAULT_CLIENT_ID: &str = "384b100c-c384-4a68-99b2-17a596bb66b9";

/// Whether `client_id`, trimmed, is [`DEFAULT_CLIENT_ID`] in any case: at `common` it is
/// konedrive's own registration, written out.
fn is_konedrives(client_id: &str) -> bool {
    client_id.eq_ignore_ascii_case(DEFAULT_CLIENT_ID)
}

/// What a client ID that is not a GUID is refused with.
pub const INVALID_CLIENT_ID: &str = "invalid client ID: expected a GUID like 00000000-0000-0000-0000-000000000000";

/// What a tenant that cannot be one is refused with.
pub const INVALID_TENANT: &str =
    "invalid tenant: expected a Directory (tenant) ID, a domain such as contoso.onmicrosoft.com, organizations or consumers";

/// What a tenant with no client ID is refused with.
pub const TENANT_WITHOUT_CLIENT_ID: &str = "a tenant needs a client ID: KOneDrive's own app registration signs in at common";

/// What `problem` is refused with.
fn describe_app_registration_problem(problem: AppRegistrationProblem) -> &'static str {
    match problem {
        AppRegistrationProblem::ClientIdNotGuid => INVALID_CLIENT_ID,
        AppRegistrationProblem::TenantCharacter => INVALID_TENANT,
        AppRegistrationProblem::TenantWithoutClientId => TENANT_WITHOUT_CLIENT_ID,
    }
}

/// The directory in the sign-in address (`https://login.microsoftonline.com/<tenant>/…`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Tenant {
    /// `common`: work or school accounts and personal accounts. Empty, or `common` in any
    /// case; `config.toml` keeps it as no key.
    #[default]
    Common,
    /// A tenant ID, one of its domains, `organizations` or `consumers`, as typed, trimmed.
    Named(String),
}

/// [`Tenant::Common`], for [`AppRegistration::tenant`] of konedrive's own registration.
static COMMON: Tenant = Tenant::Common;

impl Tenant {
    /// A tenant as `config.toml` keeps it, with no check ([`read_tenant`]): Microsoft refuses
    /// one it does not know, and the address takes it as one path segment whatever it holds.
    pub fn read(text: &str) -> Self {
        Self::of_name(read_tenant(text))
    }

    /// The tenant of a name as [`read_tenant`] reads it: `None` is `common`.
    fn of_name(name: Option<&str>) -> Self {
        name.map_or(Self::Common, |name| Self::Named(name.to_owned()))
    }

    /// The path segment of the sign-in address.
    pub fn as_segment(&self) -> &str {
        match self {
            Self::Common => "common",
            Self::Named(name) => name,
        }
    }

    /// As `config.toml` keeps it and `Account.Tenant` says it: empty for `common`.
    pub fn as_stored(&self) -> &str {
        match self {
            Self::Common => "",
            Self::Named(name) => name,
        }
    }
}

/// The app registration an account signs in with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum AppRegistration {
    /// konedrive's own: [`DEFAULT_CLIENT_ID`] at `common`.
    #[default]
    KOneDrive,
    /// One the user made, or their organization: its Application (client) ID, and the tenant
    /// it signs in at.
    Own { client_id: String, tenant: Tenant },
}

impl AppRegistration {
    /// An account's `client_id` and `tenant` as `config.toml` has them, with no check: no
    /// client ID is konedrive's own registration, and a tenant counts only beside one.
    /// [`DEFAULT_CLIENT_ID`] at `common` is konedrive's own too; at another tenant it is a
    /// registration of the user's choice.
    pub fn read(client_id: &str, tenant: &str) -> Self {
        let client_id = client_id.trim();
        let tenant = Tenant::read(tenant);
        if client_id.is_empty() || (is_konedrives(client_id) && tenant == Tenant::Common) {
            Self::KOneDrive
        } else {
            Self::Own { client_id: client_id.to_owned(), tenant }
        }
    }

    /// The arguments of `Accounts.SignIn` and `Account.SetAppRegistration`, by the rule of
    /// [`check_app_registration`]: two empty strings are konedrive's own registration, and so
    /// is [`DEFAULT_CLIENT_ID`] at `common`. `Err` is the sentence `InvalidArgs` says, of the
    /// first problem.
    pub fn parse(client_id: &str, tenant: &str) -> Result<Self, &'static str> {
        let arguments = check_app_registration(client_id, tenant).map_err(|problems| describe_app_registration_problem(problems[0]))?;
        match (arguments.client_id, Tenant::of_name(arguments.tenant)) {
            // The rule takes no tenant without a client ID.
            ("", _) => Ok(Self::KOneDrive),
            (client_id, Tenant::Common) if is_konedrives(client_id) => Ok(Self::KOneDrive),
            (client_id, tenant) => Ok(Self::Own { client_id: client_id.to_owned(), tenant }),
        }
    }

    /// The client ID a sign-in uses.
    pub fn client_id(&self) -> &str {
        match self {
            Self::KOneDrive => DEFAULT_CLIENT_ID,
            Self::Own { client_id, .. } => client_id,
        }
    }

    /// The tenant a sign-in uses.
    pub fn tenant(&self) -> &Tenant {
        match self {
            Self::KOneDrive => &COMMON,
            Self::Own { tenant, .. } => tenant,
        }
    }

    /// As `config.toml` keeps it and `Account.ClientId` says it: the account's own client ID,
    /// empty for konedrive's registration.
    pub fn own_client_id(&self) -> &str {
        match self {
            Self::KOneDrive => "",
            Self::Own { client_id, .. } => client_id,
        }
    }
}

#[cfg(test)]
mod tests;
