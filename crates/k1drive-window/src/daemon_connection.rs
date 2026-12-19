//! The window's side of the bus: the two connections to the daemon ([`Connections`]), the
//! signals it listens to, and the calls it makes ([`Call`]), each run on the tokio worker
//! with its answer sent back to the event loop as an [`Event`] ([`DaemonConnection`]). The
//! changes of a setting every account shares are made one after another, in the order they
//! were asked: the last one asked is the one kept.
//!
//! Properties are read with `GetAll` and kept current with `PropertiesChanged`, as the Qt
//! window read them; zbus's property cache is not used, since the `GetAll` that fills it has no
//! answer limit.

use std::sync::Arc;

use futures_util::StreamExt;
use k1drive_dbus::accounts::AccountsProxy;
use k1drive_dbus::rows::Event as ActivityEvent;
use k1drive_dbus::{TransferOutcome, ACCOUNTS_INTERFACE_NAME, ACCOUNTS_PATH, ACTIVITY_LOG_INTERFACE_NAME, ANSWER_LIMIT, SERVICE_NAME, TRANSFERS_INTERFACE_NAME};
use k1drive_text::CloudService;
use zbus::message::Type as MessageType;
use zbus::proxy::CacheProperties;
use zbus::zvariant::{ObjectPath, OwnedObjectPath};
use zbus::{MatchRule, MessageStream};

use crate::account_connection::{get_all, AccountCall, AccountEvent};
use crate::app_registration::{self, AppRegistration};
use crate::transfer_jobs::{Direction, TransferEnd};
use crate::properties::Properties;

/// The two connections to the session bus: on `limited` every call fails after
/// [`ANSWER_LIMIT`]; `unlimited` is for the calls the daemon answers only once the work is done.
#[derive(Clone)]
pub struct Connections {
    pub limited: zbus::Connection,
    pub unlimited: zbus::Connection,
}

impl Connections {
    /// The connections to the session bus.
    pub async fn session() -> zbus::Result<Self> {
        Self::with(zbus::connection::Builder::session()?, zbus::connection::Builder::session()?).await
    }

    /// The connections made by two builders of the same bus.
    pub async fn with(
        limited: zbus::connection::Builder<'static>,
        unlimited: zbus::connection::Builder<'static>,
    ) -> zbus::Result<Self> {
        Ok(Self { limited: limited.method_timeout(ANSWER_LIMIT).build().await?, unlimited: unlimited.build().await? })
    }
}

/// What a failed call says, for a person: the D-Bus error's message, as the Qt window showed
/// `QDBusError::message()`.
pub fn error_text(error: &zbus::Error) -> String {
    use zbus::DBusError;
    match error {
        zbus::Error::MethodError(name, description, _) => description.clone().unwrap_or_else(|| name.to_string()),
        zbus::Error::FDO(inner) => match inner.as_ref() {
            zbus::fdo::Error::ZBus(inner) => error_text(inner),
            named => named.description().map(str::to_owned).unwrap_or_else(|| named.to_string()),
        },
        other => other.to_string(),
    }
}

/// A call to `io.github.kartas39.K1Drive.Accounts`.
#[derive(Debug, Clone, PartialEq)]
pub enum DaemonCall {
    /// `GetAll` of `Accounts`.
    Fetch,
    /// `SignIn` with `registration` in `mode`, for the adding numbered `attempt`; for a
    /// `service` whose app registration has a secret, `SignInToService`, and at the person's own
    /// server `SignInToServer`.
    SignIn { attempt: u64, service: CloudService, registration: AppRegistration, mode: String },
    CancelSignIn { number: u32 },
    SetPauseOnMetered(bool),
    SetOnBattery(String),
    SetProxy(String),
    SetManualProxy(ManualProxy),
    Remove(OwnedObjectPath),
}

/// The manual proxy as typed in Settings, for `SetManualProxy`: its address, and the login it
/// asks for, two empty strings for none. The password is never shown, in a log either.
#[derive(Clone, Default, PartialEq)]
pub struct ManualProxy {
    pub address: String,
    pub user_name: String,
    pub password: String,
}

impl std::fmt::Debug for ManualProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ManualProxy").field("address", &self.address).field("user_name", &self.user_name).finish_non_exhaustive()
    }
}

