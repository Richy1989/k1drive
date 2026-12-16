use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::*;
use crate::item_store::tests::shown_items::{assert_counts_below_hold, show_listed_directory, show_listed_file, store_in_file_with_listed_root};
use crate::model::{ContentPresence, ContentVersion, ItemKind, ItemPlace, LocalItemId, LocalVersionChange};
use crate::{ActivityKind, ActivityRow, ConflictRow, TreeStore};

fn store_path(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("tree.sqlite")
}

/// The store at `path` says it is of `version` from now on.
fn set_stored_version(path: &Path, version: &str) {
    Connection::open(path).unwrap().execute("UPDATE meta SET value = ?1 WHERE key = 'schema_version'", [version]).unwrap();
}

fn stored_version(path: &Path) -> StoredVersion {
    read_stored_version(&Connection::open(path).unwrap()).unwrap()
}

#[test]
fn a_store_of_todays_version_is_used() {
    assert_eq!(decide_old_store(&StoredVersion::Version(SCHEMA_VERSION.to_owned())), OldStoreDecision::Use);

    let dir = tempfile::tempdir().unwrap();
    let path = store_path(&dir);
    let mut store = store_in_file_with_listed_root(&path);
    let file = show_listed_file(&mut store, "F", "R", "f", "h1");
    drop(store);
    assert_eq!(stored_version(&path), StoredVersion::Version(SCHEMA_VERSION.to_owned()));

    let (mut store, origin) = TreeStore::open_with_origin(&path).unwrap();
    assert_eq!(origin, StoreOrigin::Kept);
    assert!(store.item_store().find_item(file).unwrap().is_some(), "what it held is there");
    assert_eq!(store.change_cursor().unwrap(), Some("link".into()));
}

#[test]
fn a_store_of_an_older_version_is_rebuilt_and_never_migrated() {
    for version in ["8", "14", "15", "17", "19", "29", "30"] {
        assert_eq!(decide_old_store(&StoredVersion::Version(version.to_owned())), OldStoreDecision::Rebuild, "version {version}");

        let dir = tempfile::tempdir().unwrap();
        let path = store_path(&dir);
        let mut store = store_in_file_with_listed_root(&path);
        let file = show_listed_file(&mut store, "F", "R", "f", "h1");
        drop(store);
        set_stored_version(&path, version);
        assert_eq!(stored_version(&path), StoredVersion::Version(version.to_owned()));

        let (mut store, origin) = TreeStore::open_with_origin(&path).unwrap();
        assert_eq!(origin, StoreOrigin::MadeEmpty { loss: Some(RebuildLoss::default()) }, "version {version}");
        assert_eq!(store.item_store().find_item(file).unwrap(), None, "nothing of the old store is carried over");
        assert_eq!(store.change_cursor().unwrap(), None, "the first listing is a full one");
        assert_eq!(store.meta("schema_version").unwrap().as_deref(), Some(SCHEMA_VERSION));
        drop(store);
        assert_eq!(TreeStore::open_with_origin(&path).unwrap().1, StoreOrigin::Kept, "rebuilt once, then kept");
    }
}

/// What a column of a store of version 34 was named before it: the inverse of
/// [`decide_column_name_of_34`], to make the stores of the versions before.
fn column_name_before_34(column: &str) -> String {
    match column {
        "cloud_item_tag" => "onedrive_etag".to_owned(),
        "mismatched_item_tag" => "mismatched_etag".to_owned(),
        "item_tag" => "etag".to_owned(),
        "content_tag" => "ctag".to_owned(),
        _ => column.replace("cloud_", "onedrive_").replace("_content_tag", "_ctag"),
    }
}

