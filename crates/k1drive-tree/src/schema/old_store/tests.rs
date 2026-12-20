use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::*;
use crate::item_store::tests::shown_items::{assert_counts_below_hold, bound, show_listed_directory, show_listed_file, store_in_file_with_listed_root};
use crate::model::{ContentPresence, ContentVersion, ItemKind, ItemPlace, LocalItemId, LocalVersionChange};
use crate::{ActivityKind, ActivityRow, ConflictRow, TreeStore};

fn store_path(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("tree.sqlite")
}

/// What makes a store of this build one of before version 36: no index of web links, and the
/// triggers of a row's parents, by which the cloud had items only below a directory.
const UNDO_36: &str = "DROP INDEX items_web_links; DROP TRIGGER items_parent_directory_insert; DROP TRIGGER items_parent_directory_update;
    CREATE TRIGGER items_parent_directory_insert BEFORE INSERT ON items
        WHEN NEW.cloud_parent_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM items WHERE local_item_id = NEW.cloud_parent_id AND kind = 'directory')
        BEGIN SELECT RAISE(ABORT, 'items: a row''s parent is the row of a directory'); END;
    CREATE TRIGGER items_parent_directory_update BEFORE UPDATE OF cloud_parent_id ON items
        WHEN NEW.cloud_parent_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM items WHERE local_item_id = NEW.cloud_parent_id AND kind = 'directory')
        BEGIN SELECT RAISE(ABORT, 'items: a row''s parent is the row of a directory'); END;";

