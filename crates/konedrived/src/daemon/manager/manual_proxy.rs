//! The proxy every connection goes through, as the manager changes it
//! (`docs/design/accounts.md` §12): the choice (`Accounts.SetProxy`), the manual proxy kept
//! (`Accounts.SetManualProxy`), and its password, which the secret store keeps
//! ([`SecretId::ProxyPassword`]) and nothing else: it comes in as `SetManualProxy`'s argument,
//! and is never in `config.toml`, a property, a signal, the journal or a refusal's text.
//!
//! **State owned:** none of its own. The manager's `proxy_configuration` and the setting of
//! its resolver change here alone, under the manager's `changing`, and together
//! ([`apply_proxy_configuration`](AccountManager::apply_proxy_configuration)).
//!
//! **Order of a change of the manual proxy:** a new password goes into the secret store first, then
//! `config.toml` takes the address and the user name, then the connections take the new
//! proxy, and only then is the password of an earlier proxy or user deleted: a secret store that
//! asks to be unlocked for it holds up no connection. A change that fails part of the way
//! leaves `config.toml`, the secret store and what connections go through as they were: a new
//! password for the same proxy and user has the one it replaced put back.

use std::sync::atomic::Ordering;

use konedrive_proxy::proxy_setting::{ProxyLogin, ProxyServer, ProxySetting};
use tokio::sync::watch;

use super::{AccountManager, ManagerError};
use crate::account::secret::{SecretError, SecretId};

/// The secret's label.
const PASSWORD_LABEL: &str = "KOneDrive: the proxy's password";

/// How the proxy is configured: the setting every connection goes through (`Accounts.Proxy`),
/// and the manual proxy kept, gone through or not (`ProxyAddress`, `ProxyUserName`):
/// `config.toml`'s address and user name, and the password the secret store gave for them. One
/// value, so that what is read of it is the whole of one change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyConfiguration {
    pub setting: ProxySetting,
    pub manual: Option<ProxyServer>,
}

/// Where the password of `server`'s login is kept; none for a proxy that asks for no login.
pub(super) fn password_slot(server: &ProxyServer) -> Option<SecretId> {
    let login = server.login.as_ref()?;
    Some(SecretId::ProxyPassword { address: server.address.to_string(), user: login.user().to_owned() })
}

impl AccountManager {
    /// `Accounts.Proxy`, `ProxyAddress` and `ProxyUserName`, as one change left them.
    pub fn proxy_configuration(&self) -> ProxyConfiguration {
        self.proxy_configuration.borrow().clone()
    }

    /// Followed by `Accounts`' properties ([`AccountsWatch`](super::AccountsWatch)).
    pub(super) fn proxy_configuration_watch(&self) -> watch::Receiver<ProxyConfiguration> {
        self.proxy_configuration.subscribe()
    }

    /// The connections go through `configuration.setting` from the next request on, and
    /// `Accounts` says it, with the manual proxy, in one change.
    pub(super) fn apply_proxy_configuration(&self, configuration: ProxyConfiguration) {
        self.http.resolver().set_setting(configuration.setting.clone());
        self.proxy_configuration.send_replace(configuration);
    }

    /// `Accounts.SetProxy`: `system`, `none`, or `manual` for the manual proxy kept; refused
    /// `InvalidArgs` with the reason otherwise ([`ProxySetting::parse`]). Written to
    /// `config.toml`, then taken by the next request of every account at once, and by its
    /// push channel. `none` forgets the manual proxy's login, its user name and its
    /// password, and keeps its address; `system` keeps both.
    pub(crate) async fn set_proxy(&self, asked: &str) -> Result<(), ManagerError> {
        let _changing = self.changing.lock().await;
        let mut manual = self.proxy_configuration().manual;
        let setting = ProxySetting::parse(asked, manual.as_ref()).map_err(|refusal| ManagerError::InvalidArgs(refusal.to_string()))?;
        self.config.set_proxy(&setting)?;
        // `none`: the login goes with the user name `config.toml` no longer names, and its
        // password from the secret store once the connections go direct.
        let forgotten = match setting {
            ProxySetting::NoProxy => manual.as_mut().and_then(|kept| {
                let slot = password_slot(kept);
                kept.login = None;
                slot
            }),
            _ => None,
        };
        self.apply_proxy_configuration(ProxyConfiguration { setting, manual });
        if let Some(slot) = forgotten {
            self.delete_password(&slot, "the password of the proxy no longer used").await;
        }
        Ok(())
    }