/// Gives the store behind `conn`, made at version 34, the names it had before: its columns,
/// the indexes of `items` that named OneDrive and the keys of `meta` of the change feed.
fn name_as_before_34(conn: &Connection) {
    let names = |sql: &str| -> Vec<String> { conn.prepare(sql).unwrap().query_map([], |row| row.get(0)).unwrap().collect::<Result<_, _>>().unwrap() };
    let mut batch = "DROP INDEX items_cloud_item; DROP INDEX items_cloud_place; DROP INDEX items_cloud_folded_place; DROP INDEX items_changed_in_cloud;".to_owned();
    for table in names("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'") {
        for column in names(&format!("SELECT name FROM pragma_table_info('{table}')")) {
            assert!(!["onedrive", "ctag", "etag"].iter().any(|word| column.contains(word)), "{table}.{column}: a column of version 34 says the cloud's word");
            let before = column_name_before_34(&column);
            if before != column {
                assert_eq!(decide_column_name_of_34(&before).as_deref(), Some(column.as_str()), "{table}.{column}");
                batch.push_str(&format!("ALTER TABLE {table} RENAME COLUMN {column} TO {before};"));
            } else {
                assert_eq!(decide_column_name_of_34(&column), None, "{table}.{column}");
            }
        }
    }
    batch.push_str(
        "CREATE UNIQUE INDEX items_onedrive_item ON items(onedrive_drive_id, onedrive_item_id) WHERE onedrive_item_id IS NOT NULL;
         CREATE INDEX items_onedrive_place ON items(onedrive_parent_id, onedrive_name);
         CREATE INDEX items_onedrive_folded_place ON items(onedrive_parent_id, onedrive_folded_name);
         CREATE INDEX items_changed_in_onedrive ON items(local_item_id);
         UPDATE meta SET key = 'delta_link' WHERE key = 'change_cursor';
         UPDATE meta SET key = 'listing_next_link' WHERE key = 'listing_next_page';",
    );
    conn.execute_batch(&batch).unwrap();
}

/// Every row of every table but `items` and `meta`, as SQLite holds its values, whatever the
/// columns are named.
fn rows_of_tables(conn: &Connection) -> Vec<(String, Vec<String>)> {
    let tables: Vec<String> =
        conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT IN ('items', 'meta') ORDER BY name").unwrap().query_map([], |row| row.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    tables
        .into_iter()
        .map(|table| {
            let mut statement = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
            let width = statement.column_count();
            let mut rows: Vec<String> = statement
                .query_map([], |row| (0..width).map(|at| row.get::<_, rusqlite::types::Value>(at)).collect::<Result<Vec<_>, _>>().map(|values| format!("{values:?}")))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            rows.sort();
            (table, rows)
        })
        .collect()
}

/// Every table, index and trigger, as `sqlite_master` holds it.
fn whole_schema(conn: &Connection) -> Vec<(String, String, Option<String>)> {
    conn.prepare("SELECT type, name, sql FROM sqlite_master ORDER BY type, name").unwrap().query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).unwrap().collect::<Result<_, _>>().unwrap()
}

#[test]
fn a_column_of_a_store_before_34_is_named_as_the_clouds_and_any_other_keeps_its_name() {
    let cases = [
        ("onedrive_item_id", Some("cloud_item_id")),
        ("onedrive_ctag", Some("cloud_content_tag")),
        ("onedrive_etag", Some("cloud_item_tag")),
        ("synced_ctag", Some("synced_content_tag")),
        ("ctag", Some("content_tag")),
        ("etag", Some("item_tag")),
        ("mismatched_etag", Some("mismatched_item_tag")),
        ("mismatched_drive_id", None),
        ("local_name", None),
    ];
    for (column, renamed) in cases {
        assert_eq!(decide_column_name_of_34(column).as_deref(), renamed, "{column}");
    }
}

