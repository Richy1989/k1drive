use super::*;
use crate::TreeStore;

#[test]
fn the_first_mark_is_kept_and_another_is_told_until_the_first_is_back() {
    let store = TreeStore::in_memory().unwrap();
    let compare = |mark| (compare_server_state(&store.conn, Some(mark), true).unwrap(), is_server_restored(&store.conn).unwrap());
    assert_eq!(compare("a"), (ServerState::Same, false));
    assert_eq!(compare("a"), (ServerState::Same, false));
    assert_eq!(compare("b"), (ServerState::Another, true));
    assert_eq!(compare("b"), (ServerState::Another, true), "it is not taken over");
    assert_eq!(compare("a"), (ServerState::Same, false));
}

#[test]
fn an_empty_mark_is_one_and_a_mark_not_said_is_told() {
    let store = TreeStore::in_memory().unwrap();
    let compare = |mark| compare_server_state(&store.conn, mark, false).unwrap();
    assert_eq!(compare(None), ServerState::Same, "a server that has none");
    assert_eq!(compare(Some("")), ServerState::Same);
    assert_eq!(compare(None), ServerState::NotSaid);
    assert_eq!(compare(Some("a")), ServerState::Another);
    assert_eq!(compare(None), ServerState::NotSaid);
    assert!(is_server_restored(&store.conn).unwrap(), "an answer that says nothing ends nothing");
}

#[test]
fn a_restore_hold_survives_a_restart_and_late_folder_answers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tree.db");
    {
        let store = TreeStore::open(&path).unwrap();
        assert_eq!(compare_server_state(&store.conn, Some("A"), true).unwrap(), ServerState::Same);
        assert_eq!(compare_server_state(&store.conn, Some("B"), false).unwrap(), ServerState::Another);
    }
    let store = TreeStore::open(&path).unwrap();
    assert_eq!(compare_server_state(&store.conn, Some("A"), false).unwrap(), ServerState::Another);
    assert!(is_server_restored(&store.conn).unwrap());
    assert_eq!(compare_server_state(&store.conn, Some("A"), true).unwrap(), ServerState::Same);
    assert!(!is_server_restored(&store.conn).unwrap());
}

/// Nothing says then that the copies here are not the only ones.
#[test]
fn a_mark_that_is_not_said_any_more_holds_like_another_one() {
    let store = TreeStore::in_memory().unwrap();
    let compare = |mark, starts| (compare_server_state(&store.conn, mark, starts).unwrap(), is_server_restored(&store.conn).unwrap());
    assert_eq!(compare(None, true), (ServerState::Same, false), "a server that never had one");
    assert_eq!(compare(Some("a"), true), (ServerState::Same, false));
    assert_eq!(compare(None, true), (ServerState::NotSaid, true));
    assert_eq!(compare(Some("a"), false), (ServerState::Another, true), "only the start of a listing ends it");
    assert_eq!(compare(Some("a"), true), (ServerState::Same, false));
}
