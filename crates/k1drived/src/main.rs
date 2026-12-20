//! `k1drived`, the program: its arguments, its log, and the daemon from its start to its exit.
//! An error of its start (no session bus, the bus name taken, another k1drived on the
//! configuration) is one line of the log at `error`, and the exit status 1.
//!
//! **Tested without the rest**, as a process (`tests/daemon_program.rs`):
// test: an_unknown_argument_is_refused_with_the_usage
// test: a_start_that_fails_is_one_line_at_error

use std::sync::Arc;
use std::time::Duration;

use k1drived::account::secret::SecretStores;
use k1drived::daemon::manager::Options;
use k1drived::config::Paths;
use k1drived::cloud_service::ServiceEndpoints;
use k1drived::daemon::stop;
use k1drived::desktop::baloo::Baloo;
use futures_util::FutureExt;

const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);

const USAGE: &str = "Usage: k1drived [--version]\n";

fn main() -> std::process::ExitCode {
    // Before all else: a mount's helper is this program too, and nothing of the daemon.
    k1drived::mount::announcing_helper::run_if_asked();
    // First, before the runtime and its threads: what a burst of transfers frees goes back to
    // the system (`daemon::allocator`).
    let is_allocator_set = k1drived::daemon::allocator::map_large_allocations();
    match std::env::args().nth(1).as_deref() {
        None => {}
        Some("--version" | "-V") => {
            use k1drive_dbus::version::{line, COMMIT, VERSION};
            println!("{}", line("k1drived", VERSION, COMMIT));
            return std::process::ExitCode::SUCCESS;
        }
        Some(other) => {
            eprint!("k1drived: unknown argument {other}\n{USAGE}");
            return std::process::ExitCode::from(2);
        }
    }
    k1drive_logging::init();
    if !is_allocator_set {
        tracing::warn!("glibc did not take the threshold of mapped allocations: memory freed after a burst of transfers may stay with the daemon");
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            tracing::error!("the runtime did not start: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    // The daemon ends through `std::process::exit`; what comes back is the error its start ended
    // with: no session bus, the bus name taken, another k1drived on the configuration.
    let Err(error) = runtime.block_on(run());
    tracing::error!("{error:#}");
    std::process::ExitCode::FAILURE
}

/// The daemon, from its start to its exit.
async fn run() -> anyhow::Result<std::convert::Infallible> {
    // Before anything is sent: from now on SIGTERM and SIGINT stop the
    // daemon through `stop`, not by themselves.
    let mut signals = stop::Signals::install()?;
    let paths = Paths::from_xdg()?;
    let options = Options {
        endpoints: ServiceEndpoints::real(),
        // The Secret Service and the files: `config.toml` says which (`docs/design/accounts.md` §9).
        secret_stores: SecretStores::new(&paths),
        sign_in_timeout: SIGN_IN_TIMEOUT,
        // Keep KDE's Baloo indexer out of a fresh account's folder: the one
        // place that installs the real `balooctl6`.
        baloo: Baloo::default,
        thumbnails: Some(paths.thumbnails.clone()),
        drive: k1drived::daemon::manager::own_drive(),
        bus: Arc::new(k1drived::dbus::export::OnBus),
        proxy_environment: k1drive_proxy::system_proxy::ProxyEnvironment::of_process(),
        latest_release: k1drived::daemon::release_check::latest_release_address(),
    };
    // `config.toml` loaded, every account's folder taken up, every object exported, and
    // only then the bus name claimed: a D-Bus-activated client's first call is never answered from
    // stale state (`docs/design/accounts.md` §3.2). Held for the life of the process: dropping
    // the connection would drop the bus name and every object with it.
    // A stop before the daemon is up has nothing in flight to wait for.
    let daemon = tokio::select! {
        daemon = k1drived::daemon::startup::start(zbus::connection::Builder::session()?, paths, options) => daemon?,
        _ = signals.next() => {
            tracing::info!("stopped before the daemon was up");
            std::process::exit(0)
        }
    };
    let registry = Arc::clone(daemon.manager.registry());
    // Kept, each of them: one that is gone ends the daemon.
    let mut tasks = stop::Tasks::default();
    // Every account holds back by itself on a metered connection or on battery, as its
    // settings say (`conditions`). With no system bus it has nothing to follow, and ends.
    tasks.keep("the watcher of power and metering", stop::Need::WhileItCan, k1drived::conditions::watch(Arc::clone(&registry)));
    // Every account's folder is brought up to date the moment the network is back.
    tasks.keep("the network's watcher", stop::Need::WhileItCan, k1drived::conditions::network::watch(Arc::clone(&registry)));

    tracing::info!("k1drived ready");
    let connection = daemon.connection;
    // A signal stops the daemon; so does the end of a task it cannot work without, and then
    // it leaves with a failure, for systemd to start it again (`Restart=on-failure`).
    let code = match stop::stopped(signals.next(), &mut tasks).await {
        None => 0,
        Some(died) => {
            tracing::error!("{died}; stopping, to be started again");
            1
        }
    };
    // The stop (`daemon::stop`): every request in flight is cut at once, and nothing new is sent; then each folder
    // is closed. Read first, every folder there is: one whose end a second signal cuts still holds its lock.
    tracing::info!("stopping");
    let folders: Vec<std::path::PathBuf> = registry.accounts().iter().filter_map(|sync| sync.folder_lifecycle().folder_path()).collect();
    // One call per account: its sync is stopped, then its folder loses its mount and is locked.
    // The folders that got there are kept, for the desktop to be told.
    let ended: Arc<std::sync::Mutex<Vec<std::path::PathBuf>>> = Arc::default();
    let ending: Vec<_> = registry
        .accounts()
        .into_iter()
        .map(|sync| {
            let ended = Arc::clone(&ended);
            async move {
                if let Some(folder) = sync.folder_lifecycle().end_at_daemon_stop().await {
                    k1drived::panic::lock(&ended).push(folder);
                }
            }
        })
        .collect();
    match stop::wind_down(futures_util::future::join_all(ending).map(|_| ()), signals.next()).await {
        stop::Ended::Finished => tracing::info!("stopped"),
        stop::Ended::Again => tracing::warn!("stopped at once by a second signal"),
    }
    let ended: Vec<std::path::PathBuf> = std::mem::take(&mut *k1drived::panic::lock(&ended));
    // A folder whose end the second signal cut still has its mount: taken off here, detached, so that no exit leaves
    // a mount whose daemon is gone over a folder (`docs/design/mount.md` §8.2). Its write bits stay as the cut left
    // them until the next start gives them back (§8.4).
    let cut: Vec<std::path::PathBuf> = folders.into_iter().filter(|folder| !ended.contains(folder) && k1drived::mount::take_off_before_exit(folder)).collect();
    let ended = ended.into_iter().chain(cut);
    // Last: whoever showed a mount that is gone is told to read the folder on disk.
    for folder in ended {
        k1drived::desktop::dirnotify::read_again(&connection, k1drived::mount::list_directories(&folder)).await;
    }
    // Not through the runtime's drop, which would wait for blocking tasks.
    std::process::exit(code)
}
