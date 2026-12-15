use std::path::{Path, PathBuf};
use std::sync::Arc;

use konedrive_dbus::{ACCOUNTS_PATH, SERVICE_NAME};
use zbus::{fdo, Connection};

use crate::config::{ConfigStore, Paths};
use crate::account_folder::registry::Registry;
use crate::daemon::manager::{AccountManager, Options};

/// The daemon's accounts, on the bus.
pub struct Daemon {
    /// Held for the life of the process: dropping it drops the bus name and every object.
    pub connection: Connection,
    pub manager: Arc<AccountManager>,
    /// `config.toml.lock`, held for the life of the process: one daemon per configuration.
    _lock: nix::fcntl::Flock<std::fs::File>,
}

/// Takes `config.toml.lock` beside `config_file`, or refuses: another konedrived runs on this
/// configuration. Two daemons started at once — one by hand beside the D-Bus-activated one —
/// would otherwise mount the same folders and refresh the same tokens, each on its own.
fn lock_config(config_file: &Path) -> anyhow::Result<nix::fcntl::Flock<std::fs::File>> {
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = config_file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut name = config_file.as_os_str().to_owned();
    name.push(".lock");
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(&name)?;
    nix::fcntl::Flock::lock(file, nix::fcntl::FlockArg::LockExclusiveNonblock).map_err(|(_, e)| match e {
        nix::errno::Errno::EWOULDBLOCK => anyhow::anyhow!("another konedrived is running on {}", config_file.display()),
        other => anyhow::anyhow!("cannot lock {}: {other}", PathBuf::from(&name).display()),
    })
}

/// Starts the daemon's accounts on `builder`'s bus (`docs/design/accounts.md` §3.2):
///
/// 1. `config.toml` loaded, and keys of an older layout moved — refused while another
///    konedrived holds the bus name, or holds `config.toml.lock`, which is taken before the
///    file is read and kept for the life of the process;
/// 2. every account brought up: its session restored, and the folder `config.toml`
///    records for it taken up;
/// 3. `/org/konedrive/Accounts` and every account's object exported, and only then
///    `org.konedrive.Daemon` claimed; then the check for a newer release started (§13);
/// 4. every folder brought up: mounted, and its sync started; beside it, this
///    configuration's secrets deleted from the store not in use
///    ([`AccountManager::clear_store_not_in_use`]), then the refresh tokens no account owns
///    any more from the store in use ([`AccountManager::remove_unowned_tokens`]).
///
/// The connection answers calls from the moment it is there: see `connect`.
///
/// The caller starts the watchers of the machine's conditions.
pub async fn start(builder: zbus::connection::Builder<'_>, paths: Paths, options: Options) -> anyhow::Result<Daemon> {
    start_on(builder, paths, options, Registry::new()).await
}

/// [`start`], on a `registry` of the caller's.
pub async fn start_on(
    builder: zbus::connection::Builder<'_>,
    paths: Paths,
    options: Options,
    registry: Arc<Registry>,
) -> anyhow::Result<Daemon> {
    let connection = connect(builder).await?;
    if fdo::DBusProxy::new(&connection).await?.name_has_owner(SERVICE_NAME.try_into()?).await? {
        anyhow::bail!("{SERVICE_NAME} is running already");
    }
    let lock = lock_config(&paths.config_file)?;
    let config = Arc::new(ConfigStore::open(&paths));
    crate::config::migrate::move_hold_settings(&config);
    crate::config::migrate::move_client_id(&config);
    let manager = AccountManager::new(config, paths, options, registry, Some(connection.clone()));
    // Weak: a daemon that stops meanwhile is not kept for it.
    let taking = Arc::downgrade(&manager);
    tokio::spawn(async move {
        if let Some(manager) = taking.upgrade() {
            manager.take_proxy_password().await;
        }
    });
    manager.load().await;
    serve(&connection, &manager).await?;
    manager.start_release_check();
    // Weak: a daemon that stops meanwhile is not kept for it.
    let cleaning = Arc::downgrade(&manager);
    tokio::spawn(async move {
        if let Some(manager) = cleaning.upgrade() {
            // First: the directories of the accounts no one owns name what to delete there too.
            manager.clear_store_not_in_use().await;
            manager.remove_unowned_tokens().await;
        }
    });
    manager.resume_all().await;
    Ok(Daemon { connection, manager, _lock: lock })
}

/// The daemon's connection, with its object server listening before the first message is
/// read from the socket.
///
/// zbus starts the object server at the first `Connection::object_server()` and waits for
/// nothing: the server is a task that still has to subscribe to method calls, and a call
/// read from the socket before it has is dropped, with no reply and no error, so its caller
/// waits for ever. A connection built with an interface is the one case in which zbus has
/// the server listening before it starts reading. The `ObjectManager` of
/// `/org/konedrive/Accounts` is that interface: it is the first object [`serve`] used to
/// put there, and needs nothing the daemon has yet to load. Until [`serve`] has exported
/// the daemon's other interfaces and objects, a call for one of those is answered with
/// D-Bus's own "unknown" error.
async fn connect(builder: zbus::connection::Builder<'_>) -> zbus::Result<Connection> {
    builder.serve_at(ACCOUNTS_PATH, fdo::ObjectManager)?.build().await
}

/// Exports the manager and every account on `connection`, then claims `org.konedrive.Daemon`:
/// every object a client may call is there before the name is.
async fn serve(connection: &Connection, manager: &Arc<AccountManager>) -> zbus::Result<()> {
    manager.bus().serve(connection, manager).await?;
    for account in manager.accounts() {
        manager.export(connection, &account).await?;
    }
    connection.request_name(SERVICE_NAME).await
}
