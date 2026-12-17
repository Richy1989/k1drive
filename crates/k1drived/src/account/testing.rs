//! Test support for the account, also for the tests of the daemon, of `k1drivectl` and the
//! VM suite: a secret store in memory, and one account with no accounts manager around it. Built
//! only under the crate's own tests and the `testing` feature; no build that ships has it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use k1drive_proxy::http_client::HttpClient;

use crate::account::secret::{Missing, RefreshTokenStore, SecretError, SecretId, SecretStore, SecretStores};
use crate::account::AccountService;
use crate::config::{ConfigStore, Paths};

/// One account in a configuration of its own under `dir` (`config.toml`, and the account's
/// files in `accounts/<id>/`): the configuration's first account, or a new one called
/// `Personal`. It signs in with the app registration `config.toml` gives it, or k1drive's own,
/// and connects through no proxy.
pub async fn single_account(
    dir: &Path,
    endpoints: crate::cloud_service::ServiceEndpoints,
    secrets: Arc<dyn RefreshTokenStore>,
    sign_in_timeout: Duration,
) -> anyhow::Result<Arc<AccountService>> {
    let paths = Paths::in_dir(dir);
    let config = Arc::new(ConfigStore::open(&paths));
    let id = match config.snapshot().accounts.first() {
        Some(account) => account.id.clone(),
        None => config.add_account("Personal")?.id,
    };
    let account_paths = paths.account(&id).ok_or_else(|| anyhow::anyhow!("{id:?} is not an account id"))?;
    Ok(AccountService::new(config, &id, account_paths, endpoints, secrets, sign_in_timeout, &HttpClient::direct()))
}

/// A secret store in memory: each secret's label and value.
#[derive(Default)]
pub struct SecretMemoryStore {
    items: Mutex<HashMap<SecretId, (String, String)>>,
    locked: Mutex<bool>,
    /// What of the store is not there: a Secret Service whose name has no owner yet, or one
    /// with no default collection yet.
    missing: tokio::sync::watch::Sender<Option<Missing>>,
}

impl SecretMemoryStore {
    /// The stores of a daemon whose Secret Service is this one, and whose files are another
    /// store in memory.
    pub fn as_secret_service(self: &Arc<Self>) -> SecretStores {
        SecretStores { secret_service: Arc::clone(self) as Arc<dyn SecretStore>, files: Arc::new(SecretMemoryStore::default()) }
    }

    /// Simulates a locked store whose unlock prompt the user refuses: every load, store and
    /// delete is refused; whether a secret is there is still answered.
    pub fn set_locked(&self, locked: bool) {
        *self.locked.lock().unwrap() = locked;
    }

    /// Simulates a Secret Service that is not on the bus yet, or has no default collection yet,
    /// and then is or has: what is missing is answered so, and a wait for it ends when it
    /// comes. A secret stored while only the default collection is missing makes it, as the
    /// Secret Service's own does. Its other calls answer as they would: what is asked of a
    /// store that is not there is the test's to see.
    pub fn set_missing(&self, missing: Option<Missing>) {
        self.missing.send_replace(missing);
    }

    pub fn current(&self, slot: &SecretId) -> Option<String> {
        self.items.lock().unwrap().get(slot).map(|(_, secret)| secret.clone())
    }

    /// How many secrets the store holds.
    pub fn count(&self) -> usize {
        self.items.lock().unwrap().len()
    }

    pub fn label(&self, slot: &SecretId) -> Option<String> {
        self.items.lock().unwrap().get(slot).map(|(label, _)| label.clone())
    }
}

#[async_trait]
impl SecretStore for SecretMemoryStore {
    async fn exists(&self, slot: &SecretId) -> Result<bool, SecretError> {
        Ok(self.items.lock().unwrap().contains_key(slot))
    }

    async fn load(&self, slot: &SecretId) -> Result<Option<String>, SecretError> {
        if *self.locked.lock().unwrap() {
            return Err(SecretError::Locked);
        }
        Ok(self.current(slot))
    }

    async fn store(&self, slot: &SecretId, label: &str, secret: &str) -> Result<(), SecretError> {
        if *self.locked.lock().unwrap() {
            return Err(SecretError::Locked);
        }
        self.items.lock().unwrap().insert(slot.clone(), (label.to_owned(), secret.to_owned()));
        self.missing.send_if_modified(|missing| missing.take_if(|missing| *missing == Missing::DefaultCollection).is_some());
        Ok(())
    }

    async fn delete(&self, slot: &SecretId) -> Result<(), SecretError> {
        if *self.locked.lock().unwrap() {
            return Err(SecretError::Locked);
        }
        self.items.lock().unwrap().remove(slot);
        Ok(())
    }

    /// The same as [`delete`](Self::delete): a store in memory has no prompt to show.
    async fn delete_while_open(&self, slot: &SecretId) -> Result<(), SecretError> {
        self.delete(slot).await
    }

    async fn missing(&self) -> Option<Missing> {
        *self.missing.borrow()
    }

    async fn wait_for(&self, missing: Missing) {
        let _ = self.missing.subscribe().wait_for(|now| *now < Some(missing)).await;
    }

    /// As the files do: a store in memory is the test's alone.
    async fn delete_every_proxy_password(&self) -> Result<(), SecretError> {
        if *self.locked.lock().unwrap() {
            return Err(SecretError::Locked);
        }
        self.items.lock().unwrap().retain(|slot, _| !matches!(slot, SecretId::ProxyPassword { .. }));
        Ok(())
    }
}
