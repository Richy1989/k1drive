//! What holds an account's background work back (`docs/design/writes.md` §6.3): the user's
//! pause and the automatic hold.
//!
//! **The pause** is per account and kept with the account's settings, in its section of
//! `config.toml` (`paused_until`), so it survives a restart, a timed one ends by itself
//! ([`PauseClock`](super::pause_clock::PauseClock)), and it is set and shown whether the
//! account's sync runs or not. It stops the upload queue, the poll and the thumbnails; reads
//! of a file, `Hydrate` and the recording of local changes go on.
//!
//! **The hold** is worked out from the machine's sources and the global hold settings
//! (`conditions::running`), is never kept, and shows as `HeldBack`.
//!
//! Both reach the bus through one function, [`SyncSettings::show_pause`], and one call of it
//! runs at a time (`PauseClock::show`).

use super::{SyncError, SyncSettings};
use crate::conditions::running::{Conditions, HoldSettings, Stop};

/// What stops the account's background work, as the sending of a folder's sync is held by it
/// (`SendingHolds::set_paused`, `StandingSendingHolds::paused_until`): the user's pause with its
/// end, or until resumed; the automatic hold (metered, battery) until the owner says it ended,
/// by no time; `None` when neither stops it. Both read `SendingHold::Paused`. Pure.
// test: a_pause_until_resumed_and_a_hold_have_no_end_and_a_timed_pause_has_its_own
pub(crate) fn decide_paused_until(stop: Option<Stop>) -> Option<Option<i64>> {
    match stop? {
        Stop::Paused(0) | Stop::Held(_) => Some(None),
        Stop::Paused(until) => Some(Some(until)),
    }
}

impl SyncSettings {
    /// `Pause(seconds)`: nothing is uploaded, and the cloud is not asked for
    /// changes, until `seconds` have passed — or until `Resume()` when 0.
    /// Kept in the account's section of `config.toml`, so it outlasts a restart, and is
    /// taken whether the account's sync runs or not: one that starts later starts paused.
    /// Refused `NoRoot` for an account with no folder.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn pause_syncing(&self, seconds: u32) -> Result<(), SyncError> {
        let until = if seconds == 0 { 0 } else { self.pause_clock.now() + i64::from(seconds) };
        self.change_run_settings(move |s| s.paused_until = Some(until)).await?;
        tracing::info!("syncing paused{}", if seconds == 0 { " until resumed".to_owned() } else { format!(" for {seconds} s") });
        Ok(())
    }

    /// `Resume()`: the pause ends now; the upload queue and the poll go at once.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn resume_syncing(&self) -> Result<(), SyncError> {
        self.change_run_settings(|s| s.paused_until = None).await?;
        tracing::info!("syncing resumed");
        Ok(())
    }

    /// A forgotten folder's pause goes with it, from `config.toml` too: a folder registered
    /// later starts unpaused. A `config.toml` that cannot be written keeps it, with a
    /// warning; it is the next folder's then, shown and ended like any other.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(in crate::account_folder) async fn drop_pause(&self) {
        let section = self.account_section.clone();
        let written = crate::task_start::blocking(move || section.clear_pause()).await;
        match written {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!("the forgotten folder's pause stays in config.toml: {e}"),
            Err(e) => tracing::warn!("the task taking the pause off config.toml failed: {e}"),
        }
        self.forget_pause();
    }

    /// Works out the pause and the hold and shows them: `Paused`/`PausedUntil` and
    /// `HeldBack` from `running`, and the transfer pool,
    /// which hands out nothing but opens while the account's background work stops. When
    /// anything changed, what was held back is woken — the upload queue, and the poll, which
    /// looks at the pause before each cycle. Called whenever either may have changed:
    /// `Pause`, `Resume`, a sync starting, the sources, the settings, and the clock when a
    /// timed pause has run out.
    ///
    /// Neither needs the folder's sync or its store: a folder that is registered shows its
    /// pause in any state.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(in crate::account_folder) fn show_pause(&self) {
        // Only an account with a folder has background work to hold back.
        let has_folder = self.published_folder.borrow().record.is_some();
        let held = if has_folder { self.running.held().map(|h| h.as_str().to_owned()).unwrap_or_default() } else { String::new() };
        let mut changed = false;
        self.pause_clock.show(|| {
            let before = self.state.get();
            let paused = if has_folder { self.running.user_pause() } else { None };
            let stopped = paused.is_some() || !held.is_empty();
            self.state.update(|s| {
                s.pause.paused_until = paused;
                s.pause.held_back = held.clone();
            });
            let was_stopped = self.pool.set_paused(stopped);
            changed = before.pause.paused_until != paused || before.pause.held_back != held || was_stopped != stopped;
            paused
        });
        if changed {
            // Over the handles of the published folder: this is not async and holds no lock of the
            // folder. The plan is woken by the hold; the listing is asked for a cycle, since the
            // poller looks at the pause itself only at its interval, and after an untimed pause
            // nothing else wakes it.
            let published = self.read_published_folder();
            if let Some(sending_holds) = &published.sending_holds {
                sending_holds.set_paused(decide_paused_until(self.running.stop()));
            }
            if let Some(poll) = &published.poll {
                poll.refresh();
                // The notification socket too: closed while the account's background work stops, it looks at the
                // pause again only once a minute by itself.
                poll.wake_live();
            }
        }
    }

    /// The folder is forgotten: so are its pause and its hold, on the bus, and the pause
    /// in memory. Taking it off `config.toml` is the caller's ([`Self::drop_pause`]).
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    fn forget_pause(&self) {
        self.running.change(|s| s.paused_until = None);
        self.pause_clock.forget(|| {
            self.state.update(|s| {
                s.pause.paused_until = None;
                s.pause.held_back.clear();
            });
            self.pool.set_paused(false);
        });
    }

    /// The global hold settings this account runs on now, as the registry told it.
    #[cfg(any(test, feature = "testing", feature = "fault-injection"))]
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub fn hold_settings(&self) -> HoldSettings {
        self.running.hold_settings()
    }

    /// What every account is told alike (`registry`): the hold's settings (`Accounts.
    /// SetPauseOnMetered`, `SetOnBattery`) and what the machine's sources say
    /// (`conditions`). The hold is worked out again; what it held back goes at once when it
    /// ends, and a change ends a `SyncAnyway`.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(in crate::account_folder) fn hold_by(&self, hold: HoldSettings, conditions: Conditions) {
        let settings = self.running.set_hold_settings(hold);
        let sources = self.running.set_conditions(conditions);
        if settings || sources {
            self.show_pause();
        }
    }

    /// `SyncAnyway()`: the hold is lifted now, until a source or the global
    /// `pause_on_metered` / `on_battery` changes. Not kept across a restart. Refused
    /// `NoRoot` for an account with no folder, as `Pause` is.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) fn sync_anyway(&self) -> Result<(), SyncError> {
        self.published_folder.borrow().require_record()?;
        self.running.sync_anyway();
        tracing::info!("syncing anyway, though the account would hold back");
        self.show_pause();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
