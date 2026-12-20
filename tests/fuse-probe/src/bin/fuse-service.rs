//! The daemon's own service for one account, with a folder served through FUSE, over the fake
//! OneDrive: `fuse-service <state directory> [--onedrive <address> | --google-drive <address>
//! | --nextcloud <address>] [--read-write]`. It prints
//! `ready` and then takes one command a line on its input, answering each with
//! `done <line>: <what came of it>`.
//! SIGTERM stops it as it stops the daemon: it prints `stopped: <how the stop ended>` and exits.
//!
//! The fake OneDrive is the service's own, and takes its commands here
//! (`fuse_probe::fake_onedrive_commands`), unless `--onedrive` names one that runs as a process
//! of its own (`fake-onedrive`), which outlives a service that is killed. `--google-drive` names
//! a fake Google Drive, always a process of its own (`fake-google-drive`): the account's drive is
//! then Google Drive's. `--nextcloud` names a fake Nextcloud (`fake-nextcloud`) likewise.
//!
//! The account's mode is the one `config.toml` in the state directory records, read-only at
//! first; `--read-write` records read-write there before the folder comes up. The daemon's log
//! goes to the standard error, as the daemon writes it, `RUST_LOG` or its default filter.
//!
//! The folder's: `register <path>`, `forget`, `refresh`, `hydrate <path>`, `dehydrate <path>`,
//! `free-up <path>`, `free-up-space`, `pin <path>`, `unpin <path>`, `state <path>`,
//! `menu <path>`, `status`, `shared-folders` (the folders shared with the account: each its full
//! path, its access and its state), `activity`, `staged` (the downloads that never ended).
//!
//! The account's mode: `mode read-write`; `mode read-only`, the switch as the account makes it at
//! once (with nothing unsent, or forced): what is unsent stays in the folder, held, and is sent
//! when the account is read-write again; `mode read-only keep`, the mode the account runs in
//! turned alone, as a sign-out or a narrower grant turns it. The switch that waits for what is
//! unsent is the account's own (`AccountService`), which this program has none of.
//!
//! What is unsent: `upload-queue` (its entries), `upload-queue-status` (its counts), `not-uploaded`,
//! `conflicts`, `pause`, `resume`. What was removed in shared folders and waits for an answer:
//! `removals` (each shared folder's full path and the count), `delete-removed <path>`,
//! `restore-removed <path>`.

use std::path::{Path, PathBuf};

use std::sync::Arc;
use std::time::Duration;

use fuse_probe::fake_onedrive_commands::FakeOneDriveCommands;
use k1drive_onedrive::drive::{DriveClient, RetryPolicy};
use k1drive_oauth::token::StaticToken;
use k1drive_proxy::http_client::HttpClient;
use k1drived::account::state::{AccountSnapshot, SignInState, StateHandle};
use k1drived::account::AccountFolder;
use futures_util::FutureExt;
use k1drived::config::{ConfigError, DriveId, Mode};
use k1drived::daemon::stop;
use k1drived::account_folder::SyncService;
use k1drived::account_folder::testing;
use k1drived::account_folder::wiring::SyncPaths;
use k1drived::cloud_service::DriveConnection;
use tokio::io::{AsyncBufReadExt, BufReader};

fn main() {
    // As the daemon's `main`: the mount's helper is this program too.
    k1drived::mount::announcing_helper::run_if_asked();
    // As the daemon's `main`, before the runtime and its threads: what a burst of transfers frees
    // goes back to the system.
    k1drived::daemon::allocator::map_large_allocations();
    tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("a runtime").block_on(serve());
}

