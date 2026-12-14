use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use konedrive_dbus::{ACCOUNTS_PATH, SERVICE_NAME};
use zbus::{fdo, Connection};

use crate::config::{ConfigStore, Paths};
use crate::account::secret::Slot;
use crate::account_folder::registry::Registry;
use crate::daemon::manager::{AccountManager, Options};

/// How long the migration waits for the wallet to say whether version 1's refresh token is
/// there; a wallet that does not answer counts as "maybe".
const WALLET_CHECK: Duration = Duration::from_secs(10);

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
/// could otherwise both migrate version 1, each under an account id of its own, and the one
/// that loses the file would move the wallet's token into an account that is not there.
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
/// 1. `config.toml` loaded, a version-1 file migrated (§9) — refused while another
///    konedrived holds the bus name, since it could write version 1 over the result, or
///    holds `config.toml.lock`, which is taken before the file is read and kept for the
///    life of the process;
/// 2. the files of a migrated account moved, before anything opens them;
/// 3. every account brought up: its session restored, and the folder `config.toml`
///    records for it taken up;
/// 4. `/org/konedrive/Accounts` and every account's object exported, and only then
///    `org.konedrive.Daemon` claimed; then the check for a newer release started (§13);
/// 5. every folder brought up: mounted, and its sync started; beside it, the refresh tokens
///    no account owns any more deleted from the wallet
///    ([`AccountManager::remove_unowned_tokens`]).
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
    let wallet = Arc::clone(&options.wallet);
    let legacy_token = async move {
        // A wallet that does not answer, or answers with an error, counts as "maybe".
        !matches!(tokio::time::timeout(WALLET_CHECK, wallet.exists(&Slot::V1)).await, Ok(Ok(false)))
    };
    let config = Arc::new(ConfigStore::open(&paths, legacy_token).await);
    crate::config::migrate::finish_file_moves(&config, &paths);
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
