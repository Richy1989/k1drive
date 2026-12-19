use std::sync::Arc;

use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedObjectPath};
use zbus::{interface, Connection};

use crate::conditions::running::HoldSettings;
use crate::config::{AppRegistration, Mode, SecretStoreSetting};
use crate::daemon::manager::{AccountManager, ProxyConfiguration};
use crate::daemon::release_check::NewerRelease;
use crate::dbus::fault::Fault;
use crate::dbus::properties::PropertiesChangedSender;
use k1drive_dbus::Refusal;

/// `io.github.kartas39.K1Drive.Accounts` (`dbus/io.github.kartas39.K1Drive.Accounts.xml`).
pub struct Accounts {
    pub(crate) manager: Arc<AccountManager>,
    /// Its properties of [`PROPERTIES`] as last sent: the watcher of the manager
    /// (`dbus::export::OnBus`) and the calls send through it alike.
    pub(crate) sent: Arc<PropertiesChangedSender<AccountsSnapshot>>,
}

impl Accounts {
    /// Sends what of its properties changed: a call's change before its answer, a new
    /// account before `SignInFinished` says it.
    pub(crate) async fn send_changed(&self) {
        self.sent.send_changed(|| AccountsSnapshot::of(&self.manager)).await;
    }
}

/// What `Accounts`' properties are read from, as the manager holds it at one moment.
pub(crate) struct AccountsSnapshot {
    list: Vec<OwnedObjectPath>,
    hold: HoldSettings,
    proxy: ProxyConfiguration,
    secret_store: SecretStoreSetting,
    newer_release: Option<NewerRelease>,
    last_error: String,
}

impl AccountsSnapshot {
    pub(crate) fn of(manager: &AccountManager) -> Self {
        Self {
            list: manager.paths(),
            hold: manager.hold_settings(),
            proxy: manager.proxy_configuration(),
            secret_store: manager.secret_store_setting(),
            newer_release: manager.newer_release(),
            last_error: manager.config.last_error(),
        }
    }
}

const ACCOUNTS: &str = k1drive_dbus::ACCOUNTS_INTERFACE_NAME;

crate::dbus::properties::properties! {
    /// What `Accounts` emits by itself, read as its getters read it: every property but
    /// `Version` and `Commit`, which do not change while it is on the bus. All
    /// one change changed goes out in one `PropertiesChanged`: a new manual proxy's `Proxy`
    /// never without its `ProxyAddress`.
    PROPERTIES<AccountsSnapshot>:
    LIST: Vec<OwnedObjectPath> = ACCOUNTS, "List", |s| s.list.clone();
    PAUSE_ON_METERED: bool = ACCOUNTS, "PauseOnMetered", |s| s.hold.pause_on_metered;
    ON_BATTERY: String = ACCOUNTS, "OnBattery", |s| s.hold.on_battery.as_str().to_owned();
    /// `system`, `none` or `manual`.
    PROXY: String = ACCOUNTS, "Proxy", |s| s.proxy.setting.choice().to_owned();
    /// The manual proxy's address, kept while `Proxy` is `system` or `none` too; empty when
    /// none was given.
    PROXY_ADDRESS: String = ACCOUNTS, "ProxyAddress", |s| s.proxy.manual.as_ref().map(ToString::to_string).unwrap_or_default();
    /// The user name the manual proxy is logged in with; empty for none. Its password is
    /// in no property.
    PROXY_USER_NAME: String = ACCOUNTS, "ProxyUserName", |s| s.proxy.manual.as_ref().map_or_else(String::new, |server| server.user().to_owned());
    /// `secret-service` or `files`; while `config.toml` has a value this version does not
    /// know, that value.
    SECRET_STORE: String = ACCOUNTS, "SecretStore", |s| s.secret_store.as_str().to_owned();
    /// A release newer than the running service: its version and its page; both empty when
    /// there is none.
    NEWER_RELEASE: (String, String) = ACCOUNTS, "NewerRelease", |s| s.newer_release.clone().map(|newer| (newer.version, newer.page)).unwrap_or_default();
    /// Trouble that belongs to no account; it changes once the daemon is on the bus only when
    /// `Accounts.SetSecretStore` names a store in place of a value this version does not know.
    LAST_ERROR: String = ACCOUNTS, "LastError", |s| s.last_error.clone();
}

