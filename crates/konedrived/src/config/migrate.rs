//! Keys that earlier versions of `config.toml` kept elsewhere, moved once at a start after
//! [`ConfigStore::open`], before the accounts are loaded: [`move_hold_settings`] and
//! [`move_client_id`].

use crate::config::{AppRegistration, ConfigError, ConfigStore, ConfigTrouble, HoldSettings};

/// Once, at a start after [`ConfigStore::open`] and before the accounts are
/// loaded: an account's `pause_on_metered` and `on_battery` of before become the global keys,
/// and leave the accounts, the strictest value winning
/// ([`Config::take_old_hold_settings`](crate::config::Config::take_old_hold_settings)).
/// Nothing is written when no account has either key, so a second start changes nothing, and
/// nothing is tried on an unreadable file (its trouble is already in
/// [`ConfigStore::last_error`]). A write that fails is logged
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
/// ([`Config::take_old_client_id`](crate::config::Config::take_old_client_id)). Every file written before holds the key, mostly empty, so
/// the first start writes each once. Nothing is written when there is no key, so a second
/// start changes nothing, and nothing is tried on an unreadable file, as
/// [`move_hold_settings`] does. A write that fails is logged and shown in
/// [`ConfigStore::last_error`]; the key stays for the next start, and the accounts sign in with
/// it meanwhile ([`Config::app_registration`](crate::config::Config::app_registration)).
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

#[cfg(test)]
mod tests;
