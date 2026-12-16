//! The one owner of `config.toml`: [`ConfigStore`].

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use konedrive_proxy::proxy_setting::ProxySetting;

use crate::config::atomic::write_atomic;
use crate::config::{
    check_label, AccountConfig, AccountId, AppRegistration, Config, ConfigTrouble, DriveId, Mode, OnBattery, Paths, RootConfig,
    SecretStoreKind, SecretStoreSetting, CONFIG_VERSION,
};

/// Why a [`ConfigStore`] call changed nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    /// `config.toml` cannot be read, or was written by a newer version: nothing is written
    /// over it (`Failed`).
    #[error("{0}")]
    Unreadable(String),
    /// It could not be written (`Failed`).
    #[error("{0}")]
    Write(String),
    /// No account has this id (`NoAccount`).
    #[error("there is no account {0:?}")]
    NoAccount(AccountId),
    /// A label [`check_label`] refuses, with the reason (`InvalidArgs`).
    #[error("{0}")]
    InvalidLabel(String),
    /// [`ConfigStore::record_drive`] of a drive another account of the service has; its label.
    #[error("this {} account is already connected as '{label}'", service.company())]
    DriveTaken { label: String, service: crate::cloud_service::CloudService },
}

/// What `config.toml` says about one account's writes, from one reading of the file: the
/// mode and the drive are never read at different times.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteStanding {
    /// The mode the user chose.
    pub(crate) mode: Mode,
    /// The drive recorded for the account; `None` for an account with no drive yet, which
    /// is read-only whatever its mode says.
    pub(crate) recorded_drive: Option<DriveId>,
    /// The account's service, whose scopes say whether a grant writes.
    pub(crate) service: crate::cloud_service::CloudService,
}

impl WriteStanding {
    /// Whether the file lets the account write: read-write chosen, and a drive recorded.
    pub(crate) fn allows_writes(&self) -> bool {
        self.mode == Mode::ReadWrite && self.recorded_drive.is_some()
    }
}

impl From<ConfigError> for String {
    fn from(error: ConfigError) -> Self {
        error.to_string()
    }
}

/// The one owner of `config.toml`. Every write goes through [`update`](Self::update), which
/// re-reads the file, applies the change and writes it atomically, holding one lock across
/// all three: two writers can no longer save over each other.
///
/// An unreadable file is never overwritten: the store is then *poisoned* for the life of
/// the process — it has no accounts, refuses every write, and says why in
/// [`last_error`](Self::last_error) (`Accounts.LastError`). A later start with the file
/// fixed loads it then.
///
/// The calls do blocking file I/O on a small file, as the single-account code did.
pub struct ConfigStore {
    file: PathBuf,
    inner: Mutex<Inner>,
}

struct Inner {
    /// As last read or written; empty while poisoned.
    config: Config,
    /// Why the file could not be loaded; `Some` means poisoned.
    poisoned: Option<String>,
    /// Trouble that belongs to no account: the poison, an account not loaded, or a move of
    /// keys that failed, in the order they came.
    troubles: Vec<ConfigTrouble>,
}

/// What `config.toml` holds; `None` for a missing file. A file without `config_version`, or
/// with version 1, is read as version 2: the keys version 2 does not know are ignored, and go
/// at the next write.
fn read(file: &Path) -> Result<Option<Config>, String> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{} cannot be read: {e}", file.display())),
    };
    let unreadable = |e: toml::de::Error| format!("{} cannot be read: {}", file.display(), e.message());
    let table: toml::Table = toml::from_str(&text).map_err(unreadable)?;
    match table.get("config_version") {
        None | Some(toml::Value::Integer(1 | 2)) => {
            let mut config: Config = toml::from_str(&text).map_err(unreadable)?;
            config.config_version = CONFIG_VERSION;
            config.drop_konedrive_client_ids();
            Ok(Some(config))
        }
        Some(toml::Value::Integer(n)) if *n > 2 => Err(format!(
            "{} was written by a newer version of konedrive (configuration version {n})",
            file.display()
        )),
        Some(other) => Err(format!("{} has a configuration version this konedrive does not know: {other}", file.display())),
    }
}

