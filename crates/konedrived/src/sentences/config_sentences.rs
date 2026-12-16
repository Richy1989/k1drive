//! What is said of `config.toml` and of the accounts in it (`crate::config::config_trouble`),
//! and of a switch of the secret store (`Accounts.SetSecretStore`).

use std::fmt;

use crate::config::{AccountHold, ConfigTrouble, SecretStoreKind, SecretStoreSetting};
use crate::daemon::manager::SecretStoreSwitch;

/// `text` as one word of a shell command: as it is when it needs no quoting, in single quotes
/// otherwise; as `konedrivectl`'s own `shell_word` quotes, with an email's `@` as it is.
fn shell_word(text: &str) -> String {
    if !text.is_empty() && text.chars().all(|c| c.is_alphanumeric() || "._-+,:@".contains(c)) {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// What the store is called in a sentence.
fn store_name(kind: SecretStoreKind) -> &'static str {
    match kind {
        SecretStoreKind::SecretService => "the Secret Service",
        SecretStoreKind::Files => "files only you can read",
    }
}

impl fmt::Display for SecretStoreSwitch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.left == SecretStoreSetting::Known(self.kind) {
            return write!(f, "KOneDrive's secrets are kept in {} already.", store_name(self.kind));
        }
        write!(f, "KOneDrive's secrets are kept in {} from now on.", store_name(self.kind))?;
        match self.signed_out {
            0 => {}
            1 => write!(f, " The account is signed out: sign it in again with `konedrivectl login`.")?,
            _ => write!(f, " Every account is signed out: sign each in again with `konedrivectl --account <account> login`.")?,
        }
        if let Some(user) = &self.proxy_user {
            write!(
                f,
                " The manual proxy's password is given again with `konedrivectl settings proxy manual --user={}`; until then, connections go through it without one.",
                shell_word(user)
            )?;
        }
        // Only a store that was in use has secrets left behind.
        if let (Some(why), Some(left)) = (&self.left_behind, self.left.kind()) {
            write!(f, " The secrets in {} are not all deleted: {why}.", match left {
                SecretStoreKind::SecretService => "the Secret Service",
                SecretStoreKind::Files => "the files",
            })?;
        }
        Ok(())
    }
}

impl fmt::Display for AccountHold {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AccountHold::BadId { id } => write!(f, "its id {id:?} is not 12 lowercase hexadecimal characters"),
            AccountHold::SameId { other } => write!(f, "its id is also the id of {other:?}"),
            AccountHold::SameLabel { other } => write!(f, "its label is also the label of {other:?}"),
            AccountHold::SameDrive { other, service } => write!(f, "it is the same {} account as {other:?}", service.company()),
            AccountHold::NotGoogleRegistration => write!(
                f,
                "a Google Drive account signs in with the client ID of an OAuth client of Google's, ending in \
                 .apps.googleusercontent.com, and no tenant"
            ),
            AccountHold::SameRoot { other } => write!(f, "its folder has the root id of the folder of {other:?}"),
            AccountHold::NestedFolder { folder, other, other_folder } => write!(
                f,
                "its folder {} is, is inside, or contains the folder of {other:?}, {}",
                folder.display(),
                other_folder.display()
            ),
        }
    }
}

impl fmt::Display for ConfigTrouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigTrouble::Unreadable { detail } => write!(f, "{detail}"),
            ConfigTrouble::AccountNotLoaded { label, hold: Some(hold) } => write!(f, "the account {label:?} is not loaded: {hold}"),
            ConfigTrouble::AccountNotLoaded { label, hold: None } => {
                write!(f, "the account {label:?} is not loaded: its id repeats an earlier account's")
            }
            ConfigTrouble::AccountNotBuilt { label, detail } => write!(f, "the account {label:?} cannot be loaded: {detail}"),
            ConfigTrouble::HoldSettingsNotMoved { detail } => {
                write!(f, "moving the accounts' pause_on_metered and on_battery failed: {detail}")
            }
            ConfigTrouble::ClientIdNotMoved { detail } => write!(f, "moving the client_id of config.toml to its accounts failed: {detail}"),
            ConfigTrouble::UnknownSecretStore { value } => write!(
                f,
                "secret_store = {value:?} in config.toml is not known: choose the store your sign-ins are in: konedrivectl settings \
                 secret-store files on a machine without a desktop, or secret-service on a desktop"
            ),
        }
    }
}

#[cfg(test)]
mod tests;