#[test]
fn a_store_of_a_version_before_is_migrated_in_place_and_keeps_what_it_held() {
    // Each is this build's without the columns of version 35, and but for 34 under the names
    // before version 34. Version 31: without the
    // columns of what a directory counts below it and without the triggers that keep them.
    // Version 32, of development builds: with two of the columns and triggers that kept
    // those. Version 33: with all of them.
    let older_shapes = [
        ("31", "ALTER TABLE items DROP COLUMN files_below; ALTER TABLE items DROP COLUMN online_only_below; ALTER TABLE items DROP COLUMN unsent_below;"),
        (
            "32",
            "ALTER TABLE items DROP COLUMN files_below;
             CREATE TRIGGER items_counts_below_insert AFTER INSERT ON items BEGIN SELECT 1; END;
             CREATE TRIGGER items_counts_below_update AFTER UPDATE ON items BEGIN SELECT 1; END;
             CREATE TRIGGER items_counts_below_delete AFTER DELETE ON items BEGIN SELECT 1; END;",
        ),
        ("33", ""),
        ("34", ""),
    ];
    for (version, shape) in older_shapes {
        assert_eq!(decide_old_store(&StoredVersion::Version(version.to_owned())), OldStoreDecision::Migrate, "version {version}");

        let dir = tempfile::tempdir().unwrap();
        let path = store_path(&dir);
        let mut store = store_in_file_with_listed_root(&path);
        let directory = show_listed_directory(&mut store, "D", "R", "d");
        let file = show_listed_file(&mut store, "F", "D", "f", "h1");
        let made = store.item_store().apply(&LocalVersionChange::Made { kind: ItemKind::File, place: ItemPlace { parent_local_item_id: directory, name: "new".into() }, content: Some(ContentVersion::ChangedHere { size: 0, mtime: 1, mtime_nsec: 0, change_count: 1 }), is_name_ignored: false, replaced: None }).unwrap();
        let rows = [directory, file, made].map(|item| store.item_store().find_item(item).unwrap());
        store.set_pin("F", true).unwrap();
        store.add_activity(&[ActivityRow { at: 1, kind: ActivityKind::Uploaded, path: "/d/f".into(), detail: String::new() }]).unwrap();
        store.add_conflicts(&[ConflictRow { at: 1, original: "/d/f".into(), kept_copy: "/d/f (copy)".into() }]).unwrap();
        // A file an upload of `f` left with other content: its tags are in columns version 34 renames.
        let left = crate::step_memory::MismatchedItem::of_answer(crate::item_store::tests::reference("BAD"), Some(&"c-h9".into()), None);
        assert_eq!(store.step_memory().remember_mismatched_item(file, &left).unwrap(), crate::step_memory::MismatchedItemStanding::LeftToRemove);
        drop(store);
        let conn = Connection::open(&path).unwrap();
        if version != "34" {
            conn.execute_batch("DROP TRIGGER items_counts_below_insert; DROP TRIGGER items_counts_below_update; DROP TRIGGER items_counts_below_delete;").unwrap();
        }
        conn.execute_batch(shape).unwrap();
        for (table, column) in COLUMNS_OF_35 {
            let name = column.split_whitespace().next().unwrap();
            conn.execute_batch(&format!("ALTER TABLE {table} DROP COLUMN {name};")).unwrap();
        }
        if version != "34" {
            name_as_before_34(&conn);
        }
        let held = rows_of_tables(&conn);
        drop(conn);
        set_stored_version(&path, version);

        let (mut store, origin) = TreeStore::open_with_origin(&path).unwrap();
        assert_eq!(origin, StoreOrigin::Kept, "version {version}: nothing is rebuilt, no full listing follows");
        assert_eq!(store.meta("schema_version").unwrap().as_deref(), Some(SCHEMA_VERSION));
        assert_eq!([directory, file, made].map(|item| store.item_store().find_item(item).unwrap()), rows, "the rows are as they were");
        assert_eq!(store.change_cursor().unwrap(), Some("link".into()), "the listing goes on from where it was");
        assert_eq!(store.pins().unwrap(), ["F".to_owned()], "the pins are kept");
        assert_eq!(rows_of_tables(&store.conn), held, "version {version}: the pins, the activity, the conflicts and the step memory are as they were");
        let counts = store.item_store().reader().find_counts_below(directory).unwrap();
        assert_eq!((counts.files, counts.online_only_files, counts.unsent_items), (1, 1, 1), "version {version}: counted from the rows");
        assert_counts_below_hold(&mut store);
        store.item_store().set_content_presence(file, ContentPresence::OnDisk).unwrap();
        assert_counts_below_hold(&mut store);
        assert_eq!(store.item_store().reader().find_counts_below(LocalItemId::ROOT).unwrap().online_only_files, 0, "and kept by the triggers from then on");

        // The columns and the triggers are those of a store made at this version.
        let made = TreeStore::in_memory().unwrap();
        let trigger_sql = |conn: &Connection| -> Vec<String> {
            let mut statement = conn.prepare("SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'items_counts_below_%' ORDER BY name").unwrap();
            statement.query_map([], |row| row.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
        };
        assert_eq!(trigger_sql(&store.conn), trigger_sql(&made.conn), "version {version}");
        assert_eq!(trigger_sql(&made.conn).len(), 3);
        let item_columns = |conn: &Connection| -> Vec<(String, String, bool, Option<String>)> {
            let mut statement = conn.prepare("SELECT name, type, \"notnull\", dflt_value FROM pragma_table_info('items') ORDER BY name").unwrap();
            statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))).unwrap().collect::<Result<_, _>>().unwrap()
        };
        assert_eq!(item_columns(&store.conn), item_columns(&made.conn), "version {version}");
        if version == "33" || version == "34" {
            assert_eq!(whole_schema(&store.conn), whole_schema(&made.conn), "every table, index and trigger is a new store's");
        }
        drop(store);
        assert_eq!(TreeStore::open_with_origin(&path).unwrap().1, StoreOrigin::Kept, "migrated once, then used");
    }
}