/// What a sign-in for a new account is asked for: the app registration `client_id` at
/// `tenant`, and `mode`. Refused `InvalidArgs` for what is no registration or no mode.
fn new_account(client_id: &str, tenant: &str, mode: &str) -> Result<(AppRegistration, Mode), Fault> {
    let registration = AppRegistration::parse(client_id, tenant).map_err(|why| Fault::refused(Refusal::InvalidArgs, why))?;
    Ok((registration, read_mode(mode)?))
}

/// The mode a new account is asked for. Refused `InvalidArgs` for any other word.
fn read_mode(mode: &str) -> Result<Mode, Fault> {
    Mode::parse(mode).ok_or_else(|| Fault::refused(Refusal::InvalidArgs, format!("{mode:?} is not a mode: read-only or read-write")))
}

#[interface(name = "io.github.kartas39.K1Drive.Accounts")]
impl Accounts {
    /// A new account by signing in with the app registration `client_id` at `tenant`, two
    /// empty strings for k1drive's own, in `mode`, `read-only` or `read-write`: the
    /// sign-in's number and the URL to open. How it ends:
    /// [`sign_in_finished`](Self::sign_in_finished).
    #[zbus(out_args("sign_in", "url"))]
    async fn sign_in(
        &self,
        client_id: &str,
        tenant: &str,
        mode: &str,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(u32, String), Fault> {
        let (registration, mode) = new_account(client_id, tenant, mode)?;
        Ok(self.manager.sign_in(connection, registration, mode).await?)
    }

    /// [`sign_in`](Self::sign_in) for a new account of `service`, `google-drive`, with the app
    /// registration of the person's own `client_id` and `client_secret`: the sign-in's number
    /// and the URL to open.
    #[zbus(out_args("sign_in", "url"))]
    async fn sign_in_to_service(
        &self,
        service: &str,
        client_id: &str,
        client_secret: &str,
        mode: &str,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(u32, String), Fault> {
        let mode = read_mode(mode)?;
        Ok(self.manager.sign_in_to_service(connection, service, client_id, client_secret, mode).await?)
    }

    /// [`sign_in`](Self::sign_in) for a new account of `service`, `nextcloud`, at the person's own
    /// server `address`: the sign-in's number and the server's page to open.
    #[zbus(out_args("sign_in", "url"))]
    async fn sign_in_to_server(
        &self,
        service: &str,
        address: &str,
        mode: &str,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(u32, String), Fault> {
        let mode = read_mode(mode)?;
        Ok(self.manager.sign_in_to_server(connection, service, address, mode).await?)
    }

    /// [`sign_in`](Self::sign_in) with a device code: the sign-in's number, the code to enter,
    /// where, and how many seconds it works for. It ends as `sign_in`'s does.
    #[zbus(out_args("sign_in", "user_code", "verification_uri", "expires_in"))]
    async fn sign_in_with_device_code(
        &self,
        client_id: &str,
        tenant: &str,
        mode: &str,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(u32, String, String, u32), Fault> {
        let (registration, mode) = new_account(client_id, tenant, mode)?;
        let (number, code) = self.manager.sign_in_with_device_code(connection, registration, mode).await?;
        Ok((number, code.code, code.verification_uri, code.expires_in))
    }

    /// Cancels the sign-in `sign_in`: whether this call ended it. `false` for a number
    /// that is not under way, a sign-in whose account is being made included.
    #[zbus(out_args("cancelled"))]
    async fn cancel_sign_in(&self, sign_in: u32) -> bool {
        self.manager.cancel_sign_in(sign_in).await
    }

    /// How the sign-in `sign_in` ended (`k1drive_dbus::sign_in`), once for each: the
    /// account it made, or the one that has the drive already; `/` otherwise.
    #[zbus(signal)]
    pub async fn sign_in_finished(emitter: &SignalEmitter<'_>, sign_in: u32, outcome: &str, message: &str, account: ObjectPath<'_>) -> zbus::Result<()>;

    async fn remove(&self, account: ObjectPath<'_>, #[zbus(connection)] connection: &Connection) -> Result<(), Fault> {
        self.manager.remove(&account, connection).await?;
        self.send_changed().await;
        Ok(())
    }

    /// Whether every account holds back on a metered connection; written to `config.toml`.
    async fn set_pause_on_metered(&self, on: bool) -> Result<(), Fault> {
        self.manager.set_pause_on_metered(on).await?;
        self.send_changed().await;
        Ok(())
    }

    /// What every account does on battery: `sync`, `power-saver` or `pause`; refused
    /// `InvalidArgs` otherwise. Written to `config.toml`.
    async fn set_on_battery(&self, choice: &str) -> Result<(), Fault> {
        self.manager.set_on_battery(choice).await?;
        self.send_changed().await;
        Ok(())
    }

    /// Which proxy every connection goes through: `system`, `none`, or `manual` for the manual
    /// proxy kept; refused `InvalidArgs` with the reason otherwise. Written to `config.toml`,
    /// and taken at once.
    async fn set_proxy(&self, proxy: &str) -> Result<(), Fault> {
        self.manager.set_proxy(proxy).await?;
        self.send_changed().await;
        Ok(())
    }

    /// The manual proxy from now on, gone through at once: `address`, and the login it asks
    /// for, `user_name` and `password`, two empty strings for none; a password left empty is
    /// the one kept for the same address and user name. Refused `InvalidArgs` with the reason,
    /// which never repeats the password, and `Failed` when the secret store cannot keep it.
    /// The address and the user name are written to `config.toml`, the password to the secret
    /// store.
    async fn set_manual_proxy(&self, address: &str, user_name: &str, password: &str) -> Result<(), Fault> {
        self.manager.set_manual_proxy(address, user_name, password).await?;
        self.send_changed().await;
        Ok(())
    }

    /// Where the secrets are kept from now on: `secret-service` or `files`; refused
    /// `InvalidArgs` otherwise. This configuration's secrets are deleted from the store left,
    /// every account signed out, and the manual proxy gone through without its password: the
    /// reply says so, and what to do now. Refused `Failed`, with nothing changed, when the store
    /// it goes to does not answer or cannot be cleared first.
    #[zbus(out_args("said"))]
    async fn set_secret_store(&self, store: &str) -> Result<String, Fault> {
        let switch = self.manager.set_secret_store(store).await?;
        self.send_changed().await;
        Ok(switch.to_string())
    }

    // The properties it emits by itself: each a row of `PROPERTIES`, which says what it is.

    #[zbus(property)]
    async fn list(&self) -> Vec<OwnedObjectPath> {
        LIST.read_from(&AccountsSnapshot::of(&self.manager))
    }

    #[zbus(property)]
    async fn pause_on_metered(&self) -> bool {
        PAUSE_ON_METERED.read_from(&AccountsSnapshot::of(&self.manager))
    }

    #[zbus(property)]
    async fn on_battery(&self) -> String {
        ON_BATTERY.read_from(&AccountsSnapshot::of(&self.manager))
    }

    #[zbus(property)]
    async fn proxy(&self) -> String {
        PROXY.read_from(&AccountsSnapshot::of(&self.manager))
    }

    #[zbus(property)]
    async fn proxy_address(&self) -> String {
        PROXY_ADDRESS.read_from(&AccountsSnapshot::of(&self.manager))
    }

    #[zbus(property)]
    async fn proxy_user_name(&self) -> String {
        PROXY_USER_NAME.read_from(&AccountsSnapshot::of(&self.manager))
    }

    #[zbus(property)]
    async fn secret_store(&self) -> String {
        SECRET_STORE.read_from(&AccountsSnapshot::of(&self.manager))
    }

    #[zbus(property)]
    async fn newer_release(&self) -> (String, String) {
        NEWER_RELEASE.read_from(&AccountsSnapshot::of(&self.manager))
    }

    #[zbus(property)]
    async fn last_error(&self) -> String {
        LAST_ERROR.read_from(&AccountsSnapshot::of(&self.manager))
    }

    /// This build's version (`k1drive_dbus::version`).
    #[zbus(property(emits_changed_signal = "const"))]
    async fn version(&self) -> String {
        k1drive_dbus::version::VERSION.to_owned()
    }

    /// The full hash of this build's commit, or `unknown`.
    #[zbus(property(emits_changed_signal = "const"))]
    async fn commit(&self) -> String {
        k1drive_dbus::version::COMMIT.to_owned()
    }
}
