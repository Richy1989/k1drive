use std::sync::Arc;

use tokio::task::JoinHandle;
use zbus::zvariant::ObjectPath;
use zbus::{interface, Connection};

use crate::account::{AccountService, UserCode};
use crate::account::state::AccountSnapshot;
use crate::dbus::fault::Result;
use crate::dbus::properties::{emit, find_changed};
#[cfg(feature = "dev-tools")]
use crate::dbus::token_export::TokenExport;

/// A sign-in with a device code as the bus answers it: the code, where to enter it and how many
/// seconds it works for; empty strings and 0 when no sign-in was started.
fn told(code: Option<UserCode>) -> (String, String, u32) {
    code.map_or_else(Default::default, |code| (code.code, code.verification_uri, code.expires_in))
}

pub(crate) struct Account {
    service: Arc<AccountService>,
}

impl Account {
    /// `Account` of `service`'s account, to be put on the bus ([`export`]).
    pub(crate) fn new(service: Arc<AccountService>) -> Self {
        Self { service }
    }
}

#[interface(name = "io.github.kartas39.K1Drive.Account")]
impl Account {
    async fn begin_sign_in(&self) -> Result<String> {
        Ok(self.service.begin_sign_in().await?)
    }

    /// `BeginSignIn` with a device code: the code to enter, where, and how many seconds it
    /// works for.
    #[zbus(out_args("user_code", "verification_uri", "expires_in"))]
    async fn begin_sign_in_with_device_code(&self) -> Result<(String, String, u32)> {
        Ok(told(Some(self.service.begin_sign_in_with_device_code().await?)))
    }

    async fn cancel_sign_in(&self) {
        self.service.cancel_sign_in().await;
    }

    async fn sign_out(&self) -> Result<()> {
        Ok(self.service.sign_out().await?)
    }

    async fn refresh_info(&self) {
        let service = Arc::clone(&self.service);
        crate::task_start::task(async move { service.refresh_account_info().await });
    }

    /// The rules of a label (`config::check_label`); `InvalidArgs` otherwise.
    async fn set_label(&self, label: &str) -> Result<()> {
        Ok(self.service.set_label(label)?)
    }

    /// Switches the account's mode (`docs/design/accounts.md` §10); the URL of the sign-in the switch
    /// needs, empty when it needs none.
    #[zbus(out_args("sign_in_url"))]
    async fn set_mode(&self, mode: &str, force: bool) -> Result<String> {
        Ok(self.service.set_mode(mode, force).await?)
    }

    /// Changes the account's app registration (`docs/design/accounts.md` §8.1): the URL of the
    /// sign-in with it, empty for the registration the account has already.
    #[zbus(out_args("sign_in_url"))]
    async fn set_app_registration(&self, client_id: &str, tenant: &str) -> Result<String> {
        Ok(self.service.set_app_registration(client_id, tenant).await?)
    }

    /// Changes the app registration of an account whose service's registration has a secret,
    /// a Google Drive account's: as `SetAppRegistration`, with `client_secret` for `tenant`.
    #[zbus(out_args("sign_in_url"))]
    async fn set_app_registration_with_secret(&self, client_id: &str, client_secret: &str) -> Result<String> {
        Ok(self.service.set_app_registration_with_secret(client_id, client_secret).await?)
    }

    /// `SetMode`, whose sign-in is with a device code: as `BeginSignInWithDeviceCode`
    /// answers, all empty and 0 when the switch needs no sign-in.
    #[zbus(out_args("user_code", "verification_uri", "expires_in"))]
    async fn set_mode_with_device_code(&self, mode: &str, force: bool) -> Result<(String, String, u32)> {
        Ok(told(self.service.set_mode_with_device_code(mode, force).await?))
    }

    /// `SetAppRegistration`, whose sign-in is with a device code: as
    /// `BeginSignInWithDeviceCode` answers, all empty and 0 for the registration the account
    /// has already.
    #[zbus(out_args("user_code", "verification_uri", "expires_in"))]
    async fn set_app_registration_with_device_code(&self, client_id: &str, tenant: &str) -> Result<(String, String, u32)> {
        Ok(told(self.service.set_app_registration_with_device_code(client_id, tenant).await?))
    }

    /// Begins the consent to reach all files (`docs/design/account-drives.md` §4.4): the URL of
    /// its sign-in, empty where none is needed.
    #[zbus(out_args("sign_in_url"))]
    async fn begin_all_files_consent(&self) -> Result<String> {
        Ok(self.service.begin_all_files_consent().await?)
    }