/// What came from `io.github.kartas39.K1Drive.Accounts`, and from the bus about the daemon.
#[derive(Debug, Clone, PartialEq)]
pub enum DaemonEvent {
    Fetched(Result<Properties, String>),
    Changed { properties: Properties, invalidated: bool },
    /// `io.github.kartas39.K1Drive.Daemon` got an owner (`true`) or lost it.
    OwnerChanged(bool),
    SignInFinished { number: u32, outcome: String, message: String, account: String },
    SignInStarted { attempt: u64, answer: Result<(u32, String), String> },
    SignInCancelled { number: u32, answer: Result<bool, String> },
    /// `SetPauseOnMetered`, `SetOnBattery` or `SetProxy` answered.
    SettingSet(Result<(), String>),
    /// `SetManualProxy` answered.
    ManualProxySet(Result<(), String>),
    Removed { path: OwnedObjectPath, answer: Result<(), String> },
}

/// A call to the daemon.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    Daemon(DaemonCall),
    Account(OwnedObjectPath, AccountCall),
}

/// What came from the daemon.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Daemon(DaemonEvent),
    Account(OwnedObjectPath, AccountEvent),
}

async fn manager(connection: &zbus::Connection) -> zbus::Result<AccountsProxy<'static>> {
    AccountsProxy::builder(connection).cache_properties(CacheProperties::No).build().await
}

fn text<T>(answer: zbus::Result<T>) -> Result<T, String> {
    answer.map_err(|error| error_text(&error))
}

impl DaemonCall {
    async fn run(self, connections: &Connections) -> DaemonEvent {
        let limited = &connections.limited;
        match self {
            Self::Fetch => {
                let path = OwnedObjectPath::try_from(ACCOUNTS_PATH).expect("a valid path");
                DaemonEvent::Fetched(text(get_all(limited, &path, ACCOUNTS_INTERFACE_NAME).await))
            }
            Self::SignIn { attempt, service, registration, mode } => DaemonEvent::SignInStarted {
                attempt,
                answer: text(
                    async {
                        let manager = manager(limited).await?;
                        if service.signs_in_with_password() {
                            manager.sign_in_to_server(service.as_str(), &registration.server, &mode).await
                        } else if app_registration::has_secret(service) {
                            manager.sign_in_to_service(service.as_str(), &registration.client_id, &registration.secret, &mode).await
                        } else {
                            manager.sign_in(&registration.client_id, &registration.tenant, &mode).await
                        }
                    }
                    .await,
                ),
            },
            Self::CancelSignIn { number } => DaemonEvent::SignInCancelled {
                number,
                answer: text(async { manager(limited).await?.cancel_sign_in(number).await }.await),
            },
            Self::SetPauseOnMetered(on) => {
                DaemonEvent::SettingSet(text(async { manager(limited).await?.set_pause_on_metered(on).await }.await))
            }
            Self::SetOnBattery(choice) => {
                DaemonEvent::SettingSet(text(async { manager(limited).await?.set_on_battery(&choice).await }.await))
            }
            Self::SetProxy(proxy) => DaemonEvent::SettingSet(text(async { manager(limited).await?.set_proxy(&proxy).await }.await)),
            Self::SetManualProxy(typed) => DaemonEvent::ManualProxySet(text(
                async { manager(limited).await?.set_manual_proxy(&typed.address, &typed.user_name, &typed.password).await }.await,
            )),
            Self::Remove(path) => {
                let answer = text(async { manager(&connections.unlimited).await?.remove(&path.as_ref()).await }.await);
                DaemonEvent::Removed { path, answer }
            }
        }
    }
}

impl Call {
    /// A change of a setting every account shares.
    fn is_setting(&self) -> bool {
        matches!(
            self,
            Self::Daemon(DaemonCall::SetPauseOnMetered(_) | DaemonCall::SetOnBattery(_) | DaemonCall::SetProxy(_) | DaemonCall::SetManualProxy(_))
        )
    }

    /// Makes the call; what it answered.
    pub async fn run(self, connections: &Connections) -> Event {
        match self {
            Self::Daemon(call) => Event::Daemon(call.run(connections).await),
            Self::Account(path, call) => {
                let event = call.run(connections, &path).await;
                Event::Account(path, event)
            }
        }
    }
}

