//! The secrets: each account's refresh token, and the manual proxy's password
//! (`docs/design/accounts.md` §4.4, §12). They are kept in the store `config.toml`'s
//! `secret_store` names (§9, [`SecretStoreSetting::open`]): the Secret Service
//! ([`SecretServiceStore`]), or files ([`SecretFileStore`]); a value this version does not
//! know opens neither ([`NoStore`]). The tests' store, in memory, is
//! `crate::account::testing::SecretMemoryStore`.
//!
//! Each account keeps its token as a secret of its own ([`SecretId::AccountToken`], through
//! [`AccountSecrets`]), and, where its service has one, the client secret of its app
//! registration beside it ([`SecretId::AccountClientSecret`]). Those of an account that is gone
//! are deleted at the start (`crate::account::unowned_token`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use crate::account::secret_file_store::SecretFileStore;
use crate::config::{AccountId, ConfigStore, Paths, SecretStoreKind, SecretStoreSetting};

mod kwallet;

pub use k1drive_oauth::secret::{RefreshTokenStore, SecretError};

/// Which secret: an account's refresh token, or the manual proxy's password.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SecretId {
    /// An account's own: in the Secret Service, `application=k1drive,
    /// kind=account-refresh-token, account=<id>`.
    AccountToken(AccountId),
    /// The client secret of an account's own app registration, where its service has one
    /// (`docs/design/google-drive.md` §4): in the Secret Service, `application=k1drive,
    /// kind=account-client-secret, account=<id>`.
    AccountClientSecret(AccountId),
    /// The password of the manual proxy at `address` for `user`: in the Secret Service,
    /// `application=k1drive, kind=proxy-password, proxy=<address>, user=<user>`. By both, so
    /// that a password is only ever given to the proxy it was given for
    /// (`daemon::manager::manual_proxy`).
    ProxyPassword { address: String, user: String },
}

impl SecretId {
    /// Every secret account `id` may keep: its token, and its app registration's secret.
    pub fn of_account(id: &AccountId) -> [SecretId; 2] {
        [SecretId::AccountToken(id.clone()), SecretId::AccountClientSecret(id.clone())]
    }
}

/// Where the secrets are kept, secret by secret.
#[async_trait]
pub trait SecretStore: Send + Sync {
    /// Whether the secret is there. Must not require unlocking the store.
    async fn exists(&self, slot: &SecretId) -> Result<bool, SecretError>;
    async fn load(&self, slot: &SecretId) -> Result<Option<String>, SecretError>;
    async fn store(&self, slot: &SecretId, label: &str, secret: &str) -> Result<(), SecretError>;
    async fn delete(&self, slot: &SecretId) -> Result<(), SecretError>;
    /// [`delete`](Self::delete), only while the store is open, and with no password asked for: a
    /// locked store is refused [`SecretError::Locked`], and a secret whose delete the store would
    /// ask the user for is refused [`SecretError::Other`] and stays.
    async fn delete_while_open(&self, slot: &SecretId) -> Result<(), SecretError>;
    /// Whether the store answers, with no unlock asked and no prompt shown: refused
    /// [`SecretError::Unavailable`] when it is not there. A switch goes to no store that does
    /// not answer (`docs/design/accounts.md` §9). Files and a store in memory always answer.
    async fn answers(&self) -> Result<(), SecretError> {
        Ok(())
    }
    /// Deletes every proxy password it keeps, of whatever login, with no prompt shown: only a
    /// store that is this configuration's alone does, the files in its state directory
    /// (`docs/design/accounts.md` §9). One that other configurations share, the Secret
    /// Service, refuses [`SecretError::Other`]: from it, a proxy password is deleted by name,
    /// when it is known to be this configuration's.
    async fn delete_every_proxy_password(&self) -> Result<(), SecretError> {
        Err(SecretError::Other("other configurations share this store: a proxy password is deleted from it by name only".into()))
    }
    /// What of the store is not there now, asked with nothing started, unlocked or shown: the
    /// start asks before it reads any secret (`docs/design/accounts.md` §9.1). `None`: nothing,
    /// as files and a store in memory always.
    async fn missing(&self) -> Option<Missing> {
        None
    }
    /// Returns once `missing` is there, and what it needs, at once when it is now; no bound.
    async fn wait_for(&self, _missing: Missing) {}
}

