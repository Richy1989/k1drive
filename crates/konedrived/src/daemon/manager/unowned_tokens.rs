//! The start's clean-up after the accounts that are gone: the refresh tokens no account owns
//! any more are deleted while the secret store is open, then their accounts' folders are given
//! back and their directories removed, as `Accounts.Remove` would have (`docs/design/accounts.md`
//! §4.4). Which they are, and what is done with each, is [`unowned_tokens`]'s, [`decide`]'s and
//! [`decide_folder`]'s decision; this asks `config.toml`, the disk and the store around it.

use std::collections::BTreeSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use super::{remove_account_dir, AccountManager};
use crate::account::secret::{SecretError, SecretId, SecretStore};
use crate::account::unowned_token::{decide, decide_at_path, decide_folder, unowned_tokens, AtPath, Cleanup, FolderCleanup, ItemPresence, Recorded};
use crate::config::{folder_record, AccountId, RootConfig};

/// How long the manager waits for each answer of the secret store it asks with `changing` held,
/// where an answer needs no unlock: the changes of the accounts wait meanwhile. One that does
/// not come ends the clean-up until the next start.
pub(super) const STORE_ANSWER: Duration = Duration::from_secs(10);

/// How long the clean-up waits to learn where a gone account's folder and the others lead, and
/// what stands at the folder's path, with `changing` and every registration held: a mount that
/// no longer answers keeps it no longer. What is not learned in time waits for the next start.
const FOLDER_ANSWER: Duration = Duration::from_secs(10);

impl AccountManager {
    /// Deletes every refresh token no account owns any more ([`unowned_tokens`]), then gives
    /// its account's folder back and removes its directory, as `Accounts.Remove` would have:
    /// under `changing`, so that no account is added or removed meanwhile. Nothing is touched
    /// while `config.toml` is missing, cannot be read or is poisoned, or names a store this
    /// version does not know. Each token is deleted
    /// from both stores: from the store not in use first, where a switch may have left it
    /// (§9), then looked for in the store `config.toml` names now. Its directory stays until
    /// it is gone from both.
    ///
    /// The store is never unlocked for it, and shows no prompt: whether a token is there is
    /// asked without an unlock, and a token a locked store keeps keeps its directory too, as
    /// the record by which the next start finds it; so does a folder not all given back.
    pub async fn remove_unowned_tokens(&self) {
        let _changing = self.changing.lock().await;
        let Some(config) = self.config.current().filter(|_| self.config.secret_store().kind().is_some()) else { return };
        let mut accounts: BTreeSet<AccountId> = config.accounts.iter().map(|account| account.id.clone()).collect();
        accounts.extend(self.accounts().iter().map(|account| account.id.clone()));
        // The folders `config.toml` records, which a gone account's folder may be now.
        let folders: Vec<PathBuf> = config.accounts.iter().filter_map(|account| account.root.as_ref().map(|root| root.path.clone())).collect();
        let store = self.secret_store();
        for id in unowned_tokens(&self.paths.account_directories(), &accounts) {
            let slot = SecretId::AccountToken(id.clone());
            let token = format!("the refresh token of the account {id}");
            if let Err(why) = self.delete_token_from_store_not_in_use(&id).await {
                // Neither would that store delete the next one.
                tracing::info!("{token}, which no account owns, may be left: {why}; it is deleted at a start that can");
                return;
            }
            let item = match tokio::time::timeout(STORE_ANSWER, store.exists(&slot)).await {
                Ok(Ok(true)) => ItemPresence::Present,
                Ok(Ok(false)) => ItemPresence::Absent,
                Ok(Err(e)) => {
                    tracing::warn!("cannot ask the secret store for {token}, which no account owns: {e}; it is asked again at the next start");
                    ItemPresence::Unknown
                }
                Err(_) => {
                    tracing::warn!("the secret store did not say whether it has {token}, which no account owns; it is asked again at the next start");
                    ItemPresence::Unknown
                }
            };
            match decide(item) {
                // The store does not answer: neither would it for the next one.
                Cleanup::Wait => return,
                Cleanup::RemoveDirectory if self.unowned_client_secret_gone(store.as_ref(), &id).await => self.remove_what_is_left(&id, &folders).await,
                Cleanup::RemoveDirectory => {}
                Cleanup::DeleteToken => match tokio::time::timeout(STORE_ANSWER, store.delete_while_open(&slot)).await {
                    Ok(Ok(())) => {
                        tracing::info!("deleted {token}, which no account in config.toml owns");
                        if self.unowned_client_secret_gone(store.as_ref(), &id).await {
                            self.remove_what_is_left(&id, &folders).await;
                        }
                    }
                    Ok(Err(SecretError::Locked)) => {
                        tracing::info!("{token} is owned by no account, and the secret store is locked; it is deleted at a start that finds it open");
                        return;
                    }
                    // This token alone: the store would ask the user first, or failed it.
                    Ok(Err(e)) => tracing::warn!("cannot delete {token}, which no account owns: {e}; it is tried again at the next start"),
                    Err(_) => {
                        tracing::warn!("the secret store did not delete {token}, which no account owns, in time; it is tried again at the next start");
                        return;
                    }
                },
            }
        }
    }

