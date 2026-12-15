//! Where the daemon's files are, and each account's.

use std::path::{Path, PathBuf};

use crate::config::AccountId;

/// Locations of the daemon's files. Tests point these into a temp dir.
#[derive(Debug, Clone)]
pub struct Paths {
    pub config_file: PathBuf,
    /// `$XDG_STATE_HOME/konedrive`: each account's state is in `accounts/<id>/` below it.
    pub state_dir: PathBuf,
    /// The freedesktop thumbnail cache, shared by every account (keyed by file URI).
    pub thumbnails: PathBuf,
}

/// Where one account's files are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountPaths {
    /// `accounts/<id>/` under the state directory: everything in it goes with the account.
    pub(crate) dir: PathBuf,
    /// Its cached name and quota.
    pub account_cache: PathBuf,
    /// Its tree store, activity log and conflicts.
    pub(crate) tree_db: PathBuf,
    /// Its folder, as `config.toml` records it: the start's clean-up gives the folder back
    /// once the account is gone from `config.toml` ([`folder_record`](super::folder_record)).
    pub(crate) folder_record: PathBuf,
}

/// The tree store's file. Not the name an older konedrive kept its store under: that one
/// described a folder of placeholders, and is never read.
pub(crate) const TREE_DB: &str = "fuse.sqlite";

/// The file of an account's folder record.
const FOLDER_RECORD: &str = "folder.toml";

impl Paths {
    /// Standard XDG locations for the current user.
    pub fn from_xdg() -> anyhow::Result<Self> {
        let config = dirs::config_dir().ok_or_else(|| anyhow::anyhow!("no XDG config directory"))?;
        let state = dirs::state_dir().ok_or_else(|| anyhow::anyhow!("no XDG state directory"))?;
        let cache = dirs::cache_dir().ok_or_else(|| anyhow::anyhow!("no XDG cache directory"))?;
        let state = state.join("konedrive");
        Ok(Self {
            config_file: config.join("konedrive").join("config.toml"),
            state_dir: state,
            thumbnails: cache.join("thumbnails"),
        })
    }

    /// Every file directly under `dir`.
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            config_file: dir.join("config.toml"),
            state_dir: dir.to_owned(),
            thumbnails: dir.join("thumbnails"),
        }
    }

    /// The files of account `id`. `None` unless `id` is an account id
    /// ([`AccountId::is_valid`]), so a hand-edited id never names a path outside
    /// `accounts/`.
    pub fn account(&self, id: &AccountId) -> Option<AccountPaths> {
        if !id.is_valid() {
            return None;
        }
        let dir = self.accounts_dir().join(id.as_str());
        Some(AccountPaths {
            account_cache: dir.join("account.json"),
            tree_db: dir.join(TREE_DB),
            folder_record: dir.join(FOLDER_RECORD),
            dir,
        })
    }

    /// The ids of the account directories there are, `accounts/<id>/`: those of the accounts
    /// this configuration has, and of those it had that left their directory behind. A name
    /// that is not an account id is not one of them; a directory that cannot be read has
    /// none. Blocking.
    pub(crate) fn account_directories(&self) -> Vec<AccountId> {
        let Ok(entries) = std::fs::read_dir(self.accounts_dir()) else { return Vec::new() };
        entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter_map(|entry| entry.file_name().to_str().map(AccountId::new))
            .filter(AccountId::is_valid)
            .collect()
    }

    /// `accounts/` under the state directory.
    fn accounts_dir(&self) -> PathBuf {
        self.state_dir.join("accounts")
    }
}
