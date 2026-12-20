//! Where the secrets are kept, and the switch to the other store (`Accounts.SetSecretStore`,
//! `docs/design/accounts.md` §9). Nothing moves from one store to the other: the secrets of
//! this configuration are deleted from the store left, every account is signed out, and the
//! manual proxy's password is asked for again. The store not in use holds none of them: a
//! switch clears the store it goes to first, and every start clears the store not in use —
//! the files of everything, the Secret Service, which other configurations share, of the
//! accounts' tokens. While `config.toml` names a store this version does not know, neither
//! store is read or cleared, until a switch names one.

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::manual_proxy::password_slot;
use super::unowned_tokens::STORE_ANSWER;
use super::{AccountManager, ManagerError, ProxyConfiguration};
use crate::account::secret::{no_password_in_files, SecretError, SecretId, SecretStore};
use crate::config::{AccountId, SecretStoreKind, SecretStoreSetting};

/// What a switch of the secret store did; its sentence is `Accounts.SetSecretStore`'s reply
/// and the journal's (`crate::sentences`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretStoreSwitch {
    /// The store the secrets were kept in, or a value of `config.toml` this version does not
    /// know.
    pub left: SecretStoreSetting,
    /// The store they are kept in from now on; the same as `left` when nothing changed.
    pub kind: SecretStoreKind,
    /// How many accounts were signed out: each signs in again.
    pub signed_out: usize,
    /// The user name of the manual proxy's login, whose password is given again.
    pub proxy_user: Option<String>,
    /// Why the store left still holds secrets: it did not delete them all.
    pub left_behind: Option<String>,
}

impl AccountManager {
    /// Where the secrets are kept now (`Accounts.SecretStore`).
    pub fn secret_store_setting(&self) -> SecretStoreSetting {
        self.config.secret_store()
    }

    /// The store `config.toml` names now.
    pub(super) fn secret_store(&self) -> Arc<dyn SecretStore> {
        self.config.secret_store().open(&self.options.secret_stores)
    }

