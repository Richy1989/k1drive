//! The secrets as files, for a machine without a desktop, whose session bus has no Secret
//! Service (`docs/design/accounts.md` §9): each secret is a file of its own, of mode `0600`, in
//! a directory of mode `0700`, which only the user and root read. `config.toml`'s
//! `secret_store = "files"` chooses it.
//!
//! - An account's refresh token is `accounts/<id>/refresh-token` under the state directory, and
//!   goes with that directory when the account is removed.
//! - The manual proxy's password is `proxy-passwords/<key>` under the state directory, one file for
//!   each login: `<key>` is the SHA-256 of its address and user name, so a password is only ever
//!   given to the proxy and the user it was given for. Two logins can be kept at once while the
//!   proxy changes (`daemon::manager::manual_proxy`).
//!
//! A file is written through a temporary file beside it and a rename (`config::write_atomic`):
//! a crash leaves the secret before the write or the one after, never part of one. A temporary
//! file a crash left goes with the next write or delete of its secret. One write at a time in
//! the process ([`WRITING`]): two writes of one secret, a sign-in's and a refresh's, would
//! share its temporary file.
//!
//! test: a_secret_is_a_file_only_its_user_reads
//! test: an_accounts_token_is_in_its_directory
//! test: each_proxy_login_has_a_file_of_its_own
//! test: a_delete_takes_a_temporary_file_a_crash_left
//! test: writes_of_one_secret_at_once_leave_one_of_them_whole
//! test: every_proxy_password_goes_and_the_tokens_stay

use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use async_trait::async_trait;
use sha2::{Digest, Sha256};

use crate::account::secret::{SecretError, SecretId, SecretStore};
use crate::config::{write_atomic, Paths};

/// An account's refresh token, in its directory.
const REFRESH_TOKEN: &str = "refresh-token";

/// The client secret of an account's own app registration, in its directory.
const CLIENT_SECRET: &str = "client-secret";

/// The directory of the manual proxy's passwords, in the state directory.
const PROXY_PASSWORDS: &str = "proxy-passwords";

/// Held across each write, so that no two writes share a secret's temporary file. Never
/// across an `.await`: the write is synchronous.
static WRITING: Mutex<()> = Mutex::new(());

/// The secrets as files under the state directory.
pub struct SecretFileStore {
    paths: Paths,
}

impl SecretFileStore {
    pub fn new(paths: &Paths) -> Self {
        Self { paths: paths.clone() }
    }

    /// The file of `slot`'s secret. `None` for an account id that names no directory of an
    /// account ([`Paths::account`]).
    fn file(&self, slot: &SecretId) -> Option<PathBuf> {
        match slot {
            SecretId::AccountToken(id) => self.paths.account(id).map(|account| account.dir.join(REFRESH_TOKEN)),
            SecretId::AccountClientSecret(id) => self.paths.account(id).map(|account| account.dir.join(CLIENT_SECRET)),
            SecretId::ProxyPassword { address, user } => {
                let mut key = Sha256::new();
                // The address's length first, so that no other address and user name give the
                // same bytes.
                key.update((address.len() as u64).to_le_bytes());
                key.update(address.as_bytes());
                key.update(user.as_bytes());
                let key: String = key.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
                Some(self.proxy_passwords().join(key))
            }
        }
    }

    fn proxy_passwords(&self) -> PathBuf {
        self.paths.state_dir.join(PROXY_PASSWORDS)
    }
}

/// The temporary file `write_atomic` writes `file` through.
fn temporary(file: &Path) -> PathBuf {
    file.with_extension("tmp")
}

fn other(error: impl std::fmt::Display) -> SecretError {
    SecretError::Other(error.to_string())
}

/// Removes `file`; one that is not there is removed already.
fn remove(file: &Path) -> Result<(), SecretError> {
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(other(format!("cannot remove {}: {e}", file.display()))),
        _ => Ok(()),
    }
}

#[async_trait]
impl SecretStore for SecretFileStore {
    async fn exists(&self, slot: &SecretId) -> Result<bool, SecretError> {
        Ok(self.file(slot).is_some_and(|file| file.is_file()))
    }

    async fn load(&self, slot: &SecretId) -> Result<Option<String>, SecretError> {
        let Some(file) = self.file(slot) else { return Ok(None) };
        match std::fs::read_to_string(&file) {
            Ok(secret) => Ok(Some(secret)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(other(format!("cannot read {}: {e}", file.display()))),
        }
    }

    /// The label is a Secret Service item's: a file has none.
    async fn store(&self, slot: &SecretId, _label: &str, secret: &str) -> Result<(), SecretError> {
        let file = self.file(slot).ok_or_else(|| other(format!("{slot:?} names no account's directory")))?;
        // The directory is made private before the file is written in it: an account's has
        // mode 0700 already, and the proxy's passwords' is made so here.
        if let Some(directory) = file.parent() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(directory)
                .map_err(|e| other(format!("cannot create {}: {e}", directory.display())))?;
        }
        let _writing = crate::panic::lock(&WRITING);
        write_atomic(&file, secret.as_bytes()).map_err(|e| other(format!("cannot write {}: {e}", file.display())))
    }

    async fn delete(&self, slot: &SecretId) -> Result<(), SecretError> {
        let Some(file) = self.file(slot) else { return Ok(()) };
        remove(&temporary(&file))?;
        remove(&file)
    }

    /// The same as [`delete`](Self::delete): a file asks nobody.
    async fn delete_while_open(&self, slot: &SecretId) -> Result<(), SecretError> {
        self.delete(slot).await
    }

    /// Every file in the directory of the proxy's passwords, a temporary one a crash left
    /// too: the state directory is this configuration's alone.
    async fn delete_every_proxy_password(&self) -> Result<(), SecretError> {
        let directory = self.proxy_passwords();
        let unreadable = |e: std::io::Error| other(format!("cannot read {}: {e}", directory.display()));
        let entries = match std::fs::read_dir(&directory) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            entries => entries.map_err(unreadable)?,
        };
        for entry in entries {
            remove(&entry.map_err(unreadable)?.path())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