/// What of the store is not there yet, which the start waits for (`docs/design/accounts.md`
/// §9.1). Ordered: the store itself is missing what its default collection is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Missing {
    /// Its default collection, where the sign-ins are kept: the restore of an account the store
    /// may keep a sign-in of waits for it; a sign-in makes it.
    DefaultCollection,
    /// The store itself: nothing can be asked of it.
    Store,
}

/// The daemon's two stores; `config.toml`'s `secret_store` says which one holds the secrets.
#[derive(Clone)]
pub struct SecretStores {
    pub secret_service: Arc<dyn SecretStore>,
    pub files: Arc<dyn SecretStore>,
}

impl SecretStores {
    /// The daemon's: the Secret Service on the session bus, and files in the state directory.
    pub fn new(paths: &Paths) -> Self {
        Self { secret_service: Arc::new(SecretServiceStore::new()), files: Arc::new(SecretFileStore::new(paths)) }
    }
}

impl SecretStoreKind {
    /// This kind's store among `stores`.
    pub fn open(self, stores: &SecretStores) -> Arc<dyn SecretStore> {
        match self {
            SecretStoreKind::SecretService => Arc::clone(&stores.secret_service),
            SecretStoreKind::Files => Arc::clone(&stores.files),
        }
    }
}

impl SecretStoreSetting {
    /// The store it names among `stores`; a value this version does not know names none.
    pub fn open(&self, stores: &SecretStores) -> Arc<dyn SecretStore> {
        match self {
            SecretStoreSetting::Known(kind) => kind.open(stores),
            SecretStoreSetting::Unknown(value) => Arc::new(NoStore { why: format!("secret_store = {value:?} in config.toml is not known") }),
        }
    }
}

/// Why no file keeps the password of an account of `service`, as a refusal says it.
pub(crate) fn no_password_in_files(service: crate::cloud_service::CloudService) -> String {
    format!("a {} account's app password is kept in the system's wallet only, never in a file: k1drivectl settings secret-store secret-service", service.name())
}

/// The store a `secret_store` this version does not know opens, and the files for an account whose
/// secret is a password: every call is refused [`SecretError::Other`], so that no secret is read,
/// written or deleted there until `Accounts.SetSecretStore` names another
/// (`docs/design/accounts.md` §9).
pub struct NoStore {
    why: String,
}

impl NoStore {
    fn refused<T>(&self) -> Result<T, SecretError> {
        Err(SecretError::Other(self.why.clone()))
    }
}

#[async_trait]
impl SecretStore for NoStore {
    async fn exists(&self, _slot: &SecretId) -> Result<bool, SecretError> {
        self.refused()
    }

    async fn load(&self, _slot: &SecretId) -> Result<Option<String>, SecretError> {
        self.refused()
    }

    async fn store(&self, _slot: &SecretId, _label: &str, _secret: &str) -> Result<(), SecretError> {
        self.refused()
    }

    async fn delete(&self, _slot: &SecretId) -> Result<(), SecretError> {
        self.refused()
    }

    async fn delete_while_open(&self, _slot: &SecretId) -> Result<(), SecretError> {
        self.refused()
    }

    async fn answers(&self) -> Result<(), SecretError> {
        self.refused()
    }

    async fn delete_every_proxy_password(&self) -> Result<(), SecretError> {
        self.refused()
    }
}

/// Begins the secret of an account at a server of the person's own: the server's address and a line
/// break stand before it.
const SERVER: &str = "server=";

/// The server `kept` was made at, and the secret; `None` where it does not say.
fn split_server(kept: &str) -> Option<(&str, &str)> {
    kept.strip_prefix(SERVER)?.split_once('\n')
}

/// The label of an account's token before its email is known.
pub(super) const UNNAMED_LABEL: &str = "K1Drive refresh token";

