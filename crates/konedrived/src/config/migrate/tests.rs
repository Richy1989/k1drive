use super::*;
use crate::config::{Config, OnBattery, Paths};

const CLIENT: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

fn open(paths: &Paths) -> ConfigStore {
    ConfigStore::open(paths)
}

/// The accounts' own `pause_on_metered` and `on_battery` become the global
/// keys, the strictest value winning — an account without a key counting as its
/// default — and leave the accounts; the file is written once, and a second start
/// changes nothing.
#[test]
fn the_accounts_hold_settings_move_to_the_global_keys_once() {
    let account = |id: &str, keys: &str| format!("[[accounts]]\nid = \"{id}\"\nlabel = \"L{id}\"\n{keys}");
    for (keys, pause_on_metered, on_battery) in [
        (["pause_on_metered = false\non_battery = \"sync\"\n", "pause_on_metered = false\non_battery = \"pause\"\n"], false, "pause"),
        (["pause_on_metered = false\non_battery = \"sync\"\n", ""], true, "power-saver"),
        (["on_battery = \"sync\"\n", "on_battery = \"whenever\"\n"], true, "power-saver"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::in_dir(dir.path());
        let text = format!("config_version = 2\n{}{}", account("3f9a1c0e5b7d", keys[0]), account("8c21d07a44e1", keys[1]));
        std::fs::write(&paths.config_file, &text).unwrap();
        let store = open(&paths);
        move_hold_settings(&store);
        let config = store.snapshot();
        assert_eq!((config.pause_on_metered, config.on_battery.as_deref()), (Some(pause_on_metered), Some(on_battery)), "{keys:?}");
        let written = std::fs::read_to_string(&paths.config_file).unwrap();
        assert_eq!(toml::from_str::<Config>(&written).unwrap(), config, "{keys:?}");
        for entry in written.split("[[accounts]]").skip(1) {
            assert!(!entry.contains("pause_on_metered") && !entry.contains("on_battery"), "{keys:?}: {written}");
        }
        assert_eq!(store.last_error(), "");

        let again = open(&paths);
        move_hold_settings(&again);
        assert_eq!(std::fs::read_to_string(&paths.config_file).unwrap(), written, "{keys:?}: the second start changes nothing");
    }
}

/// An unreadable file is left to its own error: the move neither writes nor adds one.
#[test]
fn an_unreadable_file_is_not_moved() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    let text = "config_version = 2\n[[accounts]]\nid = \"3f9a1c0e5b7d\"\non_battery = \"pause\"\nthis is not [toml\n";
    std::fs::write(&paths.config_file, text).unwrap();
    let store = open(&paths);
    assert!(store.is_poisoned());
    let parse_error = store.last_error();
    move_hold_settings(&store);
    assert_eq!(store.last_error(), parse_error);
    assert_eq!(std::fs::read_to_string(&paths.config_file).unwrap(), text);
}

/// Keys left in an account by a move whose write failed are taken by a later
/// `SetPauseOnMetered` / `SetOnBattery`, so the next start's move keeps the user's choice.
#[test]
fn a_global_set_takes_the_keys_left_in_the_accounts() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    let text = "config_version = 2\n[[accounts]]\nid = \"3f9a1c0e5b7d\"\nlabel = \"Personal\"\npause_on_metered = true\non_battery = \"pause\"\n";
    std::fs::write(&paths.config_file, text).unwrap();
    let store = open(&paths);
    store.set_on_battery(OnBattery::Sync).unwrap();
    store.set_pause_on_metered(false).unwrap();

    let again = open(&paths);
    move_hold_settings(&again);
    let config = again.snapshot();
    assert_eq!((config.pause_on_metered, config.on_battery.as_deref()), (Some(false), Some("sync")));
    let written = std::fs::read_to_string(&paths.config_file).unwrap();
    for entry in written.split("[[accounts]]").skip(1) {
        assert!(!entry.contains("pause_on_metered") && !entry.contains("on_battery"), "{written}");
    }
}

