//! Version 1 of `config.toml`, and its migration to version 2 (`docs/design/accounts.md` §9).
//!
//! [`V1Config`] is the single-account file of before; only the migration reads it.

use std::future::Future;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::config::atomic::write_atomic;
use crate::config::store::write_config;
use crate::config::{
    AccountConfig, AccountId, AppRegistration, Config, ConfigError, ConfigStore, ConfigTrouble, DriveId, HoldSettings, Origin, Paths,
    RootConfig, CONFIG_VERSION, MIGRATED_LABEL,
};

/// `config.toml`, version 1: no `config_version`, one account, one folder. Only read.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct V1Config {
    #[serde(default)]
    pub(crate) client_id: String,
    /// The registered sync root, empty when none.
    #[serde(default)]
    pub(crate) sync_root: String,
    /// The root id the folder carried when it was registered. Empty in a
    /// config written before it existed; the folder's own
    /// `user.konedrive.root` stands in for it then.
    #[serde(default)]
    pub(crate) sync_root_id: String,
    /// What the folder shows: `"onedrive"` — listed from the
    /// signed-in drive — or `"local"`, a folder filled by hand, which is
    /// not brought up. A config written before this existed describes a
    /// local folder.
    #[serde(default = "local_source")]
    pub(crate) sync_root_source: String,
    /// Whether *this daemon* excluded the root from KDE's Baloo indexer
    /// — `false` when the folder was already excluded (the
    /// user's own doing, or a parent directory's), since a Forget must never
    /// take off an exclusion it did not add. Defaults to `false`, the safe
    /// side for a config written before this field existed: nothing is
    /// removed from Baloo's settings that this daemon cannot be sure it put
    /// there.
    #[serde(default)]
    pub(crate) sync_root_baloo_excluded: bool,
    /// The drive a cloud folder was listed from, recorded
    /// when its sync first learns it, so the check that the account signed
    /// in is still that drive's survives a tree store rebuilt empty.
    /// Empty until then, and in a
    /// config written before it existed. It goes with `sync_root_id`: a
    /// different root never inherits it.
    #[serde(default)]
    pub(crate) sync_root_drive_id: String,
}

fn local_source() -> String {
    "local".into()
}