/// One account's refresh token (`docs/design/accounts.md` §4.4), and its app registration's
/// client secret where its service has one, in the store `config.toml` names at each call:
/// once `Accounts.SetSecretStore` changed it, the next token goes to the other store.
pub(crate) struct AccountSecrets {
    stores: SecretStores,
    config: Arc<ConfigStore>,
    id: AccountId,
    /// The server the account signs in at, where it has one of its own: the one its requests go to.
    server: Option<String>,
    /// The email the token belongs to, for the item's label; empty until known.
    email: Mutex<String>,
}

impl AccountSecrets {
    pub fn new(stores: SecretStores, config: Arc<ConfigStore>, id: &AccountId) -> Self {
        let server = config.account(id).and_then(|account| account.server_address()).map(|server| server.as_url().to_string());
        Self { stores, config, id: id.clone(), server, email: Mutex::new(String::new()) }
    }

    /// The store the token is in now. A password opens the whole account and ends only when the
    /// person withdraws it, so no file keeps one, whatever `config.toml` says.
    fn current_store(&self) -> Arc<dyn SecretStore> {
        let (service, setting) = (self.service(), self.config.secret_store());
        match service.signs_in_with_password() && setting.kind() == Some(SecretStoreKind::Files) {
            true => Arc::new(NoStore { why: no_password_in_files(service) }),
            false => setting.open(&self.stores),
        }
    }

    /// The server the account's password is for: none for an account whose service, as
    /// `config.toml` says now, signs in at a provider's own.
    fn own_server(&self) -> Option<&String> {
        self.server.as_ref().filter(|_| self.service().signs_in_with_password())
    }

    fn service(&self) -> crate::cloud_service::CloudService {
        self.config.account(&self.id).map(|account| account.service).unwrap_or_default()
    }

    fn slot(&self) -> SecretId {
        SecretId::AccountToken(self.id.clone())
    }

    fn client_secret_slot(&self) -> SecretId {
        SecretId::AccountClientSecret(self.id.clone())
    }

    /// Whether the account's service has a client secret: an account of one that has none is
    /// never asked of the store for it.
    fn has_client_secret(&self) -> bool {
        self.service().sign_in_rule().client_secret == k1drive_cloud::Use::Used
    }

    fn label(&self) -> String {
        let email = crate::panic::lock(&self.email);
        if email.is_empty() {
            UNNAMED_LABEL.into()
        } else {
            format!("K1Drive: {email}")
        }
    }
}

#[async_trait]
impl RefreshTokenStore for AccountSecrets {
    async fn exists(&self) -> Result<bool, SecretError> {
        self.current_store().exists(&self.slot()).await
    }

    /// A password is given to the server it was made at alone, and to an account that signs in
    /// with one: with another server or service in `config.toml`, there is none, and the person
    /// signs in again.
    async fn load(&self) -> Result<Option<String>, SecretError> {
        let Some(kept) = self.current_store().load(&self.slot()).await? else { return Ok(None) };
        let secret = match (split_server(&kept), self.own_server()) {
            (Some((made_at, secret)), Some(server)) if made_at == server => Some(secret.to_owned()),
            (Some(_), _) => {
                tracing::warn!("the password kept for this account was made at another server, or for another service, than config.toml names: it is not used");
                None
            }
            // Kept by a version that did not say where it was made: given once that is kept with it.
            (None, Some(_)) => match self.store(&kept).await {
                Ok(()) => Some(kept),
                Err(error) => {
                    tracing::warn!("cannot keep with the password which server it is for, so it is not used: {error}");
                    None
                }
            },
            (None, None) => Some(kept),
        };
        Ok(secret)
    }

    async fn store(&self, refresh_token: &str) -> Result<(), SecretError> {
        let kept = match self.own_server() {
            Some(server) => format!("{SERVER}{server}\n{refresh_token}"),
            None => refresh_token.to_owned(),
        };
        self.current_store().store(&self.slot(), &self.label(), &kept).await
    }

    async fn delete(&self) -> Result<(), SecretError> {
        // From the files too: one that got there goes.
        self.config.secret_store().open(&self.stores).delete(&self.slot()).await
    }

    fn describe(&self, email: &str) {
        *crate::panic::lock(&self.email) = email.to_owned();
    }

    async fn load_client_secret(&self) -> Result<Option<String>, SecretError> {
        if !self.has_client_secret() {
            return Ok(None);
        }
        self.current_store().load(&self.client_secret_slot()).await
    }

