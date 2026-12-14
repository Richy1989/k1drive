//! What the one tray icon for every account says: [`AppStatus`], the most serious state of
//! them all and a tooltip with a line per account.

use konedrive_dbus::overall::State;

use crate::account_status::AccountStatus;

/// How serious a state is: lower is more.
pub fn rank(state: State) -> u8 {
    match state {
        State::Warning => 0,
        State::Offline => 1,
        State::Paused => 2,
        State::Syncing => 3,
        State::Ok => 4,
    }
}

/// The state and the tooltip across every account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppStatus {
    pub state: State,
    pub tooltip: String,
}

impl AppStatus {
    /// Of the accounts, each `(label, status)` in the daemon's order; `service` whether the
    /// daemon is on the bus.
    pub fn of(accounts: &[(String, AccountStatus)], service: bool) -> Self {
        match accounts {
            [] => Self {
                state: State::Offline,
                tooltip: if service { "No OneDrive account yet" } else { konedrive_text::service::NOT_RUNNING }.to_owned(),
            },
            [(_, status)] => {
                let mut tooltip = status.text.clone();
                if !status.attention.is_empty() {
                    tooltip.push('\n');
                    tooltip.push_str(&status.attention);
                }
                Self { state: status.state, tooltip }
            }
            several => {
                let mut state = State::Ok;
                let mut lines = Vec::with_capacity(several.len());
                for (label, status) in several {
                    if rank(status.state) < rank(state) {
                        state = status.state;
                    }
                    let line = if status.attention.is_empty() { &status.text } else { &status.attention };
                    lines.push(format!("{label} — {line}"));
                }
                Self { state, tooltip: lines.join("\n") }
            }
        }
    }
}

/// The one account in warning, when exactly one is: a click on the notification of the one
/// icon shows it.
pub fn only_needing_attention(statuses: &[AccountStatus]) -> Option<usize> {
    let mut found = None;
    for (index, status) in statuses.iter().enumerate() {
        if status.state == State::Warning {
            if found.is_some() {
                return None;
            }
            found = Some(index);
        }
    }
    found
}

#[cfg(test)]
mod tests;