#[test]
fn a_store_of_an_unknown_version_is_rebuilt() {
    assert_eq!(decide_old_store(&StoredVersion::Version("99".to_owned())), OldStoreDecision::Rebuild, "a newer daemon's");
    assert_eq!(decide_old_store(&StoredVersion::Version(String::new())), OldStoreDecision::Rebuild);
    assert_eq!(decide_old_store(&StoredVersion::NoVersion), OldStoreDecision::Rebuild);

    // Tables and no `meta`: a build that died while it made them. And a `meta` with no version.
    let dir = tempfile::tempdir().unwrap();
    let path = store_path(&dir);
    Connection::open(&path).unwrap().execute_batch("CREATE TABLE items (id TEXT PRIMARY KEY);").unwrap();
    assert_eq!(stored_version(&path), StoredVersion::NoVersion);
    assert_eq!(TreeStore::open_with_origin(&path).unwrap().1, StoreOrigin::MadeEmpty { loss: None }, "its one table is of another shape: nothing is counted");
    Connection::open(&path).unwrap().execute("DELETE FROM meta WHERE key = 'schema_version'", []).unwrap();
    assert_eq!(stored_version(&path), StoredVersion::NoVersion);
    let (store, origin) = TreeStore::open_with_origin(&path).unwrap();
    assert!(matches!(origin, StoreOrigin::MadeEmpty { loss: Some(_) }));
    assert_eq!(store.meta("schema_version").unwrap().as_deref(), Some(SCHEMA_VERSION));
}

#[test]
fn a_file_that_is_no_database_is_rebuilt() {
    assert_eq!(decide_old_store(&StoredVersion::NotADatabase), OldStoreDecision::Rebuild);

    let dir = tempfile::tempdir().unwrap();
    let path = store_path(&dir);
    std::fs::write(&path, b"this is not sqlite at all, not even a little").unwrap();
    assert_eq!(stored_version(&path), StoredVersion::NotADatabase);
    let (store, origin) = TreeStore::open_with_origin(&path).unwrap();
    assert_eq!(origin, StoreOrigin::MadeEmpty { loss: None }, "nothing can be counted in it");
    assert_eq!(store.meta("schema_version").unwrap().as_deref(), Some(SCHEMA_VERSION));
}

#[test]
fn a_store_that_cannot_be_read_for_another_reason_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = store_path(&dir);
    drop(store_in_file_with_listed_root(&path));
    set_stored_version(&path, "19");
    let bytes = std::fs::read(&path).unwrap();
    // The directory too: SQLite opens a file it may not write for reading alone.
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();

    let opened = TreeStore::open_with_origin(&path);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(opened.is_err(), "no store is made over one that cannot be read");
    assert_eq!(std::fs::read(&path).unwrap(), bytes, "the file is as it was");
    assert_eq!(stored_version(&path), StoredVersion::Version("19".to_owned()));
}

#[test]
fn where_there_is_no_store_one_is_made() {
    assert_eq!(decide_old_store(&StoredVersion::NoStore), OldStoreDecision::Make);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("made/with/its/directory/tree.sqlite");
    let (store, origin) = TreeStore::open_with_origin(&path).unwrap();
    assert_eq!(origin, StoreOrigin::MadeEmpty { loss: None });
    assert_eq!(store.meta("schema_version").unwrap().as_deref(), Some(SCHEMA_VERSION));

    // A file with nothing in it is a database with no table.
    let path = store_path(&dir);
    std::fs::write(&path, b"").unwrap();
    assert_eq!(stored_version(&path), StoredVersion::NoStore);
    assert_eq!(TreeStore::open_with_origin(&path).unwrap().1, StoreOrigin::MadeEmpty { loss: None });
}

