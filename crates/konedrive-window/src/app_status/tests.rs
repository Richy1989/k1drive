use konedrive_dbus::overall::State;

use super::*;
use crate::account_status::{AccountStatus, Action};

fn status(state: State, text: &str, attention: &str) -> AccountStatus {
    AccountStatus {
        state,
        text: text.into(),
        attention: attention.into(),
        headline: String::new(),
        detail: String::new(),
        action: Action::None,
        trouble_line: String::new(),
        issues_line: String::new(),
        scan_line: String::new(),
        ages: false,
    }
}

#[test]
fn no_account_says_whether_the_service_runs() {
    assert_eq!(AppStatus::of(&[], true), AppStatus { state: State::Offline, tooltip: "No account yet".into() });
    assert_eq!(AppStatus::of(&[], false).tooltip, "The KOneDrive service is not running");
}

#[test]
fn one_account_is_its_line_and_its_attention() {
    let accounts = [("Work".to_owned(), status(State::Warning, "Up to date", "1 change can't upload"))];
    let app = AppStatus::of(&accounts, true);
    assert_eq!(app.state, State::Warning);
    assert_eq!(app.tooltip, "Up to date\n1 change can't upload");
}

#[test]
fn several_accounts_show_the_worst_state_and_a_line_each() {
    let accounts = [
        ("Work".to_owned(), status(State::Ok, "Up to date", "")),
        ("Home".to_owned(), status(State::Paused, "Paused until you resume", "")),
        ("Old".to_owned(), status(State::Offline, "Signed out of OneDrive", "")),
    ];
    let app = AppStatus::of(&accounts, true);
    assert_eq!(app.state, State::Offline);
    assert_eq!(app.tooltip, "Work — Up to date\nHome — Paused until you resume\nOld — Signed out of OneDrive");
    let accounts = [
        ("Work".to_owned(), status(State::Syncing, "Syncing", "")),
        ("Home".to_owned(), status(State::Warning, "Up to date", "OneDrive is full")),
    ];
    let app = AppStatus::of(&accounts, true);
    assert_eq!(app.state, State::Warning);
    assert_eq!(app.tooltip, "Work — Syncing\nHome — OneDrive is full");
}

#[test]
fn the_only_account_needing_attention_is_found_when_there_is_one() {
    let ok = status(State::Ok, "", "");
    let warning = status(State::Warning, "", "");
    assert_eq!(only_needing_attention(&[ok.clone(), warning.clone()]), Some(1));
    assert_eq!(only_needing_attention(&[warning.clone(), warning]), None);
    assert_eq!(only_needing_attention(&[ok]), None);
}