    /// Whether the app registration's secret of account `id`, which no account owns, is gone
    /// from `store`, the store in use: deleted now, with no unlock and no prompt, or never
    /// kept. One that stays keeps the directory, the record by which the next start tries
    /// again.
    async fn unowned_client_secret_gone(&self, store: &dyn SecretStore, id: &AccountId) -> bool {
        match tokio::time::timeout(STORE_ANSWER, store.delete_while_open(&SecretId::AccountClientSecret(id.clone()))).await {
            Ok(Ok(())) => true,
            Ok(Err(e)) => {
                tracing::warn!("cannot delete the app registration's secret of the account {id}, which no account owns: {e}; it is tried again at the next start");
                false
            }
            Err(_) => {
                tracing::warn!("the secret store did not delete the app registration's secret of the account {id}, which no account owns, in time; it is tried again at the next start");
                false
            }
        }
    }

    /// What is left of account `id` once it has no token: its folder is seen to as its
    /// record there says ([`decide_folder`], then [`decide_at_path`]), then its directory is
    /// removed, which holds what nothing reads any more. Anything not done keeps the directory,
    /// as the record by which the next start tries again. No folder is registered meanwhile:
    /// the folders of the accounts there are — those the daemon runs, and `in_config`, those
    /// `config.toml` has — are what a gone account's folder may be now, and nothing at its path
    /// is touched before it is known to be none of them.
    async fn remove_what_is_left(&self, id: &AccountId, in_config: &[PathBuf]) {
        let Some(paths) = self.paths.account(id) else { return };
        let record = folder_record::read(&paths.folder_record);
        let held = self.registry.hold_registrations().await;
        let mut folders = held.folders.clone();
        folders.extend_from_slice(in_config);
        // Compared as the paths resolve: a path spelled another way may name one of the others.
        let resolved = match &record {
            Ok(Some(record)) => resolve(record, folders).await,
            Ok(None) => None,
            Err(e) => {
                tracing::warn!("{e}");
                None
            }
        };
        let recorded = match (&record, &resolved) {
            (Ok(None), _) => Recorded::Nothing,
            (Ok(Some(_)), Some((resolved, _))) => Recorded::Folder(resolved),
            _ => Recorded::Unreadable,
        };
        let cleanup = match decide_folder(recorded, resolved.as_ref().map_or(&[][..], |(_, folders)| folders)) {
            FolderCleanup::LookAtPath { baloo } => match &resolved {
                Some((resolved, _)) => decide_at_path(look_at(resolved).await, baloo),
                None => FolderCleanup::Unreachable,
            },
            cleanup => cleanup,
        };
        let left = format!("the folder of the account {id}, which config.toml no longer has");
        let done = match (cleanup, record.as_ref().ok().and_then(Option::as_ref), &resolved) {
            (FolderCleanup::GiveBack { baloo }, Some(record), Some((resolved, _))) => {
                // At the path as it resolves, which the table of mounts names; Baloo's
                // exclusion at the path it was added at.
                let path = resolved.path.clone();
                let given_back = tokio::task::spawn_blocking(move || crate::mount::give_back_folder(&path)).await.unwrap_or(false);
                let searched = self.include_in_baloo(record, baloo).await;
                if given_back && searched {
                    tracing::info!("gave {} back, {left}", record.path.display());
                } else if !given_back {
                    tracing::warn!("cannot give {} back, {left}: a mode cannot be set, or a mount lies over it", record.path.display());
                }
                given_back && searched
            }
            (FolderCleanup::Elsewhere { baloo }, Some(record), _) => {
                tracing::info!("{} is not {left} any more; its modes are not touched", record.path.display());
                self.include_in_baloo(record, baloo).await
            }
            (FolderCleanup::InUse, Some(record), _) => {
                tracing::info!("{}, {left}, is another account's now; it is not touched", record.path.display());
                true
            }
            (FolderCleanup::Unknown, ..) => true,
            _ => false,
        };
        drop(held);
        if !done {
            tracing::warn!("{} stays, and the next start sees to {left} again", paths.dir.display());
            return;
        }
        if remove_account_dir(&paths.dir) {
            tracing::info!("removed {}, the directory of the account {id}, which config.toml no longer has", paths.dir.display());
        }
    }