#[test]
fn a_rebuild_counts_what_it_loses_before_the_file_goes() {
    let dir = tempfile::tempdir().unwrap();
    let path = store_path(&dir);
    let mut store = store_in_file_with_listed_root(&path);
    let removed = show_listed_file(&mut store, "F", "R", "removed", "h1");
    let moved = show_listed_file(&mut store, "G", "R", "moved", "h2");
    let moved_on_disk = show_listed_file(&mut store, "H", "R", "moved-on-disk", "h3");
    show_listed_file(&mut store, "S", "R", "synced", "h4");
    let in_root = |name: &str| ItemPlace { parent_local_item_id: LocalItemId::ROOT, name: name.into() };
    let content = Some(ContentVersion::ChangedHere { size: 1, mtime: 1, mtime_nsec: 0, change_count: 1 });
    store.item_store().apply(&LocalVersionChange::Made { kind: ItemKind::File, place: in_root("made-here"), content, is_name_ignored: false, replaced: None }).unwrap();
    store.item_store().set_content_presence(moved_on_disk, crate::ContentPresence::OnDisk).unwrap();
    store.item_store().apply(&LocalVersionChange::Removed { item: removed }).unwrap();
    for (item, name) in [(moved, "moved-away"), (moved_on_disk, "moved-on-disk-away")] {
        store.item_store().apply(&LocalVersionChange::Moved { item, place: in_root(name), is_name_ignored: false }).unwrap();
    }
    for pinned in [removed, moved] {
        store.item_store().set_item_pin(pinned, true).unwrap();
    }
    let event = |path: &str| ActivityRow { at: 1, kind: ActivityKind::Uploaded, path: path.into(), detail: String::new() };
    store.add_activity(&[event("a"), event("b"), event("c")]).unwrap();
    store.add_conflicts(&[ConflictRow { at: 1, original: "/f".into(), kept_copy: "/f (copy)".into() }]).unwrap();
    // What the tables of an older version hold of what is unsent and of sessions: a store of this build's version has neither table.
    store
        .bench_sql(
            "CREATE TABLE outbox (kind TEXT, rel TEXT, state TEXT, handle BLOB);
             CREATE TABLE upload_sessions (url TEXT, parent TEXT, name TEXT, opened INTEGER);
             INSERT INTO outbox (kind, rel, state) VALUES ('delete', 'gone', 'pending'), ('move', 'no-object', 'pending'), ('create', 'new', 'pending');
             INSERT INTO outbox (kind, rel, state, handle) VALUES ('move', 'has-object', 'pending', x'01');
             INSERT INTO upload_sessions (url, parent, name, opened) VALUES ('https://session/1', 'R', 'new', 1);",
        )
        .unwrap();
    let expected = RebuildLoss { pins: 2, activity_events: 3, conflicts: 1, unsent_changes_not_on_disk: 4, open_upload_sessions: 1 };
    assert_eq!(count_rebuild_loss(&store.conn), Some(expected), "a removal and a move of a file not on disk, in the rows and in the outbox");
    drop(store);

    // A store of this build's version loses nothing: it is kept.
    assert_eq!(TreeStore::open_with_origin(&path).unwrap().1, StoreOrigin::Kept);
    set_stored_version(&path, "19");
    let (store, origin) = TreeStore::open_with_origin(&path).unwrap();
    assert_eq!(origin, StoreOrigin::MadeEmpty { loss: Some(expected) });
    assert_eq!(count_rebuild_loss(&store.conn), Some(RebuildLoss::default()), "and the store that was made holds none of it");

    // Tables of another shape: nothing is answered rather than a wrong count.
    let other = Connection::open_in_memory().unwrap();
    other.execute_batch("CREATE TABLE outbox (seq INTEGER PRIMARY KEY); CREATE TABLE pins (id TEXT);").unwrap();
    assert_eq!(count_rebuild_loss(&other), None);
    assert_eq!(count_rebuild_loss(&Connection::open_in_memory().unwrap()), Some(RebuildLoss::default()), "no table holds nothing");
}