    /// `BeginAllFilesConsent`, whose sign-in is with a device code: as
    /// `BeginSignInWithDeviceCode` answers, all empty and 0 where none is needed.
    #[zbus(out_args("user_code", "verification_uri", "expires_in"))]
    async fn begin_all_files_consent_with_device_code(&self) -> Result<(String, String, u32)> {
        Ok(told(self.service.begin_all_files_consent_with_device_code().await?))
    }

    #[zbus(property)]
    async fn id(&self) -> String {
        self.service.id().to_string()
    }

    #[zbus(property)]
    async fn label(&self) -> String {
        LABEL.read_from(&self.service.state().get())
    }

    /// The cloud drive service of the account: `onedrive` or `google-drive`. It never changes.
    #[zbus(property)]
    async fn service(&self) -> String {
        self.service.service().as_str().to_owned()
    }

    /// The client ID of the account's own app registration; empty for k1drive's.
    #[zbus(property)]
    async fn client_id(&self) -> String {
        CLIENT_ID.read_from(&self.service.state().get())
    }

    /// The tenant its own app registration signs in at, as stored; empty for `common`.
    #[zbus(property)]
    async fn tenant(&self) -> String {
        TENANT.read_from(&self.service.state().get())
    }

    /// How many changes of the app registration went through since the daemon started: a
    /// client that asked for one tells by its rise that it went through.
    #[zbus(property)]
    async fn app_registration_changes(&self) -> u64 {
        APP_REGISTRATION_CHANGES.read_from(&self.service.state().get())
    }

    /// The mode the account runs in (`docs/design/accounts.md` §10), not only the one `config.toml` asks
    /// for: `LastError` says why the two differ.
    #[zbus(property)]
    async fn mode(&self) -> String {
        MODE.read_from(&self.service.state().get())
    }

    #[zbus(property)]
    async fn state(&self) -> String {
        STATE.read_from(&self.service.state().get())
    }

    #[zbus(property)]
    async fn last_error(&self) -> String {
        LAST_ERROR.read_from(&self.service.state().get())
    }

    /// The user asked for read-only while changes were unsent: the account is read-write
    /// still, sends them, and switches by itself when none is left.
    #[zbus(property)]
    async fn read_only_wanted(&self) -> bool {
        READ_ONLY_WANTED.read_from(&self.service.state().get())
    }

    /// While `ReadOnlyWanted`: how many changes are still to send before the switch. 0 otherwise.
    #[zbus(property)]
    async fn unsent_before_read_only(&self) -> u64 {
        UNSENT_BEFORE_READ_ONLY.read_from(&self.service.state().get())
    }

    /// Where the consent to reach all files stands: `not-needed`, `not-given`, `given`, empty
    /// while not known.
    #[zbus(property)]
    async fn all_files_consent(&self) -> String {
        ALL_FILES_CONSENT.read_from(&self.service.state().get())
    }

    #[zbus(property)]
    async fn display_name(&self) -> String {
        DISPLAY_NAME.read_from(&self.service.state().get())
    }

    #[zbus(property)]
    async fn email(&self) -> String {
        EMAIL.read_from(&self.service.state().get())
    }

    #[zbus(property)]
    async fn quota_used(&self) -> u64 {
        QUOTA_USED.read_from(&self.service.state().get())
    }

    #[zbus(property)]
    async fn quota_total(&self) -> u64 {
        QUOTA_TOTAL.read_from(&self.service.state().get())
    }

    /// Graph's `quota.remaining` as last read, less what went up since (`crate::account::quota`).
    #[zbus(property)]
    async fn quota_remaining(&self) -> u64 {
        QUOTA_REMAINING.read_from(&self.service.state().get())
    }

    /// Graph's `quota.state` as last read: `normal`, `nearing`, `critical`, `exceeded`.
    #[zbus(property)]
    async fn quota_state(&self) -> String {
        QUOTA_STATE.read_from(&self.service.state().get())
    }

    /// What the recycle bin takes of `QuotaUsed`, as last read.
    #[zbus(property)]
    async fn quota_in_recycle_bin(&self) -> u64 {
        QUOTA_IN_RECYCLE_BIN.read_from(&self.service.state().get())
    }

    /// What the account's other services take of `QuotaUsed`, as last read.
    #[zbus(property)]
    async fn quota_in_other_services(&self) -> u64 {
        QUOTA_IN_OTHER_SERVICES.read_from(&self.service.state().get())
    }
}