    async fn store_client_secret(&self, secret: &str) -> Result<(), SecretError> {
        let label = format!("{} (app registration's secret)", self.label());
        self.current_store().store(&self.client_secret_slot(), &label, secret).await
    }

    async fn delete_client_secret(&self) -> Result<(), SecretError> {
        if !self.has_client_secret() {
            return Ok(());
        }
        self.current_store().delete(&self.client_secret_slot()).await
    }
}

/// The Secret Service over D-Bus: KWallet, GNOME Keyring. Deliberately has no file fallback:
/// files are chosen, never fallen back to.
///
/// **State owned:** its connection to the session bus, which every operation goes over. Each
/// reaches the service anew ([`reach_secret_service`]), and leaves nothing of its own there.
pub struct SecretServiceStore {
    /// Every item's `application`.
    application: &'static str,
    /// Every account's token's `kind`.
    account_kind: &'static str,
    /// Every account's client secret's `kind`.
    client_secret_kind: &'static str,
    /// The proxy's password's `kind`.
    proxy_kind: &'static str,
    /// The connection to the session bus: made by the first operation, and again by the next one
    /// once the bus has closed it.
    connection: tokio::sync::Mutex<Option<zbus::Connection>>,
}

impl SecretServiceStore {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            application: "k1drive",
            account_kind: "account-refresh-token",
            client_secret_kind: "account-client-secret",
            proxy_kind: "proxy-password",
            connection: tokio::sync::Mutex::new(None),
        }
    }

    /// Another `application` keeps test items apart from the real secrets.
    #[cfg(test)]
    pub(crate) fn for_tests() -> Self {
        Self { application: "k1drive-test", ..Self::new() }
    }

    /// [`for_tests`](Self::for_tests), on `connection` in place of the session bus.
    #[cfg(test)]
    fn for_tests_on(connection: zbus::Connection) -> Self {
        Self { connection: tokio::sync::Mutex::new(Some(connection)), ..Self::for_tests() }
    }

    /// The connection every operation goes over.
    async fn session_bus(&self) -> Result<zbus::Connection, SecretError> {
        let mut kept = self.connection.lock().await;
        if let Some(open) = kept.as_ref().filter(|connection| !connection.is_closed()) {
            return Ok(open.clone());
        }
        let made = zbus::connection::Builder::session().method_timeout(CALL_ANSWER).build().await.map_err(unavailable)?;
        *kept = Some(made.clone());
        Ok(made)
    }

    /// The Secret Service, ready for the calls of one operation.
    async fn service(&self) -> Result<oo7::dbus::api::Service, SecretError> {
        reach_secret_service(&self.session_bus().await?).await.map_err(failed)
    }

    /// The Secret Service with a plain session of its own, in which secrets go over the bus as
    /// they are. Dropping it closes the session, if nothing it gave is left by then: the operation
    /// keeps it in a variable made before any other. A session left open would stay in the service
    /// as long as the store's connection.
    async fn service_in_session(&self) -> Result<oo7::dbus::Service, SecretError> {
        let connection = self.session_bus().await?;
        reach_secret_service(&connection).await.map_err(failed)?;
        // Not encrypted: KWallet before 6.25 drops the leading zeros of the secret that an
        // encrypted session's key is made from (<https://bugs.kde.org/show_bug.cgi?id=514194>). In
        // about one such session of 256 its key is another one than here, and a secret cannot be
        // stored, cannot be read, or is read as garbage. A plain one shows the secret to nobody
        // new: the session bus is the user's own, and only programs of the same user see it, which
        // can ask the service for the secret too.
        oo7::dbus::Service::plain_with_connection(&connection).await.map_err(failed)
    }

    fn attributes(&self, slot: &SecretId) -> HashMap<&'static str, String> {
        let mut attributes = HashMap::from([("application", self.application.to_owned())]);
        match slot {
            SecretId::AccountToken(id) => {
                attributes.insert("kind", self.account_kind.to_owned());
                attributes.insert("account", id.to_string());
            }
            SecretId::AccountClientSecret(id) => {
                attributes.insert("kind", self.client_secret_kind.to_owned());
                attributes.insert("account", id.to_string());
            }
            SecretId::ProxyPassword { address, user } => {
                attributes.insert("kind", self.proxy_kind.to_owned());
                attributes.insert("proxy", address.clone());
                attributes.insert("user", user.clone());
            }
        }
        attributes
    }
}

