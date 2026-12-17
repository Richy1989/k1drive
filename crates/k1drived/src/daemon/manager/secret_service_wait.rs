//! The daemon before the wallet (`docs/design/accounts.md` §9.1): at a start, the Secret
//! Service `config.toml` names may not be on the session bus yet, as KWallet before the
//! person opens it, or have no default collection yet, as KWallet before a wallet is made.
//!
//! - **No store.** The daemon asks nothing of it: each account waits
//!   (`SignInState::WaitingForSecretService`), its folder is brought up as at any start, and
//!   the reading of the manual proxy's password and the clean-up of the secret stores wait too.
//!   A sign-in is refused: its token could not be kept.
//! - **No default collection.** Only the restore of an account whose cache says it was signed
//!   in waits: the collection that keeps its sign-in may come. It is shown signed out meanwhile,
//!   as on any start that finds no sign-in kept, and nothing of it is refused. Every other
//!   account is restored as at any start, and the rest goes on. A sign-in, a new account's or
//!   one of those, goes on as with any store: the store makes the collection when the token is
//!   stored, with its own prompt.
//!
//! When what was missing comes, each account still waiting, or signed out with its cache there,
//! is restored as at a start, with no restart; a store that comes with no default collection
//! leaves the restore of those signed in waiting. An account a switch to files signed out
//! meanwhile has no cache any more, and is left as it is.
//!
//! **State owned:** the manager's `secret_store_awaited`, what of the store the start waits
//! for, from the start that found it missing until it is there or a switch names another
//! store. After the start it changes only under `changing`: an account added under that lock
//! waits, or not, as the accounts loaded do.
// test: an_absent_store_holds_the_accounts_until_it_is_there
// test: a_start_on_files_waits_for_no_secret_service
// test: a_switch_to_files_while_waiting_signs_the_accounts_out_and_the_store_later_changes_nothing
// test: a_store_with_no_default_collection_defers_the_restore_of_the_accounts_signed_in
// test: a_store_with_no_default_collection_lets_a_sign_in_make_it

use std::sync::{Arc, Weak};

use tokio::sync::watch;

use super::AccountManager;
use crate::account::secret::{Missing, SecretStore};
use crate::account::state::SignInState;
use crate::account::AccountService;

impl AccountManager {
    /// At the start, before the accounts are loaded: what of the store `config.toml` names is
    /// missing ([`SecretStore::missing`]). The accounts [`load`](Self::load) loads wait for it,
    /// as [`restore_or_wait`](Self::restore_or_wait) says, until
    /// [`restore_when_secret_service_is_there`](Self::restore_when_secret_service_is_there).
    pub(crate) async fn await_secret_store(&self) {
        let missing = self.secret_store().missing().await;
        match missing {
            None => return,
            Some(Missing::Store) => tracing::info!("the system's wallet is not running yet: the accounts wait for it, their folders up"),
            Some(Missing::DefaultCollection) => {
                tracing::info!("the system's wallet has no wallet made yet: the accounts signed in are restored once one is")
            }
        }
        self.secret_store_awaited.send_replace(missing);
    }

    /// What of the secret store the start waits for: `Some` while it does
    /// ([`await_secret_store`](Self::await_secret_store)). The reading of the manual proxy's
    /// password and the clean-up of the stores wait while it is [`Missing::Store`].
    pub(crate) fn secret_store_awaited(&self) -> watch::Receiver<Option<Missing>> {
        self.secret_store_awaited.subscribe()
    }

    /// At a start, and for an account added: restores `account`'s sign-in
    /// ([`AccountService::startup`]), or lets it wait for what of the store is missing: every
    /// account waits for the store itself ([`AccountService::wait_for_secret_service`]); for its
    /// default collection, only the restore of one that was signed in waits
    /// ([`AccountService::defer_restore`]).
    pub(super) async fn restore_or_wait(&self, account: &Arc<AccountService>) {
        let awaited = *self.secret_store_awaited.borrow();
        match awaited {
            Some(Missing::Store) => account.wait_for_secret_service(),
            Some(Missing::DefaultCollection) if account.was_signed_in() => account.defer_restore(),
            _ => account.startup().await,
        }
    }

    /// After [`load`](Self::load), when the start waits for the store: waits for what is
    /// missing in a task of its own, with no bound, then, under `changing` and never in the
    /// middle of a switch of the store, restores each account still waiting, or signed out with
    /// its cache there, or lets it wait for what is still missing
    /// ([`restore_or_wait`](Self::restore_or_wait)), until nothing is. The task holds no manager
    /// while it waits: a daemon that stops meanwhile is not kept for it.
    pub(crate) fn restore_when_secret_service_is_there(self: &Arc<Self>) {
        if self.secret_store_awaited.borrow().is_some() {
            crate::task_start::task(Self::restore_after_wait(Arc::downgrade(self), self.secret_store()));
        }
    }

    async fn restore_after_wait(manager: Weak<Self>, store: Arc<dyn SecretStore>) {
        loop {
            let Some(awaited) = manager.upgrade().and_then(|manager| *manager.secret_store_awaited.borrow()) else { return };
            store.wait_for(awaited).await;
            let Some(manager) = manager.upgrade() else { return };
            let _changing = manager.changing.lock().await;
            // A switch to files meanwhile ended the wait.
            if manager.secret_store_awaited.borrow().is_none() {
                return;
            }
            let missing = store.missing().await;
            match missing {
                None => tracing::info!("the system's wallet is there: the accounts' sign-ins are read from it"),
                Some(Missing::DefaultCollection) => {
                    tracing::info!("the system's wallet is running, with no wallet made yet: the accounts signed in are restored once one is")
                }
                Some(Missing::Store) => {}
            }
            manager.secret_store_awaited.send_replace(missing);
            for account in manager.accounts() {
                let waits = match account.account.state().get().state {
                    SignInState::WaitingForSecretService => true,
                    SignInState::SignedOut => account.account.was_signed_in(),
                    _ => false,
                };
                if waits {
                    manager.restore_or_wait(&account.account).await;
                }
            }
            if missing.is_none() {
                return;
            }
        }
    }
}