/// Serves one account's `Account` (and, in a development build, `TokenExport`) at `path`, and turns its state changes into
/// `PropertiesChanged`; the task that sends them, to stop when the account goes.
///
/// At startup this runs before the bus name is claimed (`crate::daemon::startup::serve`), and
/// after the session was restored from the secret store: a D-Bus-activated client's first call is
/// never answered from stale, pre-restore state.
pub(crate) async fn export(connection: &Connection, path: &ObjectPath<'_>, service: Arc<AccountService>) -> zbus::Result<JoinHandle<()>> {
    // Captured before the interface is on the bus (not inside the task): otherwise a state
    // change landing in between would be absorbed into this baseline instead of being
    // emitted as a PropertiesChanged signal.
    let mut changes = service.state().subscribe();
    let mut previous = changes.borrow_and_update().clone();
    let server = connection.object_server();
    server.at(path, Account::new(Arc::clone(&service))).await?;
    #[cfg(feature = "dev-tools")]
    server.at(path, TokenExport { service: Arc::clone(&service) }).await?;
    let iface = server.interface::<_, Account>(path).await?;
    // One `PropertiesChanged` for one change of the state, carrying every property it
    // changed: a client never reads `signed-out` with the name of the account that signed out.
    Ok(crate::task_start::task(async move {
        while changes.changed().await.is_ok() {
            let current = changes.borrow_and_update().clone();
            let changed = find_changed(PROPERTIES, &previous, &current);
            if let Err(e) = emit(iface.signal_emitter(), changed).await {
                tracing::warn!("cannot emit PropertiesChanged: {e}");
            }
            previous = current;
        }
    }))
}

/// Takes one account's `Account` and `TokenExport` off the bus (`Accounts.Remove`).
pub(crate) async fn unexport(connection: &Connection, path: &ObjectPath<'_>, partly: bool) -> zbus::Result<()> {
    use crate::dbus::export::{all_taken_off, take_off};
    all_taken_off([
        #[cfg(feature = "dev-tools")]
        take_off::<TokenExport>(connection, path, partly).await,
        take_off::<Account>(connection, path, partly).await,
    ])
}

const ACCOUNT: &str = k1drive_dbus::ACCOUNT_INTERFACE_NAME;

crate::dbus::properties::properties! {
    /// What `Account` emits of the account's state, read as its getters read it: every
    /// property but `Id` and `Service`, which never change. All one change of the state changed goes out
    /// in one `PropertiesChanged` (`export`).
    PROPERTIES<AccountSnapshot>:
    LABEL: String = ACCOUNT, "Label", |s| s.label.clone();
    CLIENT_ID: String = ACCOUNT, "ClientId", |s| s.registration.own_client_id().to_owned();
    TENANT: String = ACCOUNT, "Tenant", |s| s.registration.tenant().as_stored().to_owned();
    APP_REGISTRATION_CHANGES: u64 = ACCOUNT, "AppRegistrationChanges", |s| s.registration_changes;
    /// `read-only` or `read-write`, as the account runs now (`AccountService::recompute_mode`).
    MODE: String = ACCOUNT, "Mode", |s| s.mode.as_str().to_owned();
    STATE: String = ACCOUNT, "State", |s| s.state.as_str().to_owned();
    LAST_ERROR: String = ACCOUNT, "LastError", |s| s.published_error();
    /// A wish for read-only waits for what is unsent (`SetMode`).
    READ_ONLY_WANTED: bool = ACCOUNT, "ReadOnlyWanted", |s| s.read_only_wish.is_some();
    /// What is unsent while the wish waits, as the folder last counted it; 0 with none.
    UNSENT_BEFORE_READ_ONLY: u64 = ACCOUNT, "UnsentBeforeReadOnly", |s| s.read_only_wish.map_or(0, |wish| wish.unsent);
    /// Where the consent to reach all files stands (`AccountService::update_with_mode`).
    ALL_FILES_CONSENT: String = ACCOUNT, "AllFilesConsent", |s| s.all_files_consent.as_str().to_owned();
    DISPLAY_NAME: String = ACCOUNT, "DisplayName", |s| s.display_name.clone();
    EMAIL: String = ACCOUNT, "Email", |s| s.email.clone();
    QUOTA_USED: u64 = ACCOUNT, "QuotaUsed", |s| s.quota.used;
    QUOTA_TOTAL: u64 = ACCOUNT, "QuotaTotal", |s| s.quota.total;
    QUOTA_REMAINING: u64 = ACCOUNT, "QuotaRemaining", |s| s.quota.remaining;
    QUOTA_STATE: String = ACCOUNT, "QuotaState", |s| s.quota.state.clone();
    QUOTA_IN_RECYCLE_BIN: u64 = ACCOUNT, "QuotaInRecycleBin", |s| s.quota.in_recycle_bin;
    QUOTA_IN_OTHER_SERVICES: u64 = ACCOUNT, "QuotaInOtherServices", |s| s.quota.in_other_services;
}