/// The Secret Service cannot be reached: no program on the session bus is one, or there is no
/// session bus. Says what to do instead.
fn unavailable(detail: impl std::fmt::Display) -> SecretError {
    SecretError::Unavailable(format!(
        "{detail}; without a Secret Service, `k1drivectl settings secret-store files` keeps K1Drive's secrets in files"
    ))
}

/// The Secret Service's name on the session bus.
const SECRET_SERVICE: &str = "org.freedesktop.secrets";

/// The Secret Service's object and interface, whose signals say a collection was made or
/// changed.
const SECRET_SERVICE_PATH: &str = "/org/freedesktop/secrets";
const SECRET_SERVICE_INTERFACE: &str = "org.freedesktop.Secret.Service";

/// How long the Secret Service may take to answer one call. What a person answers a prompt is
/// waited for with no bound: it comes as a signal.
const CALL_ANSWER: std::time::Duration = std::time::Duration::from_secs(30);

/// How long the owner of the Secret Service's name may take to say what its default collection
/// is, before it counts as there.
const ALIAS_ANSWER: std::time::Duration = std::time::Duration::from_secs(5);

/// What of the Secret Service on `connection` is not there ([`SecretStore::missing`]), with
/// nothing started: [`Missing::Store`] when its name has no owner and the bus cannot start one
/// for it (`ListActivatableNames`, as for GNOME Keyring); [`Missing::DefaultCollection`] when
/// the owner's alias `default` is no collection (`/`), as KWallet's before any wallet is made
/// (`docs/design/accounts.md` §9.1). One the bus can start is asked nothing more: it makes its
/// default collection when one is first needed. A bus or an owner that does not answer counts
/// as there: the calls that follow say what is wrong.
pub(crate) async fn secret_service_missing(connection: &zbus::Connection) -> Option<Missing> {
    let Ok(bus) = zbus::fdo::DBusProxy::new(connection).await else { return None };
    let Ok(name) = zbus::names::BusName::try_from(SECRET_SERVICE) else { return None };
    if bus.name_has_owner(name).await.unwrap_or(true) {
        let asked = async { reach_secret_service(connection).await?.read_alias("default").await };
        return matches!(tokio::time::timeout(ALIAS_ANSWER, asked).await, Ok(Ok(None))).then_some(Missing::DefaultCollection);
    }
    let startable = bus.list_activatable_names().await.map_or(true, |names| names.iter().any(|name| name.as_str() == SECRET_SERVICE));
    (!startable).then_some(Missing::Store)
}

/// Returns once `missing` of the Secret Service on `connection` is there
/// ([`secret_service_missing`]): the store, or its default collection too. It listens first,
/// then asks again at each change that may answer it, so that one that came in between is not
/// missed: an owner taking the name, and a collection the owner made or changed, which may be
/// its default one now. A bus that cannot be listened to ends the wait.
pub(crate) async fn wait_for_secret_service(connection: &zbus::Connection, missing: Missing) {
    use futures_util::StreamExt;
    let Ok(bus) = zbus::fdo::DBusProxy::new(connection).await else { return };
    let Ok(owners) = bus.receive_name_owner_changed_with_args(&[(0, SECRET_SERVICE)]).await else { return };
    let Ok(service) = secret_service_proxy(connection).await else { return };
    let (Ok(created), Ok(changed)) = (service.receive_signal("CollectionCreated").await, service.receive_signal("CollectionChanged").await) else {
        return;
    };
    let mut changes = futures_util::stream::select(owners.map(drop), futures_util::stream::select(created.map(drop), changed.map(drop)));
    while secret_service_missing(connection).await >= Some(missing) {
        if changes.next().await.is_none() {
            return;
        }
    }
}

