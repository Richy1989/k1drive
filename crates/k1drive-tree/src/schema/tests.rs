use rusqlite::Connection;

use crate::*;

/// The change cursor of the account's own file system is `cursor`.
fn write_cursor(store: &TreeStore, cursor: &str) {
    store.conn.execute("UPDATE cloud_file_systems SET change_cursor = ?1 WHERE cloud_file_system_id = 1", [cursor]).unwrap();
}

/// A store of a version no step starts from — a newer daemon's — is
/// rebuilt once, from a full listing, and then kept.
#[test]
fn a_store_of_a_version_with_no_step_is_rebuilt_once() {
    for version in ["1", "99"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tree.sqlite");
        write_cursor(&TreeStore::open(&path).unwrap(), "link-1");
        Connection::open(&path).unwrap().execute("UPDATE meta SET value = ?1 WHERE key = 'schema_version'", [version]).unwrap();
        let store = TreeStore::open(&path).unwrap();
        assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), None, "version {version}: the next cycle lists in full");
        assert_eq!(store.meta("schema_version").unwrap().as_deref(), Some(SCHEMA_VERSION));
        write_cursor(&store, "link-2");
        drop(store);
        assert_eq!(TreeStore::open(&path).unwrap().change_cursor(CloudFileSystemId::OWN).unwrap(), Some("link-2".into()), "version {version}: rebuilt once, then kept");
    }
}

/// A store that cannot be read as one is rebuilt, not an error at every
/// open: a file that is not a database, and a schema a crash cut short
/// (some tables, no `meta`).
#[test]
fn a_store_that_is_not_one_is_rebuilt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tree.sqlite");
    std::fs::write(&path, b"this is not sqlite at all, not even a little").unwrap();
    assert_eq!(TreeStore::open(&path).unwrap().change_cursor(CloudFileSystemId::OWN).unwrap(), None);

    let path = dir.path().join("cut-short.sqlite");
    Connection::open(&path).unwrap().execute_batch("CREATE TABLE items (id TEXT PRIMARY KEY);").unwrap();
    assert_eq!(TreeStore::open(&path).unwrap().meta("schema_version").unwrap().as_deref(), Some(SCHEMA_VERSION));
}

/// A new store has every table from the start: `pins` too, which nothing makes at first
/// use any more.
#[test]
fn a_new_store_has_the_pins() {
    let store = TreeStore::in_memory().unwrap();
    let has = |sql: &str| store.conn.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap() == 1;
    assert!(has("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'pins'"));
    assert_eq!(store.pins().unwrap(), Vec::new());
    store.set_pin(&crate::item_store::tests::listed_drive::reference("A"), true).unwrap();
    assert_eq!(store.pins().unwrap(), [crate::item_store::tests::listed_drive::reference("A")]);
}