    /// Takes Baloo's exclusion of `record`'s folder off where this daemon added it (`baloo`);
    /// whether that is settled.
    async fn include_in_baloo(&self, record: &RootConfig, baloo: bool) -> bool {
        if !baloo || (self.options.baloo)().include_again(&record.path).await {
            return true;
        }
        tracing::warn!("Baloo does not answer whether it may index {} again", record.path.display());
        false
    }
}

/// `record` and `folders` as their paths resolve ([`resolved`]), a folder that is the same
/// directory as `record`'s being its path. Only read, and in [`FOLDER_ANSWER`] at most: `None`
/// when it is not learned by then.
async fn resolve(record: &RootConfig, folders: Vec<PathBuf>) -> Option<(RootConfig, Vec<PathBuf>)> {
    let record = record.clone();
    let shown = record.path.display().to_string();
    let resolving = tokio::task::spawn_blocking(move || {
        let identity = |path: &Path| std::fs::metadata(path).ok().map(|metadata| (metadata.dev(), metadata.ino()));
        let path = resolved(&record.path);
        let here = identity(&record.path);
        let folders = folders.iter().map(|folder| if here.is_some() && identity(folder) == here { path.clone() } else { resolved(folder) }).collect();
        (RootConfig { path, ..record }, folders)
    });
    match tokio::time::timeout(FOLDER_ANSWER, resolving).await {
        Ok(resolved) => resolved.ok(),
        Err(_) => {
            tracing::warn!("the paths of {shown} and the other folders did not resolve in time");
            None
        }
    }
}

/// `path` as it resolves: its longest leading part that is there, with symbolic links and `..`
/// resolved, then the rest of it as written, its `..` taken lexically. Blocking.
fn resolved(path: &Path) -> PathBuf {
    let parts: Vec<Component<'_>> = path.components().collect();
    for there in (1..=parts.len()).rev() {
        let Ok(mut resolved) = std::fs::canonicalize(parts[..there].iter().collect::<PathBuf>()) else { continue };
        for part in &parts[there..] {
            match part {
                Component::ParentDir => {
                    resolved.pop();
                }
                Component::Normal(name) => resolved.push(name),
                _ => {}
            }
        }
        return resolved;
    }
    path.to_path_buf()
}

/// What stands at the path of `record`'s folder, the gone account's own: a stale mount is taken
/// off it first — a daemon that died may have left one on a folder `config.toml` no longer
/// records, which the tidy step does not see — then the directory there is read. Each read is
/// waited for [`FOLDER_ANSWER`] at most, and one not done by then is [`AtPath::Unreadable`];
/// the unmount, which a read found due, is waited for to its end, so that nothing is left to
/// act once the clean-up lets go.
async fn look_at(record: &RootConfig) -> AtPath {
    let path = record.path.clone();
    match tokio::time::timeout(FOLDER_ANSWER, tokio::task::spawn_blocking(move || crate::mount::is_stale_mount_at(&path))).await {
        Ok(Ok(false)) => {}
        Ok(Ok(true)) => {
            let path = record.path.clone();
            if tokio::task::spawn_blocking(move || crate::mount::take_off_stale_mount(&path)).await.is_err() {
                return AtPath::Unreadable;
            }
        }
        Ok(Err(_)) => return AtPath::Unreadable,
        Err(_) => {
            tracing::warn!("whether a mount that is gone lies over {} did not answer in time", record.path.display());
            return AtPath::Unreadable;
        }
    }
    let (path, root_id) = (record.path.clone(), record.id.clone());
    let reading = tokio::task::spawn_blocking(move || crate::folder::root::is_recorded_folder(&path, &root_id));
    match tokio::time::timeout(FOLDER_ANSWER, reading).await {
        Ok(Ok(Ok(true))) => AtPath::TheFolder,
        Ok(Ok(Ok(false))) => AtPath::NotIt,
        Ok(Ok(Err(e))) => {
            tracing::warn!("cannot tell what is at {}: {e}", record.path.display());
            AtPath::Unreadable
        }
        Ok(Err(_)) => AtPath::Unreadable,
        Err(_) => {
            tracing::warn!("what is at {} did not answer in time", record.path.display());
            AtPath::Unreadable
        }
    }
}

#[cfg(test)]
mod tests;