/// Writes `config` to `file` atomically.
pub(super) fn write_config(file: &Path, config: &Config) -> Result<(), ConfigError> {
    let failed = |e: &dyn std::fmt::Display| ConfigError::Write(format!("cannot save {}: {e}", file.display()));
    let text = toml::to_string(config).map_err(|e| failed(&e))?;
    write_atomic(file, text.as_bytes()).map_err(|e| failed(&e))
}

impl ConfigStore {
    /// Loads `paths.config_file` — first step of the daemon's start (`docs/design/accounts.md`
    /// §3.2). A missing file is an empty configuration and is not written.
    pub fn open(paths: &Paths) -> Self {
        let file = paths.config_file.clone();
        let (config, poisoned) = match read(&file).map(Option::unwrap_or_default) {
            Ok(config) => (config, None),
            Err(e) => {
                tracing::error!("{e}; no account is loaded, and the file is not written");
                (Config::default(), Some(e))
            }
        };
        for (account, held) in config.accounts.iter().zip(config.holds()) {
            if let Some(why) = held {
                tracing::warn!("{}: account {:?} is held: {why}", file.display(), account.label);
            }
        }
        if let SecretStoreSetting::Unknown(value) = &config.secret_store {
            tracing::error!("{}", ConfigTrouble::UnknownSecretStore { value: value.clone() });
        }
        let troubles = poisoned.iter().map(|detail| ConfigTrouble::Unreadable { detail: detail.clone() }).collect();
        Self { file, inner: Mutex::new(Inner { config, poisoned, troubles }) }
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A change that panicked wrote nothing and left `config` as it was.
        crate::panic::lock(&self.inner)
    }

    /// The configuration as last read or written; empty while poisoned. Held accounts are
    /// in it: see [`Config::holds`].
    pub fn snapshot(&self) -> Config {
        self.lock().config.clone()
    }

    pub fn account(&self, id: &AccountId) -> Option<AccountConfig> {
        self.lock().config.account(id).cloned()
    }

    /// Where the secrets are kept now ([`Config::secret_store`]).
    pub(crate) fn secret_store(&self) -> SecretStoreSetting {
        self.lock().config.secret_store.clone()
    }

    /// The app registration account `id` signs in with ([`Config::app_registration`]).
    pub(crate) fn app_registration(&self, id: &AccountId) -> AppRegistration {
        self.lock().config.app_registration(id)
    }

    pub(crate) fn is_poisoned(&self) -> bool {
        self.lock().poisoned.is_some()
    }

    /// `Accounts.LastError`: why the file could not be loaded, or which move of keys
    /// failed, and a `secret_store` this version does not know while the file has it. Empty
    /// when there is nothing.
    pub(crate) fn last_error(&self) -> String {
        let inner = self.lock();
        let unknown_store = match &inner.config.secret_store {
            SecretStoreSetting::Unknown(value) => Some(ConfigTrouble::UnknownSecretStore { value: value.clone() }),
            SecretStoreSetting::Known(_) => None,
        };
        inner.troubles.iter().chain(&unknown_store).map(ToString::to_string).collect::<Vec<_>>().join("; ")
    }

    /// Adds `trouble` to what `Accounts.LastError` says, and logs it.
    pub(crate) fn note_trouble(&self, trouble: ConfigTrouble) {
        tracing::error!("{trouble}");
        self.lock().troubles.push(trouble);
    }