/// The service, from its start to its end.
async fn serve() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let state = PathBuf::from(arguments.first().expect("a state directory"));
    let onedrive_address = arguments.iter().position(|a| a == "--onedrive").map(|at| arguments[at + 1].clone());
    let google_drive_address = arguments.iter().position(|a| a == "--google-drive").map(|at| arguments[at + 1].clone());
    let nextcloud_address = arguments.iter().position(|a| a == "--nextcloud").map(|at| arguments[at + 1].clone());
    k1drive_logging::init();
    let mut own_onedrive = match (&onedrive_address, &google_drive_address, &nextcloud_address) {
        (None, None, None) => Some(FakeOneDriveCommands::start().await),
        _ => None,
    };
    let (connection, fake_drive) = match (&google_drive_address, &onedrive_address, &own_onedrive) {
        (Some(address), _, _) => (DriveConnection::new(k1drived::fake_google_drive::client_at(address)), k1drived::fake_google_drive::ROOT.to_owned()),
        (None, Some(address), _) => (DriveConnection::new(to_drive_client(address)), FAKE_DRIVE.to_owned()),
        (None, None, Some(onedrive)) => (DriveConnection::new(onedrive.graph().client()), FAKE_DRIVE.to_owned()),
        (None, None, None) => {
            let address = nextcloud_address.as_deref().expect("a cloud");
            (DriveConnection::new(k1drive_nextcloud::fake_nextcloud::client_at(address)), k1drive_nextcloud::fake_nextcloud::drive_at(address))
        }
    };
    let paths = SyncPaths { tree_db: state.join("fuse.sqlite"), thumbnails: None };
    // The folder is recorded in a `config.toml` that stays: a second run finds it there, as a
    // daemon started again does, and brings it up, in the mode recorded with it.
    let section = testing::make_account_section(&state.join("config.toml"));
    let record_mode = |mode: Mode| {
        let recorded = section.store().update_account(section.account_id(), |account| {
            account.mode = mode;
            account.drive_id = DriveId::new(fake_drive.as_str());
            Ok::<_, ConfigError>(())
        });
        recorded.expect("config.toml written");
    };
    if arguments.iter().any(|a| a == "--read-write") {
        record_mode(Mode::ReadWrite);
    }
    let mode = section.store().account(section.account_id()).map_or(Mode::ReadOnly, |account| account.mode);
    // What a read-write account needs to be allowed to write, besides `config.toml`: a sign-in that
    // allows changes, last seen to reach the drive recorded.
    let account = StateHandle::new(AccountSnapshot {
        state: SignInState::SignedIn,
        mode,
        granted_scopes: "Files.ReadWrite offline_access".into(),
        live_drive: fake_drive.as_str().into(),
        ..AccountSnapshot::default()
    });
    let service = testing::wiring().account(account.clone()).account_section(section.clone()).cloud(connection, paths).build();
    // The folder takes the account's mode before it is brought up, as the accounts manager
    // has it.
    service.folder_lifecycle().follow_mode(mode).await;
    service.folder_lifecycle().resume().await;
    // From now on SIGTERM stops the service as it stops the daemon (`k1drived`'s `main`): the one call of the
    // daemon's end for the account's folder.
    let mut signals = stop::Signals::install().expect("the handlers of the signals");
    println!("ready");
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    loop {
        let line = tokio::select! {
            _ = signals.next() => {
                let ended = stop::wind_down(service.folder_lifecycle().end_at_daemon_stop().map(drop), std::future::pending()).await;
                println!("stopped: {ended:?}");
                std::process::exit(0);
            }
            line = lines.next_line() => match line {
                Ok(Some(line)) => line,
                _ => break,
            },
        };
        let words: Vec<&str> = line.split_whitespace().collect();
        let said = |r: Result<String, String>| r.unwrap_or_else(|e| format!("refused: {e}"));
        let path = |p: &&str| Path::new(*p).to_owned();
        if let Some(onedrive) = &mut own_onedrive {
            if let Some(answer) = onedrive.answer(&words).await {
                println!("done {line}: {answer}");
                continue;
            }
        }
        let answer = match words.as_slice() {
            ["staged"] => format!("{:?}", testing::staged(&service).await),
            ["register", p] => said(service.folder_lifecycle().register_root(&path(p)).await.map(|()| "registered".into()).map_err(|e| e.to_string())),
            ["forget"] => said(service.folder_lifecycle().unregister_root().await.map(|()| "forgotten".into()).map_err(|e| e.to_string())),
            ["refresh"] => said(service.folder_lifecycle().refresh().await.map(|()| "refreshed".into()).map_err(|e| e.to_string())),
            ["hydrate", p] => said(service.file_calls().hydrate_now(&path(p)).await.map(|()| "downloaded".into()).map_err(|e| e.to_string())),
            ["dehydrate", p] => said(service.file_calls().dehydrate(&path(p)).await.map(|()| "freed".into()).map_err(|e| e.to_string())),
            ["free-up", p] => said(service.file_calls().free_up(&[path(p)]).await.map(|f| format!("{f:?}")).map_err(|e| e.to_string())),
            ["free-up-space"] => said(service.file_calls().free_up_space().await.map(|f| format!("{f:?}")).map_err(|e| e.to_string())),
            ["pin", p] => said(service.file_calls().pin(&[path(p)]).await.map(|n| format!("{n} pinned")).map_err(|e| e.to_string())),
            ["unpin", p] => said(service.file_calls().unpin(&[path(p)]).await.map(|n| format!("{n} unpinned")).map_err(|e| e.to_string())),
            ["state", p] => service.file_calls().item_state(&path(p)).await,
            ["menu", p] => {
                let part = service.file_calls().menu_part(&[path(p)]).await;
                format!("taken {:?}, free-up refused {:?}", part.taken, part.free_up_refused)
            }
            ["status"] => {
                let s = service.state().get();
                format!(
                    "state {:?}, listed {}, placed {}, pinned {}, local bytes {}, last checked {}, last error {:?}",
                    s.folder.root_state, s.cycle.items_listed, s.cycle.items_placed, s.local.pinned_count, s.local.local_bytes, s.cycle.last_checked > 0, k1drived::status::snapshot::published_error(&s)
                )
            }
            ["shared-folders"] => service.state().get().cycle.shared_folders.iter().map(|shared| format!("{} {} {}", shared.path, shared.access, shared.state)).collect::<Vec<_>>().join(" | "),
            ["activity"] => said(service.folder_activity().recent_activity(20).await.map(|recent| recent.iter().map(|e| format!("{e:?}")).collect::<Vec<_>>().join(" | ")).map_err(|e| e.to_string())),
            ["mode", "read-write"] => {
                record_mode(Mode::ReadWrite);
                follow(&service, &account, Mode::ReadWrite).await
            }
            // As the account makes its switch, at once (nothing unsent, or forced): `config.toml`, its state, and
            // then the folder told to hold what is unsent.
            ["mode", "read-only"] => {
                record_mode(Mode::ReadOnly);
                account.update(|snapshot| snapshot.mode = Mode::ReadOnly);
                service.folder_lifecycle().hold_unsent_changes().await;
                service.folder_lifecycle().mode().as_str().to_owned()
            }
            ["mode", "read-only", "keep"] => follow(&service, &account, Mode::ReadOnly).await,
            ["upload-queue"] => said(
                service
                    .unsynced_items()
                    .upload_queue(0)
                    .await
                    .map(|rows| rows.iter().map(|row| format!("{} {} {} {}", row.kind, row.path, row.state, row.reason).trim_end().to_owned()).collect::<Vec<_>>().join(" | "))
                    .map_err(|e| e.to_string()),
            ),
            ["upload-queue-status"] => {
                let upload_queue = service.state().get().upload_queue;
                format!("pending {}, blocked {}, note {:?}", upload_queue.pending_count, upload_queue.blocked_count, upload_queue.note)
            }
            ["removals"] => service.state().get().upload_queue.removals_to_confirm.iter().map(|removals| format!("{} {}", removals.path, removals.count)).collect::<Vec<_>>().join(" | "),
            ["delete-removed", p] => said(service.file_calls().delete_removed(&path(p)).await.map(|n| format!("{n} deleted")).map_err(|e| e.to_string())),
            ["restore-removed", p] => said(service.file_calls().restore_removed(&path(p)).await.map(|n| format!("{n} restored")).map_err(|e| e.to_string())),
            ["not-uploaded"] => said(
                service.unsynced_items().not_uploaded().await.map(|kept| kept.iter().map(|k| format!("{} {}", k.path, k.reason)).collect::<Vec<_>>().join(" | ")).map_err(|e| e.to_string()),
            ),
            ["conflicts"] => said(
                service
                    .folder_activity()
                    .conflicts()
                    .await
                    .map(|rows| rows.iter().map(|row| format!("{} {}", row.original, row.kept_copy)).collect::<Vec<_>>().join(" | "))
                    .map_err(|e| e.to_string()),
            ),
            ["pause"] => said(service.sync_settings().pause_syncing(0).await.map(|()| "paused".into()).map_err(|e| e.to_string())),
            ["resume"] => said(service.sync_settings().resume_syncing().await.map(|()| "resumed".into()).map_err(|e| e.to_string())),
            _ => "not a command".into(),
        };
        println!("done {line}: {answer}");
    }
}

/// The drive the fake OneDrive answers `GET /me/drive` with; a fake Google Drive's is its root's
/// id.
const FAKE_DRIVE: &str = "D";

/// The client of the fake OneDrive that listens at `address`, as the fake makes its own.
fn to_drive_client(address: &str) -> DriveClient {
    let base = url::Url::parse(&format!("{address}/")).expect("the fake OneDrive's address");
    DriveClient::new(base, Arc::new(StaticToken::new("T")), &HttpClient::direct())
        .with_retry(RetryPolicy { attempts: 2, default_wait: Duration::from_millis(5), max_wait: Duration::from_millis(20) })
}

/// The account runs in `mode` from now on, and its folder follows it; the mode the folder is
/// in afterwards.
async fn follow(service: &SyncService, account: &StateHandle, mode: Mode) -> String {
    account.update(|snapshot| snapshot.mode = mode);
    service.folder_lifecycle().follow_mode(mode).await;
    service.folder_lifecycle().mode().as_str().to_owned()
}