/// Where the version-1 file is kept once migrated: `config.toml.v1`, the way back by hand.
pub(crate) fn v1_copy(config_file: &Path) -> PathBuf {
    with_suffix(config_file, ".v1")
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Whether `path` may exist: an error in finding out counts as yes.
fn present(path: &Path) -> bool {
    !matches!(path.try_exists(), Ok(false))
}

/// Version 1 as version 2 (`docs/design/accounts.md` §9, steps 2 and 3). Account #1 — `Personal`, read-only,
/// migrated, the folder's drive as its identity, both migration flags set, the folder when
/// there is one — when there is anything to carry over: a folder, the cached account or the
/// tree store at version 1's paths, or the version-1 refresh token in the wallet
/// (`legacy_token`, awaited only when nothing else says so), with the client ID of version 1.
/// Otherwise no account.
async fn to_v2(v1: V1Config, paths: &Paths, legacy_token: impl Future<Output = bool>) -> Config {
    let carry = !v1.sync_root.is_empty() || present(&paths.account_cache) || present(&paths.tree_db) || legacy_token.await;
    let root = (!v1.sync_root.is_empty()).then(|| RootConfig {
        path: PathBuf::from(&v1.sync_root),
        id: v1.sync_root_id,
        source: v1.sync_root_source,
        baloo_excluded: v1.sync_root_baloo_excluded,
    });
    // The client ID every sign-in went with, to `common`, goes to the account, unless it is
    // konedrive's own.
    let accounts = if carry {
        vec![AccountConfig {
            drive_id: DriveId::new(v1.sync_root_drive_id),
            client_id: AppRegistration::read(&v1.client_id, "").own_client_id().to_owned(),
            legacy_token: true,
            migrate_files: true,
            root,
            ..AccountConfig::new(AccountId::fresh([]), MIGRATED_LABEL, Origin::Migrated)
        }]
    } else {
        Vec::new()
    };
    Config { config_version: CONFIG_VERSION, accounts, ..Config::default() }
}

/// `docs/design/accounts.md` §9, step 4: `text` (the version-1 file) is copied to `config.toml.v1`, then version 2 is
/// written atomically — the commit point. Before it the old layout is untouched; after it,
/// [`finish_file_moves`] finishes the job. `Err` when either write failed.
pub(crate) async fn migrate(
    paths: &Paths,
    text: &str,
    v1: V1Config,
    legacy_token: impl Future<Output = bool>,
) -> Result<Config, String> {
    let file = &paths.config_file;
    let config = to_v2(v1, paths, legacy_token).await;
    let copy = v1_copy(file);
    write_atomic(&copy, text.as_bytes())
        .map_err(|e| format!("{} cannot be migrated: {} cannot be written: {e}", file.display(), copy.display()))?;
    write_config(file, &config).map_err(|e| format!("{} cannot be migrated: {e}", file.display()))?;
    match config.accounts.first() {
        Some(account) => tracing::info!(
            "{} migrated to version 2: its account is {:?} ({}); version 1 is kept in {}",
            file.display(),
            account.label,
            account.id,
            copy.display()
        ),
        None => tracing::info!("{} migrated to version 2, with no account to carry over", file.display()),
    }
    Ok(config)
}

/// How one file move went.
enum Moved {
    /// Moved, or nothing left to move.
    Done,
    /// Left where it is, as the design allows: what it holds is fetched again (the cached
    /// account) or rebuilt with one listing (the tree store).
    Left(String),
    /// An error nothing planned for: the step is tried again at the next start.
    Failed(String),
}

/// `docs/design/accounts.md` §9, at every start, after [`ConfigStore::open`] and before any account's services open
/// a file: for each account whose `migrate_files` is set, moves version 1's `account.json`
/// and the store into the account's own directory, then clears the flag. Every step is
/// idempotent — a source that is gone means the step is done — so a crash anywhere is
/// finished by the next start. A file that cannot be moved safely is left where it is and
/// logged. An unexpected error keeps the flag, for the next start to try again, and is
/// shown in [`ConfigStore::last_error`].
pub fn finish_file_moves(store: &ConfigStore, paths: &Paths) {
    for account in store.snapshot().accounts.into_iter().filter(|a| a.migrate_files) {
        // A hand-edited id names no directory; such an account is held anyway.
        let Some(to) = paths.account(&account.id) else { continue };
        let steps = match std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&to.dir) {
            Ok(()) => vec![move_file(&paths.account_cache, &to.account_cache), move_tree_store(&paths.tree_db, &to.tree_db)],
            Err(e) => vec![Moved::Failed(format!("{} cannot be created: {e}", to.dir.display()))],
        };
        let mut failed = Vec::new();
        for step in steps {
            match step {
                Moved::Done => {}
                Moved::Left(why) => tracing::warn!("{why}"),
                Moved::Failed(why) => failed.push(why),
            }
        }
        let done = if failed.is_empty() {
            store.update_account(&account.id, |a| {
                a.migrate_files = false;
                Ok::<_, ConfigError>(())
            })
        } else {
            Err(ConfigError::Write(failed.join("; ")))
        };
        if let Err(e) = done {
            store.note_trouble(ConfigTrouble::FilesNotMoved { label: account.label.clone(), detail: e.to_string() });
        }
    }
}

/// Once, at a start after [`ConfigStore::open`] and before the accounts are
/// loaded: an account's `pause_on_metered` and `on_battery` of before become the global keys,
/// and leave the accounts, the strictest value winning ([`Config::take_old_hold_settings`]).
/// Nothing is written when no account has either key, so a second start changes nothing, and
/// nothing is tried on an unreadable file (its trouble is already in
/// [`ConfigStore::last_error`]), as [`finish_file_moves`] does. A write that fails is logged
/// and shown in [`ConfigStore::last_error`]; the keys stay for the next start (or the next
/// `SetPauseOnMetered` / `SetOnBattery`), and the accounts run on the global keys meanwhile.
pub fn move_hold_settings(store: &ConfigStore) {
    if store.is_poisoned() {
        return;
    }
    let moved = store.update(|config| {
        // Nothing to move changes nothing, and `update` writes nothing then.
        Ok::<_, ConfigError>(config.take_old_hold_settings())
    });
    match moved {
        Ok(None) => {}
        Ok(Some(HoldSettings { pause_on_metered, on_battery })) => tracing::info!(
            "the accounts' pause_on_metered and on_battery moved to one setting for every account, the strictest: \
             pause_on_metered = {pause_on_metered}, on_battery = {:?}",
            on_battery.as_str()
        ),
        Err(e) => store.note_trouble(ConfigTrouble::HoldSettingsNotMoved { detail: e.to_string() }),
    }
}