/// A store of the older version `version` at `path`, with the old table of upload
/// sessions holding `urls`.
fn make_old_store_with_sessions(path: &Path, version: &str, urls: &[&str]) {
    drop(store_in_file_with_listed_root(path));
    set_stored_version(path, version);
    let conn = Connection::open(path).unwrap();
    conn.execute_batch("CREATE TABLE IF NOT EXISTS upload_sessions (url TEXT PRIMARY KEY, parent TEXT, name TEXT, opened INTEGER NOT NULL);").unwrap();
    for url in urls {
        conn.execute("INSERT INTO upload_sessions (url, opened) VALUES (?1, 0)", [url]).unwrap();
    }
}

#[test]
fn the_version_a_stores_file_says_is_read_without_changing_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = store_path(&dir);
    assert_eq!(find_stored_version(&path).unwrap(), StoredVersion::NoStore, "no file");
    assert!(!path.exists(), "and none is made by the question");

    drop(store_in_file_with_listed_root(&path));
    assert_eq!(find_stored_version(&path).unwrap(), StoredVersion::Version(SCHEMA_VERSION.to_owned()));
    set_stored_version(&path, "14");
    let before = std::fs::read(&path).unwrap();
    assert_eq!(find_stored_version(&path).unwrap(), StoredVersion::Version("14".to_owned()));
    assert_eq!(std::fs::read(&path).unwrap(), before, "the file is as it was");

    let no_database = dir.path().join("notes.txt");
    std::fs::write(&no_database, vec![b'x'; 4096]).unwrap();
    assert_eq!(find_stored_version(&no_database).unwrap(), StoredVersion::NotADatabase);
}

#[test]
fn a_stores_file_that_cannot_be_opened_is_an_error_and_no_version() {
    let dir = tempfile::tempdir().unwrap();
    // A directory where the file should be: no finding of a version, a failure.
    let path = dir.path().join("tree.sqlite");
    std::fs::create_dir(&path).unwrap();
    assert!(find_stored_version(&path).is_err());
}

#[test]
fn the_upload_sessions_of_a_store_of_an_older_version_are_listed_from_both_tables() {
    let dir = tempfile::tempdir().unwrap();
    let path = store_path(&dir);
    make_old_store_with_sessions(&path, "19", &["https://up/1", "https://up/2"]);
    // What the steps remember, where the old store has that table: a session beside one row with none.
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("DROP TABLE IF EXISTS step_memory; CREATE TABLE step_memory (local_item_id INTEGER PRIMARY KEY, session_address TEXT); INSERT INTO step_memory VALUES (1, 'https://up/3'), (2, NULL);").unwrap();
    drop(conn);
    let before = std::fs::read(&path).unwrap();

    let mut sessions = list_old_store_upload_sessions(&path).unwrap();
    sessions.sort();

    assert_eq!(sessions, ["https://up/1", "https://up/2", "https://up/3"]);
    assert_eq!(std::fs::read(&path).unwrap(), before, "the file is not changed");
}

#[test]
fn no_upload_session_is_listed_where_none_is_to_cancel() {
    let dir = tempfile::tempdir().unwrap();
    assert!(list_old_store_upload_sessions(&store_path(&dir)).unwrap().is_empty(), "no file");

    // A store of this build's version goes on with its sessions: none is listed, whatever it holds.
    let todays = dir.path().join("todays.sqlite");
    make_old_store_with_sessions(&todays, SCHEMA_VERSION, &["https://up/kept"]);
    assert!(list_old_store_upload_sessions(&todays).unwrap().is_empty());

    let no_database = dir.path().join("notes.txt");
    std::fs::write(&no_database, vec![b'x'; 4096]).unwrap();
    assert!(list_old_store_upload_sessions(&no_database).unwrap().is_empty());

    // An older store with neither table, and one whose table has another shape.
    let bare = dir.path().join("bare.sqlite");
    drop(store_in_file_with_listed_root(&bare));
    set_stored_version(&bare, "8");
    Connection::open(&bare).unwrap().execute_batch("DROP TABLE IF EXISTS upload_sessions; DROP TABLE IF EXISTS step_memory;").unwrap();
    assert!(list_old_store_upload_sessions(&bare).unwrap().is_empty());
    Connection::open(&bare).unwrap().execute_batch("CREATE TABLE upload_sessions (address TEXT);").unwrap();
    assert!(list_old_store_upload_sessions(&bare).unwrap().is_empty(), "a shape that cannot be read holds nothing to cancel");
}