    /// `Accounts.SetSecretStore`: `secret-service` or `files`; refused `InvalidArgs`
    /// otherwise. The same store changes nothing. To the files it is refused `Failed` while there is
    /// an account whose secret is a password (`no_password_in_files`). Another, in this order, under `changing`:
    ///
    /// 1. the store it goes to asked whether it answers, then the secrets of this configuration
    ///    deleted from it, which an earlier switch may have left there
    ///    ([`delete_secrets`](Self::delete_secrets)), so that it starts clean. A store that
    ///    does not answer — a Secret Service that is not there, whatever there is to delete —
    ///    or does not delete them refuses the switch `Failed`, and nothing changes;
    /// 2. every account signed out here, its token left in the store
    ///    ([`sign_out_here`](crate::account::AccountService::sign_out_here)): a sign-out
    ///    that asks no store cannot fail, and a token being refreshed meanwhile is stored
    ///    first, in the store left. Each stays held, no sign-in stored and no refresh started,
    ///    until step 3 is done;
    /// 3. written to `config.toml`: every secret goes to the new store from now on, and a
    ///    password the start is still reading is not taken. A write that fails leaves the
    ///    accounts signed out, their tokens where they were;
    /// 4. the manual proxy gone through without its password, as at a start before the
    ///    password is taken;
    /// 5. the secrets of this configuration deleted from the store left; what is not deleted,
    ///    the reply says, and the next start tries again ([`clear_store_not_in_use`](Self::clear_store_not_in_use)).
    ///
    /// From a value this version does not know, no store was in use and no secret was read:
    /// the store it goes to is asked whether it answers, and refuses the switch as in step 1;
    /// then it is written, none is cleared and no account signed out, and the accounts and the
    /// proxy's password are read from the store named, as at a start.
    pub(crate) async fn set_secret_store(&self, asked: &str) -> Result<SecretStoreSwitch, ManagerError> {
        let kind = SecretStoreKind::parse(asked)
            .ok_or_else(|| ManagerError::InvalidArgs(format!("{asked:?} is neither secret-service nor files")))?;
        let changing = self.changing.lock().await;
        let setting = self.config.secret_store();
        let mut switch = SecretStoreSwitch { left: setting.clone(), kind, signed_out: 0, proxy_user: None, left_behind: None };
        if setting == SecretStoreSetting::Known(kind) {
            return Ok(switch);
        }
        if kind == SecretStoreKind::Files {
            if let Some(account) = self.config.snapshot().accounts.iter().find(|account| account.service.signs_in_with_password()) {
                return Err(ManagerError::Failed(format!("{}; nothing changed", no_password_in_files(account.service))));
            }
        }
        answered(kind.open(&self.options.secret_stores).answers()).await.map_err(|e| not_switched(kind, e))?;
        let Some(left) = setting.kind() else {
            self.config.set_secret_store(kind)?;
            self.secret_store_switches.fetch_add(1, Ordering::SeqCst);
            for account in self.accounts() {
                account.account.startup().await;
            }
            drop(changing);
            self.take_proxy_password().await;
            tracing::info!("{switch}");
            return Ok(switch);
        };
        let secrets = self.own_secrets();
        self.delete_secrets(kind, &secrets).await.map_err(|e| not_switched(kind, e))?;
        let accounts = self.accounts();
        let mut held = Vec::with_capacity(accounts.len());
        for account in &accounts {
            held.push(account.account.sign_out_here().await);
        }
        switch.signed_out = held.len();
        self.config.set_secret_store(kind)?;
        self.secret_store_switches.fetch_add(1, Ordering::SeqCst);
        // The accounts that waited for the store left are signed out: none waits any more.
        self.secret_store_awaited.send_replace(None);
        drop(held);
        let snapshot = self.config.snapshot();
        let manual = snapshot.kept_manual_proxy();
        switch.proxy_user = manual.as_ref().and_then(|server| server.login.as_ref()).map(|login| login.user().to_owned());
        self.apply_proxy_configuration(ProxyConfiguration { setting: snapshot.proxy(), manual });
        switch.left_behind = self.delete_secrets(left, &secrets).await.err().map(|e| why_not_deleted(&e));
        if switch.left_behind.is_some() {
            tracing::warn!("{switch}");
        } else {
            tracing::info!("{switch}");
        }
        Ok(switch)
    }

    /// The start's clean-up of the store not in use: this configuration's secrets that a
    /// switch could not delete from the store it left, or that a stop in the middle of one
    /// left there, are deleted now ([`delete_secrets`](Self::delete_secrets)), under
    /// `changing`. From the files, which are this configuration's alone, everything goes; from
    /// the Secret Service, which others share, only the accounts' tokens, whose ids are this
    /// configuration's: a proxy password there may be another configuration's with the same
    /// login, and only a switch, which knows it was this one's, deletes it. A store that is
    /// not there, as the Secret Service on a machine without a desktop, is passed by quietly;
    /// a locked one waits for a start that finds it open. Nothing is touched while
    /// `config.toml` is missing, cannot be read or is poisoned, or names a store this version
    /// does not know.
    pub async fn clear_store_not_in_use(&self) {
        let _changing = self.changing.lock().await;
        if self.config.current().is_none() {
            return;
        }
        let Some(unused) = self.config.secret_store().kind().map(SecretStoreKind::other) else { return };
        let secrets = match unused {
            SecretStoreKind::Files => self.own_secrets(),
            SecretStoreKind::SecretService => self.own_tokens().collect(),
        };
        match self.delete_secrets(unused, &secrets).await {
            Ok(()) | Err(SecretError::Unavailable(_)) => {}
            Err(SecretError::Locked) => {
                tracing::info!("{} is locked: what it keeps of K1Drive's is deleted at a start that finds it open", store_name(unused))
            }
            Err(e) => tracing::warn!("cannot delete what {} keeps of K1Drive's: {e}; it is tried again at the next start", store_name(unused)),
        }
    }

