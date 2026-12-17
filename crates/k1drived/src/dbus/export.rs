use std::sync::Arc;

use async_trait::async_trait;
use k1drive_dbus::ACCOUNTS_PATH;
use tokio::task::JoinHandle;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::ObjectPath;
use zbus::Connection;

use crate::account::AccountService;
use crate::daemon::manager::{AccountManager, Bus};
use crate::dbus::accounts::{Accounts, AccountsSnapshot, PROPERTIES};
use crate::dbus::properties::PropertiesChangedSender;
use crate::dbus::files::Files;
use crate::account_folder::SyncService;
use crate::dbus::{ActivityLog, Conflicts, Folder, LocalScan, Transfers, UploadQueue};
use crate::dbus::signals::FolderSignals;

/// Serves one account's folder — `Folder`, `Transfers`, `UploadQueue`, `Conflicts`,
/// `LocalScan` and `ActivityLog` — at `path` and starts their signals; the tasks
/// that send them, to stop when the account goes.
///
/// At startup this runs before the bus name is claimed
/// (`crate::daemon::startup::serve`): a D-Bus-activated client calling an
/// interface attached after the name was claimed got `UnknownInterface`
/// from a daemon that was already on the bus. Nothing
/// that can fail, and nothing that can be slow, is left between the
/// interfaces and the name.
pub(crate) async fn export(
    connection: &Connection,
    path: &ObjectPath<'_>,
    service: Arc<SyncService>,
) -> zbus::Result<Vec<JoinHandle<()>>> {
    let server = connection.object_server();
    let signals = FolderSignals::follow(&service);
    server.at(path, Folder::new(Arc::clone(&service), signals.sent())).await?;
    server.at(path, Transfers::new(Arc::clone(&service))).await?;
    server.at(path, UploadQueue::new(Arc::clone(&service))).await?;
    server.at(path, Conflicts::new(Arc::clone(&service))).await?;
    server.at(path, LocalScan::new(Arc::clone(&service))).await?;
    server.at(path, ActivityLog::new(Arc::clone(&service))).await?;
    signals.start(connection, path).await
}

/// Takes one account's folder off the bus (`Accounts.Remove`, and an account whose adding
/// failed while putting it there): every interface, whatever the one before answered.
/// `partly`: see [`take_off`].
pub(crate) async fn unexport(connection: &Connection, path: &ObjectPath<'_>, partly: bool) -> zbus::Result<()> {
    all_taken_off([
        take_off::<ActivityLog>(connection, path, partly).await,
        take_off::<LocalScan>(connection, path, partly).await,
        take_off::<Conflicts>(connection, path, partly).await,
        take_off::<UploadQueue>(connection, path, partly).await,
        take_off::<Transfers>(connection, path, partly).await,
        take_off::<Folder>(connection, path, partly).await,
    ])
}

/// Takes the interface `I` off `path`. One that is not there is off, and no failure; it is
/// worth a warning unless `partly`, which the cleanup of an adding that failed part
/// of the way gives: on a removal every interface is there.
pub(crate) async fn take_off<I: zbus::object_server::Interface>(connection: &Connection, path: &ObjectPath<'_>, partly: bool) -> zbus::Result<()> {
    match connection.object_server().remove::<I, _>(path).await {
        Ok(_) => Ok(()),
        Err(zbus::Error::InterfaceNotFound) => {
            if !partly {
                tracing::warn!("{} was not on the bus at {path}", I::name());
            }
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// What taking several interfaces off the bus comes to: the first failure, after every one
/// was tried.
pub(crate) fn all_taken_off(taken: impl IntoIterator<Item = zbus::Result<()>>) -> zbus::Result<()> {
    taken.into_iter().find(Result::is_err).unwrap_or(Ok(()))
}

/// The daemon's objects on a bus: what the account manager and the startup are given
/// (`daemon::manager::Options::bus`).
pub struct OnBus;

#[async_trait]
impl Bus for OnBus {
    async fn serve(&self, connection: &Connection, manager: &Arc<AccountManager>) -> zbus::Result<()> {
        // The `ObjectManager` is there already: the connection is built with it
        // (`crate::daemon::startup::connect`).
        let server = connection.object_server();
        // Followed from before the interface is on the bus, and sent from what it said
        // then, so that no change is missed.
        let mut watch = manager.accounts_watch();
        let emitter = SignalEmitter::new(connection, ACCOUNTS_PATH)?.into_owned();
        let sent = Arc::new(PropertiesChangedSender::new(PROPERTIES, AccountsSnapshot::of(manager), emitter));
        server.at(ACCOUNTS_PATH, Accounts { manager: Arc::clone(manager), sent: Arc::clone(&sent) }).await?;
        server.at(ACCOUNTS_PATH, Files { manager: Arc::clone(manager) }).await?;
        // What `Accounts` says by itself, whoever changed it: weak, as a daemon that stops is
        // not kept for it.
        let followed = Arc::downgrade(manager);
        crate::task_start::task(async move {
            while watch.changed().await {
                let Some(manager) = followed.upgrade() else { return };
                sent.send_changed(|| AccountsSnapshot::of(&manager)).await;
            }
        });
        #[cfg(feature = "dev-tools")]
        server.at(ACCOUNTS_PATH, crate::dbus::dev_tools::DevTools { manager: Arc::clone(manager) }).await?;
        Ok(())
    }

    async fn export(&self, connection: &Connection, path: &ObjectPath<'_>, account: Arc<AccountService>, sync: Arc<SyncService>) -> zbus::Result<Vec<JoinHandle<()>>> {
        let account = crate::dbus::account::export(connection, path, account).await?;
        match export(connection, path, sync).await {
            Ok(mut signals) => {
                signals.push(account);
                Ok(signals)
            }
            Err(e) => {
                account.abort();
                Err(e)
            }
        }
    }

    async fn unexport(&self, connection: &Connection, path: &ObjectPath<'_>, partly: bool) -> zbus::Result<()> {
        all_taken_off([unexport(connection, path, partly).await, crate::dbus::account::unexport(connection, path, partly).await])
    }

    async fn sign_in_finished(&self, connection: &Connection, sign_in: u32, outcome: &str, message: &str, account: &ObjectPath<'_>, listed: bool) -> zbus::Result<()> {
        let accounts = connection.object_server().interface::<_, Accounts>(ACCOUNTS_PATH).await?;
        // The account is in `List` before anybody is told that it was added.
        if listed {
            accounts.get().await.send_changed().await;
        }
        Accounts::sign_in_finished(accounts.signal_emitter(), sign_in, outcome, message, account.clone()).await
    }
}