/// The signal `message` as an event: a change of properties of `Accounts` or of an account's
/// object, a sign-in that ended, an event of an activity log, the end of a transfer; `None` for
/// any other, and for an end whose outcome this window does not know.
fn signal_event(message: &zbus::Message) -> Option<Event> {
    let header = message.header();
    let path = header.path()?.to_owned();
    let interface = header.interface()?.as_str().to_owned();
    let member = header.member()?.as_str().to_owned();
    let body = message.body();
    match (interface.as_str(), member.as_str()) {
        ("org.freedesktop.DBus.Properties", "PropertiesChanged") => {
            let (changed_interface, properties, invalidated): (String, Properties, Vec<String>) = body.deserialize().ok()?;
            let invalidated = !invalidated.is_empty();
            if path.as_str() == ACCOUNTS_PATH {
                (changed_interface == ACCOUNTS_INTERFACE_NAME).then_some(Event::Daemon(DaemonEvent::Changed { properties, invalidated }))
            } else {
                Some(Event::Account(path.into(), AccountEvent::Changed { interface: changed_interface, properties, invalidated }))
            }
        }
        (ACCOUNTS_INTERFACE_NAME, "SignInFinished") => {
            let (number, outcome, message, account): (u32, String, String, OwnedObjectPath) = body.deserialize().ok()?;
            Some(Event::Daemon(DaemonEvent::SignInFinished { number, outcome, message, account: account.to_string() }))
        }
        (ACTIVITY_LOG_INTERFACE_NAME, "Added") => {
            let (at, kind, file, detail): (i64, String, String, String) = body.deserialize().ok()?;
            Some(Event::Account(path.into(), AccountEvent::ActivityAdded(ActivityEvent { at, kind, path: file, detail })))
        }
        (TRANSFERS_INTERFACE_NAME, member @ ("DownloadEnded" | "UploadEnded")) => {
            let (id, _path, outcome, reason): (u64, String, String, String) = body.deserialize().ok()?;
            let direction = if member == "DownloadEnded" { Direction::Download } else { Direction::Upload };
            let end = TransferEnd { direction, id, outcome: TransferOutcome::parse(&outcome)?, reason };
            Some(Event::Account(path.into(), AccountEvent::TransferEnded(end)))
        }
        _ => None,
    }
}

/// The calls of the window, run on the tokio worker, and the daemon's signals: every answer and
/// signal goes to `deliver`, which hands it to the event loop.
#[derive(Clone)]
pub struct DaemonConnection {
    connections: Connections,
    runtime: tokio::runtime::Handle,
    deliver: Arc<dyn Fn(Event) + Send + Sync>,
    /// The changes of a setting, made one after another by one task.
    settings: tokio::sync::mpsc::UnboundedSender<Call>,
}

impl DaemonConnection {
    /// Starts listening on `connections`, then reads `Accounts` for the first time.
    pub async fn start(
        connections: Connections,
        deliver: Arc<dyn Fn(Event) + Send + Sync>,
    ) -> zbus::Result<Self> {
        let (settings, mut asked) = tokio::sync::mpsc::unbounded_channel::<Call>();
        let this = Self { connections, runtime: tokio::runtime::Handle::current(), deliver, settings };
        let (connections, deliver) = (this.connections.clone(), this.deliver.clone());
        this.runtime.spawn(async move {
            while let Some(call) = asked.recv().await {
                deliver(call.run(&connections).await);
            }
        });
        // The signals from under the accounts' path that the daemon sends: what another
        // program says there is not taken for the daemon's.
        let rule = MatchRule::builder()
            .msg_type(MessageType::Signal)
            .sender(SERVICE_NAME)?
            .path_namespace(ObjectPath::try_from(ACCOUNTS_PATH)?)?
            .build();
        let mut signals = MessageStream::for_match_rule(rule, &this.connections.limited, None).await?;
        let deliver = this.deliver.clone();
        this.runtime.spawn(async move {
            while let Some(Ok(message)) = signals.next().await {
                if let Some(event) = signal_event(&message) {
                    deliver(event);
                }
            }
        });
        let bus = zbus::fdo::DBusProxy::new(&this.connections.limited).await?;
        let mut owners = bus.receive_name_owner_changed_with_args(&[(0, SERVICE_NAME)]).await?;
        let deliver = this.deliver.clone();
        this.runtime.spawn(async move {
            while let Some(change) = owners.next().await {
                if let Ok(args) = change.args() {
                    deliver(Event::Daemon(DaemonEvent::OwnerChanged(args.new_owner().is_some())));
                }
            }
        });
        this.call(Call::Daemon(DaemonCall::Fetch));
        Ok(this)
    }

    /// Makes `call` on the tokio worker; its answer is delivered as an event. A change of a
    /// setting waits for the one asked before it.
    pub fn call(&self, call: Call) {
        if call.is_setting() {
            // Never refused: the task lasts while any clone of this connection does.
            let _ = self.settings.send(call);
            return;
        }
        let connections = self.connections.clone();
        let deliver = self.deliver.clone();
        self.runtime.spawn(async move {
            let event = call.run(&connections).await;
            deliver(event);
        });
    }

    /// The connections, for the parts of the window that call other services on the same bus.
    pub fn connections(&self) -> &Connections {
        &self.connections
    }

}

#[cfg(test)]
mod tests;