/// Once, at a start after [`ConfigStore::open`] and before the accounts are loaded: the
/// top-level `client_id` of before, which every account signed in with, goes to every account
/// without one of its own, and leaves the file, in one write
/// ([`Config::take_old_client_id`]). Every file written before holds the key, mostly empty, so
/// the first start writes each once. Nothing is written when there is no key, so a second
/// start changes nothing, and nothing is tried on an unreadable file, as
/// [`move_hold_settings`] does. A write that fails is logged and shown in
/// [`ConfigStore::last_error`]; the key stays for the next start, and the accounts sign in with
/// it meanwhile ([`Config::app_registration`]).
pub fn move_client_id(store: &ConfigStore) {
    if store.is_poisoned() {
        return;
    }
    let moved = store.update(|config| Ok::<_, ConfigError>(config.take_old_client_id().map(|key| (key, config.accounts.len()))));
    match moved {
        Ok(None) => {}
        Ok(Some((key, _))) if AppRegistration::read(&key, "") == AppRegistration::KOneDrive => {
            tracing::info!("config.toml: the top-level client_id {key:?}, konedrive's own registration, is dropped")
        }
        Ok(Some((key, 0))) => tracing::info!("config.toml: the top-level client_id {key:?} is dropped: no account signed in with it"),
        Ok(Some((key, _))) => {
            tracing::info!("config.toml: the top-level client_id {key:?} moved to every account without one of its own")
        }
        Err(e) => store.note_trouble(ConfigTrouble::ClientIdNotMoved { detail: e.to_string() }),
    }
}

fn move_file(from: &Path, to: &Path) -> Moved {
    if !present(from) {
        return Moved::Done;
    }
    if present(to) {
        return Moved::Left(format!("{} is left where it is: {} exists already", from.display(), to.display()));
    }
    match std::fs::rename(from, to) {
        Ok(()) => Moved::Done,
        Err(e) => Moved::Failed(format!("{} cannot be moved to {}: {e}", from.display(), to.display())),
    }
}

/// Moves the tree store only as one file: opened and closed once, so the last connection's
/// close checkpoints the write-ahead log into the database and removes it. A database moved
/// without its log would lose what was committed to the log alone, so one whose log survives
/// the close — another process has it open — is left where it is.
fn move_tree_store(from: &Path, to: &Path) -> Moved {
    if !present(from) {
        return Moved::Done;
    }
    if present(to) {
        return Moved::Left(format!(
            "{} is left where it is: {} exists already; the account rebuilds its tree with a listing",
            from.display(),
            to.display()
        ));
    }
    let closed = rusqlite::Connection::open_with_flags(from, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE).and_then(|db| {
        db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        db.close().map_err(|(_, e)| e)
    });
    let left = |why: String| {
        Moved::Left(format!("{} is left where it is: {why}; the account rebuilds its tree with a listing", from.display()))
    };
    if let Err(e) = closed {
        return left(format!("it cannot be opened ({e})"));
    }
    if present(&with_suffix(from, "-wal")) {
        return left("its write-ahead log is still there after closing it; another process may have it open".into());
    }
    if let Err(e) = std::fs::rename(from, to) {
        return Moved::Failed(format!("{} cannot be moved to {}: {e}", from.display(), to.display()));
    }
    let shm = with_suffix(from, "-shm");
    if let Err(e) = std::fs::remove_file(&shm) {
        if e.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!("cannot remove {}: {e}", shm.display());
        }
    }
    Moved::Done
}

#[cfg(test)]
mod tests;
