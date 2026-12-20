//! The command line, and what it points at: the two token files and the daemon's `config.toml`.
//! Every flag is required, so a run cannot start by accident.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use clap::{Parser, ValueEnum};
use k1drived::config::{Config, DriveId};
use url::Url;

use crate::guard::Caps;
use crate::harness::{Options, GRAPH};

/// Checks, against OneDrive itself, what k1drive's uploads assume of the service. It writes,
/// so it runs only against a test account, and refuses to start unless every guard holds: the
/// drive both tokens reach is --graph-test-drive and is in write_test_drive_ids; it has less than
/// 1 GiB in use and fewer than 1000 items, unless --large-test-drive says it is a test account
/// that holds more; every write stays in the run's own folder under /k1drive-write-test/,
/// which the run makes and puts into the recycle bin at the end; at most 64 MiB per file,
/// 200 MiB and 500 requests per run. See docs/design/writes.md §8.1.
///
/// With --service google-drive it checks Google Drive's test account in the same way: the drive
/// is --google-test-drive, the id of its My Drive root; every write stays in the run's own folder
/// under k1drive-write-test in My Drive, which the run deletes at the end. The run signs in by
/// itself the first time. See docs/developing.md, "Google Drive's test account".
#[derive(Debug, Parser)]
#[command(name = "k1drive-write-test")]
pub struct Args {
    /// The service of the test account.
    #[arg(long, value_enum, default_value = "onedrive")]
    pub service: Service,
    /// The test account's drive id: GET /me/drive must answer it, and write_test_drive_ids must
    /// list it.
    #[arg(long, value_name = "ID", required_unless_present = "google_test_drive")]
    pub graph_test_drive: Option<String>,
    /// A 0600 file holding the token `k1drivectl dev export-access-token --read-write` wrote.
    #[arg(long, value_name = "FILE", required_unless_present = "google_test_drive")]
    pub graph_token: Option<PathBuf>,
    /// A 0600 file holding the token `k1drivectl dev export-access-token` wrote after the
    /// account was switched back to read-only. Required unless --only names checks that do not
    /// use it.
    #[arg(long, value_name = "FILE", required_unless_present_any(["only", "google_test_drive"]))]
    pub graph_read_only_token: Option<PathBuf>,
    /// The id of the Google test account's My Drive root: GET files/root must answer it, and
    /// write_test_drive_ids must list it.
    #[arg(long, value_name = "ID", required_if_eq("service", "google-drive"))]
    pub google_test_drive: Option<String>,
    /// A 0600 file: the JSON Google Cloud's console downloads for the test account's client of
    /// type "Desktop app".
    #[arg(long, value_name = "FILE", required_if_eq("service", "google-drive"))]
    pub google_client: Option<PathBuf>,
    /// The 0600 file the test account's refresh token is kept in: written by the first run, which
    /// signs in; read by the next. Deleted by hand when the measurements are done.
    #[arg(long, value_name = "FILE", required_if_eq("service", "google-drive"))]
    pub google_token: Option<PathBuf>,
    /// The daemon's config.toml, whose write_test_drive_ids must list --graph-test-drive.
    #[arg(long, value_name = "FILE")]
    pub daemon_config: PathBuf,
    /// The test account holds more than a test account usually does (1 GiB, 1000 items): its
    /// size is not checked. Every other guard holds as always; the drive must still be in
    /// write_test_drive_ids, and every write stays in the run folder.
    #[arg(long)]
    pub large_test_drive: bool,
    /// Run only these checks instead of all of them.
    #[arg(long, value_enum)]
    pub only: Option<Only>,
}

/// The service of the test account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Service {
    Onedrive,
    GoogleDrive,
}

/// A group of checks `--only` can pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Only {
    /// What an upload session's empty file looks like, what holds it, and what frees it.
    Placeholders,
    /// A write in the drive sends a notification on its Socket.IO endpoint (issue #54).
    Notifications,
    /// The restore of a file's earlier revision: its guard, its answer, and what it changes
    /// (issue #64).
    Revisions,
}

/// The run the arguments describe, or why it is refused.
pub fn options(args: &Args) -> Result<Options, String> {
    let (Some(drive), Some(token)) = (&args.graph_test_drive, &args.graph_token) else {
        return Err("--graph-test-drive and --graph-token name OneDrive's test account".into());
    };
    if args.graph_read_only_token.is_none() && args.only.is_none() {
        return Err("--graph-read-only-token is needed unless --only names checks that do not use it".into());
    }
    let token = read_token(token)?;
    let read_only_token = args.graph_read_only_token.as_deref().map(read_token).transpose()?;
    let config = read_config(&args.daemon_config)?;
    Ok(Options {
        upstream: Url::parse(GRAPH).expect("Graph's base"),
        token,
        read_only_token,
        test_drive: DriveId::new(drive.as_str()).ok_or("--graph-test-drive is empty")?,
        config,
        caps: Caps::default(),
        run_id: run_id(),
        delta_wait: Duration::from_secs(60),
        large: args.large_test_drive,
        only: args.only,
    })
}

/// The name of a run: its time and its process.
pub fn run_id() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    format!("run-{now}-{}", std::process::id())
}

/// A token file as `k1drivectl dev export-access-token` writes it: a private file
/// ([`read_private`]) holding one token.
pub fn read_token(path: &Path) -> Result<String, String> {
    let shown = path.display();
    let token = read_private(path)?;
    let token = token.trim();
    if token.is_empty() || token.contains(char::is_whitespace) {
        return Err(format!("{shown} does not hold one token"));
    }
    Ok(token.to_owned())
}

/// A file that holds a secret: a regular file, not a symlink, mode `0600`, owned by the user
/// running this.
pub fn read_private(path: &Path) -> Result<String, String> {
    use std::os::unix::fs::MetadataExt;
    let shown = path.display();
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{shown}: {e}"))?;
    if !meta.file_type().is_file() {
        return Err(format!("{shown} is not a regular file"));
    }
    if meta.mode() & 0o777 != 0o600 {
        return Err(format!("{shown} is mode {:03o}; a file holding a secret must be 0600", meta.mode() & 0o777));
    }
    // SAFETY: geteuid has no preconditions and cannot fail.
    if meta.uid() != unsafe { libc::geteuid() } {
        return Err(format!("{shown} is not the file of the user running this"));
    }
    std::fs::read_to_string(path).map_err(|e| format!("{shown}: {e}"))
}

/// The daemon's configuration, read as the daemon reads it (only for its
/// `write_test_drive_ids`).
pub fn read_config(path: &Path) -> Result<Config, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    toml::from_str(&text).map_err(|e| format!("{} is not a config.toml the daemon reads: {e}", path.display()))
}