/// A file whose accounts have neither key is not written.
#[test]
fn nothing_to_move_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    let text = "config_version = 2\n\n[[accounts]]\nid = \"3f9a1c0e5b7d\"\nlabel = \"Personal\"\n";
    std::fs::write(&paths.config_file, text).unwrap();
    let store = open(&paths);
    move_hold_settings(&store);
    assert_eq!(std::fs::read_to_string(&paths.config_file).unwrap(), text);
    assert_eq!((store.snapshot().pause_on_metered, store.snapshot().on_battery), (None, None));
}

/// The top-level `client_id` of before goes to every account without one of its own, with
/// no tenant, and leaves the file in one write; a second start changes nothing. The empty key
/// every file of before holds goes too, as does konedrive's own client ID written out, and a
/// key with no account to take it.
#[test]
fn the_top_level_client_id_moves_to_the_accounts_once() {
    const OWN: &str = "11111111-2222-3333-4444-555555555555";
    let account = |id: &str, keys: &str| format!("[[accounts]]\nid = \"{id}\"\nlabel = \"L{id}\"\n{keys}");
    let both = format!(
        "{}{}",
        account("3f9a1c0e5b7d", "tenant = \"organizations\"\n"),
        account("8c21d07a44e1", &format!("client_id = \"{OWN}\"\ntenant = \"consumers\"\n"))
    );
    for (key, accounts, taken) in [
        (format!("client_id = \"{CLIENT}\"\n"), both.as_str(), [CLIENT, OWN]),
        ("client_id = \"\"\n".to_owned(), both.as_str(), ["", OWN]),
        (format!("client_id = \"{}\"\n", crate::config::DEFAULT_CLIENT_ID.to_uppercase()), both.as_str(), ["", OWN]),
        (format!("client_id = \"{CLIENT}\"\n"), "", ["", ""]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::in_dir(dir.path());
        std::fs::write(&paths.config_file, format!("config_version = 2\n{key}{accounts}")).unwrap();
        let store = open(&paths);
        move_client_id(&store);
        let config = store.snapshot();
        assert_eq!(config.old_client_id, None, "{key}{accounts}");
        let own: Vec<&str> = config.accounts.iter().map(|a| a.client_id.as_str()).collect();
        assert_eq!(own, taken.iter().take(config.accounts.len()).copied().collect::<Vec<_>>(), "{key}{accounts}");
        let tenants: Vec<&str> = config.accounts.iter().map(|a| a.tenant.as_str()).collect();
        if !accounts.is_empty() {
            let first_tenant = if taken[0].is_empty() { "organizations" } else { "" };
            assert_eq!(tenants, [first_tenant, "consumers"], "{key}{accounts}: a moved key has no tenant");
        }
        let written = std::fs::read_to_string(&paths.config_file).unwrap();
        assert!(!written.split("[[accounts]]").next().unwrap().contains("client_id"), "the top-level key is gone: {written}");
        assert_eq!(store.last_error(), "");

        let again = open(&paths);
        move_client_id(&again);
        assert_eq!(std::fs::read_to_string(&paths.config_file).unwrap(), written, "the second start changes nothing");
    }
}

/// A file with no top-level `client_id` is not written, and an unreadable one is left to its
/// own error.
#[test]
fn no_client_id_to_move_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    let text = "config_version = 2\n\n[[accounts]]\nid = \"3f9a1c0e5b7d\"\nlabel = \"Personal\"\n";
    std::fs::write(&paths.config_file, text).unwrap();
    move_client_id(&open(&paths));
    assert_eq!(std::fs::read_to_string(&paths.config_file).unwrap(), text);

    let unreadable = "config_version = 2\nclient_id = \"x\"\nthis is not [toml\n";
    std::fs::write(&paths.config_file, unreadable).unwrap();
    let store = open(&paths);
    let parse_error = store.last_error();
    move_client_id(&store);
    assert_eq!(store.last_error(), parse_error);
    assert_eq!(std::fs::read_to_string(&paths.config_file).unwrap(), unreadable);
}