    /// The one way to change `config.toml`: under the store's lock, re-reads the file,
    /// applies `change`, and writes the result atomically — or nothing, when `change`
    /// returns `Err` or changes nothing. Refused while poisoned, and when the file can no
    /// longer be read: what cannot be read is never overwritten. A missing file is an empty configuration. `change` runs under the lock,
    /// so a check and the write it allows are one step (the identity guard of §6.2).
    ///
    /// `secret_store` is not taken from the file: the running daemon's stays, and changes only
    /// through [`set_secret_store`](Self::set_secret_store), within the switch of
    /// `docs/design/accounts.md` §9. A file that says otherwise — edited meanwhile, or written
    /// by a switch whose write failed after the rename — is written back with the store in use.
    pub fn update<R, E: From<ConfigError>>(&self, change: impl FnOnce(&mut Config) -> Result<R, E>) -> Result<R, E> {
        let mut inner = self.lock();
        if let Some(why) = &inner.poisoned {
            return Err(ConfigError::Unreadable(format!("{why}; it is not written until konedrived starts with it readable")).into());
        }
        let mut config = read(&self.file).map_err(ConfigError::Unreadable)?.unwrap_or_default();
        config.secret_store = inner.config.secret_store.clone();
        let before = config.clone();
        let result = change(&mut config)?;
        if config != before {
            write_config(&self.file, &config)?;
        }
        inner.config = config;
        Ok(result)
    }

    /// Whether [`update`](Self::update) would write now, with nothing changed: `Err` says
    /// why not, as a write would be refused — poisoned, or a file that cannot be read now.
    pub fn check_writable(&self) -> Result<(), ConfigError> {
        self.update(|_| Ok(()))
    }

    /// [`update`](Self::update) of one account; `NoAccount` when there is none with `id`.
    pub fn update_account<R, E: From<ConfigError>>(
        &self,
        id: &AccountId,
        change: impl FnOnce(&mut AccountConfig) -> Result<R, E>,
    ) -> Result<R, E> {
        self.update(|config| match config.account_mut(id) {
            Some(account) => change(account),
            None => Err(ConfigError::NoAccount(id.clone()).into()),
        })
    }

    /// `Accounts.SetPauseOnMetered`'s write: one setting for every account.
    /// Keys of an account still left (a move whose write failed) are moved first, in the
    /// same write, so that a later start's move cannot undo the user's choice.
    pub fn set_pause_on_metered(&self, on: bool) -> Result<(), ConfigError> {
        self.update(|config| {
            config.take_old_hold_settings();
            config.pause_on_metered = Some(on);
            Ok(())
        })
    }

    /// `Accounts.SetOnBattery`'s write: one setting for every account.
    pub fn set_on_battery(&self, choice: OnBattery) -> Result<(), ConfigError> {
        self.update(|config| {
            config.take_old_hold_settings();
            config.on_battery = Some(choice.as_str().to_owned());
            Ok(())
        })
    }

    /// `Accounts.SetSecretStore`'s write: `secret_store`, where the secrets are kept from now
    /// on; the Secret Service is the key's absence. The one change of it
    /// ([`update`](Self::update)).
    pub fn set_secret_store(&self, kind: SecretStoreKind) -> Result<(), ConfigError> {
        self.update(|config| {
            config.secret_store = SecretStoreSetting::Known(kind);
            Ok(())
        })
    }

    /// `Accounts.SetProxy`'s and `Accounts.SetManualProxy`'s write: `proxy`, and for a manual
    /// proxy its address and its user name. `system` keeps both; `none` keeps the address and
    /// drops the user name. Never the password.
    pub fn set_proxy(&self, setting: &ProxySetting) -> Result<(), ConfigError> {
        self.update(|config| {
            config.proxy = Some(setting.choice().to_owned());
            match setting {
                ProxySetting::Manual(server) => {
                    config.proxy_address = Some(server.address.to_string());
                    config.proxy_user_name = server.login.as_ref().map(|login| login.user().to_owned());
                }
                ProxySetting::NoProxy => config.proxy_user_name = None,
                ProxySetting::System => {}
            }
            Ok(())
        })
    }