    /// Deletes account `id`'s token and its app registration's secret from the store not in
    /// use, where a switch may have left them: `Accounts.Remove` and the start's clean-up of
    /// the tokens no account owns delete them from both stores, and keep the account's
    /// directory, the record by which a start finds them, until they are gone from both
    /// (`docs/design/accounts.md` §4.4). A store that is not there has none. No unlock is
    /// asked and no prompt shown, and each delete waits at most [`STORE_ANSWER`]. `Err` says
    /// which store keeps one, and why.
    pub(super) async fn delete_token_from_store_not_in_use(&self, id: &AccountId) -> Result<(), String> {
        let Some(unused) = self.config.secret_store().kind().map(SecretStoreKind::other) else {
            return Err("config.toml names no store this version knows".to_owned());
        };
        let store = unused.open(&self.options.secret_stores);
        for secret in SecretId::of_account(id) {
            match answered(store.delete_while_open(&secret)).await {
                Ok(()) | Err(SecretError::Unavailable(_)) => {}
                Err(e) => return Err(format!("{} keeps it: {e}", store_name(unused))),
            }
        }
        Ok(())
    }

    /// The secrets this configuration keeps, by name: its accounts' tokens
    /// ([`own_tokens`](Self::own_tokens)) and the manual proxy's password.
    fn own_secrets(&self) -> Vec<SecretId> {
        let proxy_password = self.config.snapshot().kept_manual_proxy().as_ref().and_then(password_slot);
        self.own_tokens().chain(proxy_password).collect()
    }

    /// The token and the app registration's secret of every account this configuration runs,
    /// `config.toml` has or a directory is kept of.
    fn own_tokens(&self) -> impl Iterator<Item = SecretId> {
        let mut accounts: BTreeSet<AccountId> = self.paths.account_directories().into_iter().collect();
        accounts.extend(self.accounts().iter().map(|account| account.id.clone()));
        accounts.extend(self.config.snapshot().accounts.iter().map(|account| account.id.clone()));
        accounts.into_iter().flat_map(|id| SecretId::of_account(&id))
    }

    /// Deletes `secrets` from the store of `kind`, by name, never searched for: another
    /// configuration's daemon may keep its own in the same Secret Service. From the files,
    /// which are this configuration's alone, every proxy password goes as well, of whatever
    /// login. No unlock is asked and no prompt shown, and each delete waits at most
    /// [`STORE_ANSWER`]; the first not done ends it, and is why the rest stay.
    async fn delete_secrets(&self, kind: SecretStoreKind, secrets: &[SecretId]) -> Result<(), SecretError> {
        let store = kind.open(&self.options.secret_stores);
        for secret in secrets {
            answered(store.delete_while_open(secret)).await?;
        }
        if kind == SecretStoreKind::Files {
            answered(store.delete_every_proxy_password()).await?;
        }
        Ok(())
    }
}

/// The refusal of a switch to the store of `kind`, which does not answer or is not cleared
/// first (`e`): nothing changed.
fn not_switched(kind: SecretStoreKind, e: SecretError) -> ManagerError {
    match e {
        SecretError::Unavailable(_) => ManagerError::Failed("no Secret Service answers on the session bus; nothing changed".to_owned()),
        e => ManagerError::Failed(format!("cannot clear {} of K1Drive's secrets from before: {e}; nothing changed", store_name(kind))),
    }
}

/// The store's answer to `call`, or [`SecretError::Other`] when none comes within
/// [`STORE_ANSWER`].
async fn answered(call: impl std::future::Future<Output = Result<(), SecretError>>) -> Result<(), SecretError> {
    tokio::time::timeout(STORE_ANSWER, call)
        .await
        .unwrap_or_else(|_| Err(SecretError::Other(format!("it did not answer in {} s", STORE_ANSWER.as_secs()))))
}

/// The store, as the journal and a refusal name it.
fn store_name(kind: SecretStoreKind) -> &'static str {
    match kind {
        SecretStoreKind::SecretService => "the Secret Service",
        SecretStoreKind::Files => "the files of the secrets",
    }
}

/// Why a store did not delete what it was asked to, as the reply says it.
fn why_not_deleted(error: &SecretError) -> String {
    match error {
        SecretError::Unavailable(_) => "no Secret Service answers on the session bus".to_owned(),
        other => other.to_string(),
    }
}