/// The Secret Service's own interface on `connection`, its properties not read.
async fn secret_service_proxy(connection: &zbus::Connection) -> zbus::Result<zbus::Proxy<'static>> {
    zbus::proxy::Builder::new(connection)
        .destination(SECRET_SERVICE)
        .path(SECRET_SERVICE_PATH)
        .interface(SECRET_SERVICE_INTERFACE)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
}

/// The Secret Service on `connection`, which it takes for a client by now: every operation starts
/// here, with a call that needs no client, and goes on only once that is answered.
///
/// GNOME Keyring makes a program on the bus its client in a main-loop task of its own, and may
/// take the program's first call before it: `OpenSession` and a property of a collection or an
/// item abort the keyring then, and `ReadAlias` answers that there is no collection
/// (<https://gitlab.gnome.org/GNOME/gnome-keyring/-/work_items/206>; its fix,
/// <https://gitlab.gnome.org/GNOME/gnome-keyring/-/merge_requests/119>, is in no release). The
/// service's `Collections` needs no client, and by the time it is answered that task is queued
/// before anything this connection sends next. It is read before each operation, not once for the
/// connection: a keyring that was started again has no clients yet.
///
/// The connection itself is kept between operations ([`SecretServiceStore`]): a program that
/// leaves the bus while a call of its own is still queued may abort the keyring too
/// (<https://gitlab.gnome.org/GNOME/gnome-keyring/-/work_items/203>).
async fn reach_secret_service(connection: &zbus::Connection) -> Result<oo7::dbus::api::Service, oo7::dbus::Error> {
    let _: Vec<zbus::OwnedObjectPath> = secret_service_proxy(connection).await?.get_property("Collections").await?;
    oo7::dbus::api::Service::new(connection).await
}

/// Whether the default collection of the Secret Service on `connection` has an item with
/// `attributes`, locked or not, with no unlock asked ([`SecretStore::exists`]). No default
/// collection keeps no item: the first secret stored makes it (`docs/design/accounts.md` §9.1).
async fn default_collection_has(connection: &zbus::Connection, attributes: &HashMap<&str, String>) -> Result<bool, SecretError> {
    // Service-level search (unlike `Collection::search_items`) reports locked items too, so
    // presence can be checked without unlocking the store. But it also searches every
    // collection, while `load()`/`delete()` only ever look at the default one: an item
    // anywhere else would make this report signed-in for something `load()` can never read
    // and `delete()` can never remove. So the results are filtered down to items whose object
    // path lives under the default collection (found through the "default" alias, the one
    // `load()`/`delete()` use via `unlocked_collection`), without unlocking or prompting.
    let service = reach_secret_service(connection).await.map_err(failed)?;
    let Some(default_collection) = service.read_alias("default").await.map_err(failed)? else {
        return Ok(false);
    };
    let default_prefix = format!("{}/", default_collection.inner().path());
    let (unlocked, locked) = service.search_items(attributes).await.map_err(failed)?;
    Ok(unlocked.iter().chain(locked.iter()).any(|item| item.inner().path().as_str().starts_with(&default_prefix)))
}

/// Whether `error` is the bus's answer that no program owns the Secret Service's name.
fn no_secret_service(error: &zbus::Error) -> bool {
    match error {
        zbus::Error::MethodError(name, ..) => name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown",
        zbus::Error::FDO(error) => matches!(**error, zbus::fdo::Error::ServiceUnknown(_)),
        _ => false,
    }
}

/// A call to the Secret Service that failed: [`unavailable`] when there is none on the bus.
fn failed(error: impl Into<oo7::dbus::Error>) -> SecretError {
    let error = error.into();
    match &error {
        oo7::dbus::Error::ZBus(wire) | oo7::dbus::Error::Service(oo7::dbus::ServiceError::ZBus(wire)) if no_secret_service(wire) => {
            unavailable(error)
        }
        _ => other(error),
    }
}

/// The default collection, made when there is none, and unlocked: the user may be asked for
/// either.
async fn unlocked_collection(service: &oo7::dbus::Service) -> Result<oo7::dbus::Collection, SecretError> {
    let collection = service.default_collection().await.map_err(failed)?;
    if collection.is_locked().await.map_err(failed)? {
        collection.unlock(None).await.map_err(|_| SecretError::Locked)?;
    }
    Ok(collection)
}