    /// Deletes the password at `slot` from the secret store; one the secret store cannot delete stays
    /// there, with a warning that names it as `what`.
    async fn delete_password(&self, slot: &SecretId, what: &str) {
        if let Err(e) = self.secret_store().delete(slot).await {
            tracing::warn!("{what} stays in the secret store: {e}");
        }
    }

    /// `Accounts.SetManualProxy`: the manual proxy from now on, at `address`, logged in as
    /// `user` with `password` (no login with no user name; a password left out is the one kept
    /// for the same address and user name), and gone through; refused `InvalidArgs` with the
    /// reason otherwise ([`ProxyServer::parse`]), and `Failed` when the secret store or
    /// `config.toml` cannot take it.
    pub(crate) async fn set_manual_proxy(&self, address: &str, user: &str, password: &str) -> Result<(), ManagerError> {
        let _changing = self.changing.lock().await;
        let kept = self.proxy_configuration().manual;
        let server = ProxyServer::parse(address, user, password, kept.as_ref()).map_err(|refusal| ManagerError::InvalidArgs(refusal.to_string()))?;
        let (slot, kept_slot) = (password_slot(&server), kept.as_ref().and_then(password_slot));
        let store = self.secret_store();
        let cannot_keep = |e: SecretError| ManagerError::Failed(format!("cannot keep the proxy's password in the secret store: {e}"));
        // A password given is a new one: kept before anything names it. One that takes the
        // slot of the login kept takes its password's place: that one is read first, to be
        // put back if `config.toml` cannot take the change. One left out is in its slot
        // already.
        let mut replaced = None;
        if let (Some(slot), Some(login), false) = (&slot, &server.login, password.is_empty()) {
            if Some(slot) == kept_slot.as_ref() {
                replaced = Some(store.load(slot).await.map_err(cannot_keep)?);
            }
            store.store(slot, PASSWORD_LABEL, login.password()).await.map_err(cannot_keep)?;
        }
        let setting = ProxySetting::Manual(server.clone());
        if let Err(e) = self.config.set_proxy(&setting) {
            // The slot as it was: the password it held put back, or one of its own gone again.
            let undone = match (&slot, replaced) {
                (Some(slot), Some(Some(before))) => store.store(slot, PASSWORD_LABEL, &before).await,
                (Some(slot), Some(None)) => store.delete(slot).await,
                (Some(slot), None) if Some(slot) != kept_slot.as_ref() => store.delete(slot).await,
                _ => Ok(()),
            };
            if let Err(e) = undone {
                tracing::warn!("the proxy's password not taken stays in the secret store: {e}");
            }
            return Err(e.into());
        }
        self.apply_proxy_configuration(ProxyConfiguration { setting, manual: Some(server) });
        if let Some(kept_slot) = kept_slot.filter(|kept_slot| Some(kept_slot) != slot.as_ref()) {
            self.delete_password(&kept_slot, "the password of the proxy kept before").await;
        }
        Ok(())
    }

    /// Takes the manual proxy's password from the secret store: run once at the start, beside the
    /// rest, so that a secret store that asks to be unlocked holds nothing up. Until it comes, the
    /// proxy is gone through without one. A change of the manual proxy meanwhile wins, and so
    /// does any switch of the secret store, even one back to the store it was read from: the
    /// switch deleted it there, and it is given again.
    pub async fn take_proxy_password(&self) {
        let Some(waiting) = self.proxy_configuration().manual.filter(|kept| kept.login.as_ref().is_some_and(|login| !login.has_password())) else { return };
        let Some(slot) = password_slot(&waiting) else { return };
        let switches = self.secret_store_switches.load(Ordering::SeqCst);
        let password = match self.secret_store().load(&slot).await {
            Ok(Some(password)) if !password.is_empty() => password,
            Ok(_) => {
                tracing::warn!("the secret store keeps no password for the proxy {waiting}: connections go through it without one");
                return;
            }
            Err(e) => {
                tracing::warn!("cannot read the proxy's password from the secret store: {e}; connections go through {waiting} without one");
                return;
            }
        };
        let _changing = self.changing.lock().await;
        let configuration = self.proxy_configuration();
        if configuration.manual.as_ref() != Some(&waiting) || self.secret_store_switches.load(Ordering::SeqCst) != switches {
            return;
        }
        let user = waiting.user().to_owned();
        let server = ProxyServer { login: Some(ProxyLogin::new(&user, &password)), ..waiting.clone() };
        let setting = match configuration.setting {
            ProxySetting::Manual(_) => ProxySetting::Manual(server.clone()),
            other => other,
        };
        self.apply_proxy_configuration(ProxyConfiguration { setting, manual: Some(server) });
    }
}