/// What makes a store of this build one of version 36.
const UNDO_36_NEXTCLOUD_1: &str = "DROP TRIGGER listed_folders_item_gone; DROP TRIGGER listed_folders_cloud_gone;
    DROP TRIGGER listed_folders_item_left; DROP TRIGGER listed_folders_item_confirmed; DROP INDEX items_cloud_directories; DROP TABLE listed_folders;";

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
    for version in ["8", "14", "15", "17", "19", "29", "30", "32"] {
        assert_eq!(decide_old_store(&StoredVersion::Version(version.to_owned())), OldStoreDecision::Rebuild, "version {version}");

        let dir = tempfile::tempdir().unwrap();
        let path = store_path(&dir);
        let mut store = store_in_file_with_listed_root(&path);
        let file = show_listed_file(&mut store, "F", "R", "f", "h1");
        drop(store);
        set_stored_version(&path, version);
        assert_eq!(stored_version(&path), StoredVersion::Version(version.to_owned()));

        let (mut store, origin) = TreeStore::open_with_origin(&path).unwrap();
        assert_eq!(origin, StoreOrigin::MadeEmpty, "version {version}");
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

/// Every row of every table but `items`, `meta` and the one this version adds, as SQLite holds its values, whatever the
/// columns are named.
fn rows_of_tables(conn: &Connection) -> Vec<(String, Vec<String>)> {
    let tables: Vec<String> =
        conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT IN ('items', 'meta', 'listed_folders') ORDER BY name").unwrap().query_map([], |row| row.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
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
    // Each is this build's without what this fork adds ([`UNDO_36_NEXTCLOUD_1`]), but for 36 with
    // what version 36 made undone ([`UNDO_36`]), but for 35 without
    // the columns of version 35, and but for 34 and 35 under the names before version 34. Version 31: without the
    // columns of what a directory counts below it and without the triggers that keep them.
    // Version 33: with all of them.
    let older_shapes = [
        ("31", "ALTER TABLE items DROP COLUMN files_below; ALTER TABLE items DROP COLUMN online_only_below; ALTER TABLE items DROP COLUMN unsent_below;"),
        ("33", ""),
        ("34", ""),
        ("35", ""),
        ("36", ""),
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
        conn.execute_batch(UNDO_36_NEXTCLOUD_1).unwrap();
        let is_before_34 = !matches!(version, "34" | "35" | "36");
        if is_before_34 {
            conn.execute_batch("DROP TRIGGER items_counts_below_insert; DROP TRIGGER items_counts_below_update; DROP TRIGGER items_counts_below_delete;").unwrap();
        }
        if version != "36" {
            conn.execute_batch(UNDO_36).unwrap();
        }
        conn.execute_batch(shape).unwrap();
        for (table, column) in COLUMNS_OF_35.iter().filter(|_| !matches!(version, "35" | "36")) {
            let name = column.split_whitespace().next().unwrap();
            conn.execute_batch(&format!("ALTER TABLE {table} DROP COLUMN {name};")).unwrap();
        }
        if is_before_34 {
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
        assert_eq!(store.meta("full_listing_requested").unwrap(), None, "version {version}: no notebook, no full listing");
        assert_eq!(store.pins().unwrap(), ["F".to_owned()], "the pins are kept");
        assert_eq!(rows_of_tables(&store.conn), held, "version {version}: the pins, the activity, the conflicts and the step memory are as they were");
        let counts = store.item_store().reader().find_counts_below(directory).unwrap();
        assert_eq!((counts.files, counts.online_only_files, counts.unsent_items), (1, 1, 1), "version {version}: counted from the rows");
        let unsent: Vec<_> = store.item_store().list_unsent(None, 10).unwrap().iter().map(|item| item.local_item_id).collect();
        assert_eq!(unsent, [made], "version {version}: what was not sent is still to be sent");
        assert_eq!(store.conn.query_row("SELECT count(*) FROM listed_folders", [], |row| row.get::<_, i64>(0)).unwrap(), 0, "version {version}: every folder is to be listed");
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
        if version != "31" {
            assert_eq!(whole_schema(&store.conn), whole_schema(&made.conn), "every table, index and trigger is a new store's");
        }
        drop(store);
        assert_eq!(TreeStore::open_with_origin(&path).unwrap().1, StoreOrigin::Kept, "migrated once, then used");
    }
}

/// A store before 36 has a OneNote notebook as a directory, and what is in it below that. The
/// rows are kept, the notebook one the folder cannot show; one full listing is asked for, and
/// the page that names the notebook makes its row the file, what is in it staying below.
#[test]
fn a_store_before_36_that_holds_a_notebook_as_a_directory_has_it_as_a_file_after_one_full_listing() {
    use crate::item_store::tests::listed_drive::{listed_directory, listed_file, listed_notebook, listed_root, not_placed, write_listing_of_changes};
    use crate::model::{FolderVisibility, Placement, SkipReason};
    for version in ["34", "35"] {
        let dir = tempfile::tempdir().unwrap();
        let path = store_path(&dir);
        let mut store = store_in_file_with_listed_root(&path);
        let docs = show_listed_directory(&mut store, "D", "R", "docs");
        let section = listed_file("S", "NB", "Untitled Section.one", (3, "h1"), "e-S");
        write_listing_of_changes(&mut store, &[not_placed(listed_directory("NB", "D", "Notes", "e-NB")), section.clone()]);
        drop(store);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(UNDO_36_NEXTCLOUD_1).unwrap();
        conn.execute_batch(UNDO_36).unwrap();
        conn.execute("UPDATE items SET placement = 'skipped:onenote' WHERE cloud_item_id = 'NB'", []).unwrap();
        for (table, column) in COLUMNS_OF_35.iter().filter(|_| version == "34") {
            let name = column.split_whitespace().next().unwrap();
            conn.execute_batch(&format!("ALTER TABLE {table} DROP COLUMN {name};")).unwrap();
        }
        drop(conn);
        set_stored_version(&path, version);

        let (mut store, origin) = TreeStore::open_with_origin(&path).unwrap();
        assert_eq!(origin, StoreOrigin::Kept, "version {version}");
        assert!(store.meta("full_listing_requested").unwrap().is_some(), "version {version}: a full listing is asked for");
        assert_eq!(store.change_cursor().unwrap(), Some("link".into()));
        let before = bound(&mut store, "NB");
        assert_eq!((before.kind, before.placement), (ItemKind::Directory, Placement::Skipped(SkipReason::Unsupported)));
        let never_shown = store.item_store().reader().find_cloud_items_never_shown_below(docs).unwrap();
        assert_eq!(never_shown, crate::ItemsNeverShown::CannotBeShown, "version {version}: until the listing the directory that holds it is not removed");

        let listing = store.item_store().begin_full_listing().unwrap();
        let page = [listed_root(), listed_directory("D", "R", "docs", "e-D"), section, listed_notebook("NB", "D", "Notes")];
        let outcome = store.item_store().write_listed_changes(listing.id, &page, listing.began_at_count, &crate::ChangePageEnd::UpToDate("link-2".into())).unwrap();
        assert!(outcome.changes.iter().all(|change| *change == crate::ListedChangeOutcome::Written), "version {version}: {outcome:?}");
        let notebook = bound(&mut store, "NB");
        assert_eq!((notebook.local_item_id, notebook.kind, notebook.placement), (before.local_item_id, ItemKind::File, Placement::Placed));
        assert_eq!(notebook.cloud.unwrap().place, Some(ItemPlace { parent_local_item_id: docs, name: "Notes.onenote.html".into() }));
        assert_eq!(bound(&mut store, "S").cloud.unwrap().place.unwrap().parent_local_item_id, before.local_item_id);
        assert_eq!(store.item_store().find_folder_visibility(before.local_item_id).unwrap(), FolderVisibility::CanBeShown);
        assert_eq!(store.meta("full_listing_requested").unwrap(), None, "version {version}: and none is asked for again");
        crate::item_store::tests::shown_items::show(&mut store, "NB");
        crate::item_store::tests::shown_items::assert_rules_hold(&mut store);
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
    assert_eq!(TreeStore::open_with_origin(&path).unwrap().1, StoreOrigin::MadeEmpty);
    Connection::open(&path).unwrap().execute("DELETE FROM meta WHERE key = 'schema_version'", []).unwrap();
    assert_eq!(stored_version(&path), StoredVersion::NoVersion);
    let (store, origin) = TreeStore::open_with_origin(&path).unwrap();
    assert_eq!(origin, StoreOrigin::MadeEmpty);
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
    assert_eq!(origin, StoreOrigin::MadeEmpty);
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
    assert_eq!(origin, StoreOrigin::MadeEmpty);
    assert_eq!(store.meta("schema_version").unwrap().as_deref(), Some(SCHEMA_VERSION));

    // A file with nothing in it is a database with no table.
    let path = store_path(&dir);
    std::fs::write(&path, b"").unwrap();
    assert_eq!(stored_version(&path), StoredVersion::NoStore);
    assert_eq!(TreeStore::open_with_origin(&path).unwrap().1, StoreOrigin::MadeEmpty);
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

/// A step of the migration that cannot be done stands for a death in the middle of it: nothing of
/// the migration is in the file, and what was not sent is there. The next start migrates it.
#[test]
fn a_store_being_migrated_when_the_daemon_dies_is_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let path = store_path(&dir);
    let mut store = store_in_file_with_listed_root(&path);
    let place = ItemPlace { parent_local_item_id: LocalItemId::ROOT, name: "new".into() };
    let content = Some(ContentVersion::ChangedHere { size: 0, mtime: 1, mtime_nsec: 0, change_count: 1 });
    let made = store.item_store().apply(&LocalVersionChange::Made { kind: ItemKind::File, place, content, is_name_ignored: false, replaced: None }).unwrap();
    drop(store);
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(UNDO_36_NEXTCLOUD_1).unwrap();
    // The table can be made, and the second trigger after it cannot.
    conn.execute_batch("CREATE TRIGGER listed_folders_cloud_gone AFTER DELETE ON meta BEGIN SELECT 1; END;").unwrap();
    let before = whole_schema(&conn);
    drop(conn);
    set_stored_version(&path, "36");

    assert!(TreeStore::open_with_origin(&path).is_err(), "it is not used, and no other is made in its place");
    assert_eq!(stored_version(&path), StoredVersion::Version("36".to_owned()));
    let conn = Connection::open(&path).unwrap();
    assert_eq!(whole_schema(&conn), before);
    conn.execute_batch("DROP TRIGGER listed_folders_cloud_gone;").unwrap();
    drop(conn);

    let (mut store, origin) = TreeStore::open_with_origin(&path).unwrap();
    assert_eq!(origin, StoreOrigin::Kept);
    assert_eq!(store.item_store().list_unsent(None, 10).unwrap().iter().map(|item| item.local_item_id).collect::<Vec<_>>(), [made]);
}