/// Takes back `prompt`, which a call to the Secret Service was answered with.
async fn dismiss(prompt: &oo7::dbus::api::Prompt) {
    if let Err(e) = prompt.dismiss().await {
        tracing::debug!("cannot dismiss the Secret Service's prompt: {e}");
    }
}

fn other(error: impl std::fmt::Display) -> SecretError {
    SecretError::Other(error.to_string())
}

#[async_trait]
impl SecretStore for SecretServiceStore {
    async fn exists(&self, slot: &SecretId) -> Result<bool, SecretError> {
        default_collection_has(&self.session_bus().await?, &self.attributes(slot)).await
    }

    async fn load(&self, slot: &SecretId) -> Result<Option<String>, SecretError> {
        let service = self.service_in_session().await?;
        let collection = unlocked_collection(&service).await?;
        let items = collection.search_items(&self.attributes(slot)).await.map_err(failed)?;
        let Some(item) = items.first() else {
            return Ok(None);
        };
        if item.is_locked().await.map_err(failed)? {
            item.unlock(None).await.map_err(|_| SecretError::Locked)?;
        }
        let secret = item.secret().await.map_err(failed)?;
        String::from_utf8(secret.as_bytes().to_vec()).map(Some).map_err(other)
    }

    async fn store(&self, slot: &SecretId, label: &str, secret: &str) -> Result<(), SecretError> {
        let service = self.service_in_session().await?;
        let collection = unlocked_collection(&service).await?;
        collection.create_item(label, &self.attributes(slot), secret, true, None).await.map_err(failed)?;
        Ok(())
    }

    async fn delete(&self, slot: &SecretId) -> Result<(), SecretError> {
        let service = self.service_in_session().await?;
        let collection = unlocked_collection(&service).await?;
        for item in collection.search_items(&self.attributes(slot)).await.map_err(failed)? {
            item.delete(None).await.map_err(failed)?;
        }
        Ok(())
    }

    /// Its name on the session bus, and its default collection ([`secret_service_missing`]);
    /// with no session bus, the calls that follow say so.
    async fn missing(&self) -> Option<Missing> {
        match self.session_bus().await {
            Ok(connection) => secret_service_missing(&connection).await,
            Err(_) => None,
        }
    }

    async fn wait_for(&self, missing: Missing) {
        if let Ok(connection) = self.session_bus().await {
            wait_for_secret_service(&connection, missing).await;
        }
    }

    /// Asks it for its default collection, as `exists` does: a call that unlocks nothing.
    async fn answers(&self) -> Result<(), SecretError> {
        self.service().await?.read_alias("default").await.map_err(failed)?;
        Ok(())
    }

    async fn delete_while_open(&self, slot: &SecretId) -> Result<(), SecretError> {
        // Through the Secret Service's own calls, not `oo7::dbus::Item::delete`, which shows
        // whatever prompt the store answers `Delete` with. A prompt is shown only once its
        // `Prompt` is called: one the store asks for is dismissed instead, unseen, and only
        // that item is refused — the store is open. The default collection is found as
        // `exists` finds it.
        let service = self.service().await?;
        let Some(collection) = service.read_alias("default").await.map_err(failed)? else {
            return Ok(());
        };
        if collection.is_locked().await.map_err(failed)? {
            // KWallet before 6.30 says so of the wallet a login opened too, so KWallet itself is
            // asked `isOpen` before any prompt: for a wallet that is closed, the prompt asks for
            // its password.
            let wallet = kwallet::default_wallet(service.inner().connection()).await;
            if wallet != kwallet::DefaultWallet::Open || !kwallet::unlock_open_wallet(&service, &collection).await {
                return Err(SecretError::Locked);
            }
        }
        for item in collection.search_items(&self.attributes(slot)).await.map_err(failed)? {
            let reply = item.inner().call_method("Delete", &()).await.map_err(failed)?;
            let prompt: zbus::OwnedObjectPath = reply.body().deserialize().map_err(other)?;
            if let Some(prompt) = oo7::dbus::api::Prompt::new(service.inner().connection(), prompt).await.map_err(failed)? {
                dismiss(&prompt).await;
                return Err(SecretError::Other("the Secret Service would ask before deleting it".into()));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