    /// A read-only account with no folder and no drive yet, after every
    /// other, under a fresh id.
    pub fn add_account(&self, label: &str) -> Result<AccountConfig, ConfigError> {
        self.update(|config| {
            let label = check_label(label, config, None).map_err(ConfigError::InvalidLabel)?;
            let id = AccountId::fresh(config.accounts.iter().map(|a| &a.id));
            let account = AccountConfig::new(id, label);
            config.accounts.push(account.clone());
            Ok(account)
        })
    }

    /// `Account.SetLabel`: returns the label as stored (trimmed).
    pub fn set_label(&self, id: &AccountId, label: &str) -> Result<String, ConfigError> {
        self.update(|config| {
            let label = check_label(label, config, Some(id)).map_err(ConfigError::InvalidLabel)?;
            let account = config.account_mut(id).ok_or_else(|| ConfigError::NoAccount(id.clone()))?;
            account.label = label.clone();
            Ok(label)
        })
    }

    /// Takes the account's section out of the file and returns it. Its files, token and
    /// folder are the caller's to deal with (`Accounts.Remove`).
    pub fn remove_account(&self, id: &AccountId) -> Result<AccountConfig, ConfigError> {
        self.update(|config| {
            let at = config.accounts.iter().position(|a| a.id == *id).ok_or_else(|| ConfigError::NoAccount(id.clone()))?;
            Ok(config.accounts.remove(at))
        })
    }

    /// The registration's record of the account's folder (`None`: forgotten). The drive
    /// stays: it is the account's, not the folder's.
    pub fn set_root(&self, id: &AccountId, root: Option<RootConfig>) -> Result<(), ConfigError> {
        self.update_account(id, |account| {
            account.root = root;
            Ok(())
        })
    }

    /// `config.toml` as it is *now*, read again: what a hand edit made since the daemon
    /// started (a mode changed, a drive added to `write_test_drive_ids`) counts. `None` for a store that is
    /// poisoned and a file that cannot be read now, which callers take as refusing writes.
    ///
    /// The file is read without the store's lock: every write replaces it in one step
    /// (`write_atomic`), so a reading is a whole file, the one before a write or the one after,
    /// and nobody who wants the last reading waits for the disk.
    pub fn current(&self) -> Option<Config> {
        if self.is_poisoned() {
            return None;
        }
        read(&self.file).ok().flatten()
    }

    /// What `config.toml` says *now* about account `id`'s writes: the file is read again, so
    /// a hand edit — the mode set back to read-only — counts at once, not at the next
    /// write. `None` for a store that is poisoned, a file that cannot be read now, and an
    /// account that is not there: callers take that as read-only, and the gate fails closed.
    pub fn write_standing(&self, id: &AccountId) -> Option<WriteStanding> {
        let config = self.current()?;
        let account = config.account(id)?;
        Some(WriteStanding { mode: account.mode, recorded_drive: account.drive_id.clone(), service: account.service })
    }

    /// Records `drive` as the account's drive when it has none yet, and returns the
    /// account's drive, which differs from `drive` when another was recorded before: the
    /// caller's same-account check (§6.1) compares them. Writes nothing when a drive is
    /// already recorded. Refused `DriveTaken` when another account has `drive`: a drive is
    /// one account (§6.2), whichever way it comes to be recorded.
    pub fn record_drive(&self, id: &AccountId, drive: &DriveId) -> Result<DriveId, ConfigError> {
        self.update(|config| {
            let mine = config.account(id).ok_or_else(|| ConfigError::NoAccount(id.clone()))?;
            if let Some(recorded) = &mine.drive_id {
                return Ok(recorded.clone());
            }
            if let Some(other) = config.find_account_with_drive(drive, Some(id)) {
                return Err(ConfigError::DriveTaken { label: other.label.clone(), service: mine.service });
            }
            config.account_mut(id).expect("found above").drive_id = Some(drive.clone());
            Ok(drive.clone())
        })
    }
}
