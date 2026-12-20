use super::*;
use crate::TreeStore;

#[test]
fn the_first_mark_is_kept_and_another_is_told_until_the_first_is_back() {
    let store = TreeStore::in_memory().unwrap();
    let compare = |mark| (compare_server_state(&store.conn, Some(mark)).unwrap(), is_server_restored(&store.conn).unwrap());
    assert_eq!(compare("a"), (ServerState::Same, false));
    assert_eq!(compare("a"), (ServerState::Same, false));
    assert_eq!(compare("b"), (ServerState::Another, true));
    assert_eq!(compare("b"), (ServerState::Another, true), "it is not taken over");
    assert_eq!(compare("a"), (ServerState::Same, false));
}

#[test]
fn an_empty_mark_is_one_and_a_mark_not_said_is_told() {
    let store = TreeStore::in_memory().unwrap();
    let compare = |mark| compare_server_state(&store.conn, mark).unwrap();
    assert_eq!(compare(None), ServerState::Same, "a server that has none");
    assert_eq!(compare(Some("")), ServerState::Same);
    assert_eq!(compare(None), ServerState::NotSaid);
    assert!(!is_server_restored(&store.conn).unwrap());
    assert_eq!(compare(Some("a")), ServerState::Another);
    assert_eq!(compare(None), ServerState::NotSaid);
    assert!(is_server_restored(&store.conn).unwrap(), "an answer that says nothing ends nothing");
}
