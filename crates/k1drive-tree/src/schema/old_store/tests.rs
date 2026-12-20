use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::*;
use crate::item_store::tests::shown_items::{assert_counts_below_hold, bound, show_listed_directory, show_listed_file, store_in_file_with_listed_root};
use crate::model::{ContentPresence, ContentVersion, ItemKind, ItemPlace, LocalItemId, LocalVersionChange};
use crate::{ActivityKind, ActivityRow, ConflictRow, CloudFileSystemId, TreeStore};

fn store_path(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("tree.sqlite")
}

/// What makes a store of this build one without this fork's table.
const UNDO_LISTED_FOLDERS: &str = "DROP TRIGGER listed_folders_item_gone; DROP TRIGGER listed_folders_cloud_gone;
    DROP TRIGGER listed_folders_item_left; DROP TRIGGER listed_folders_item_confirmed; DROP INDEX items_cloud_directories; DROP TABLE listed_folders;";

/// What makes a store of the shape of version 35 one of the first shape of version 36, before its
/// release: the index of web links and today's triggers of a row's parents, and no shared folders.
fn first_shape_of_36() -> String {
    format!("DROP TRIGGER items_parent_directory_insert; DROP TRIGGER items_parent_directory_update; {} {}", parent_triggers(), web_links_index())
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
    assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), Some("link".into()));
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
        assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), None, "the first listing is a full one");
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

/// Gives the store behind `conn`, made at this build's version, the shape of version 35: what is
/// known of the account's own cloud file system in `meta`, no table of them and no column that says
/// a row's, no confirmation of a removal, the pins by the item id alone, no index of web links, and
/// the triggers of a row's parents by which the cloud had items only below a directory.
fn shape_as_before_36(conn: &Connection) {
    conn.execute_batch(
        "INSERT INTO meta (key, value) SELECT 'drive_id', drive_id FROM cloud_file_systems WHERE drive_id IS NOT NULL
             UNION ALL SELECT 'root_item_id', folder_id FROM cloud_file_systems WHERE folder_id IS NOT NULL
             UNION ALL SELECT 'change_cursor', change_cursor FROM cloud_file_systems WHERE change_cursor IS NOT NULL
             UNION ALL SELECT 'listing_under_way', CAST(listing_id AS TEXT) FROM cloud_file_systems WHERE listing_id IS NOT NULL
             UNION ALL SELECT 'full_listing_under_way', CAST(listing_id AS TEXT) FROM cloud_file_systems WHERE is_listing_full
             UNION ALL SELECT 'listing_began_at_count', CAST(listing_began_at_count AS TEXT) FROM cloud_file_systems WHERE listing_id IS NOT NULL
             UNION ALL SELECT 'listing_next_page', listing_next_page FROM cloud_file_systems WHERE listing_next_page IS NOT NULL;
         DROP TRIGGER items_parent_kept; DROP TRIGGER cloud_file_systems_kept; DROP TABLE cloud_file_systems;
         DROP INDEX items_cloud_file_system; ALTER TABLE items DROP COLUMN cloud_file_system_id;
         CREATE INDEX items_seen_in_full_listing ON items(seen_in_full_listing) WHERE cloud_parent_id IS NOT NULL;
         CREATE TRIGGER items_parent_kept BEFORE DELETE ON items WHEN OLD.local_item_id = 1
             BEGIN SELECT RAISE(ABORT, 'items: the root''s row is not deleted'); END;
         ALTER TABLE step_memory DROP COLUMN is_removal_confirmed;
         CREATE TABLE pins_of_35 (id TEXT PRIMARY KEY, is_kept INTEGER NOT NULL DEFAULT 1);
         INSERT INTO pins_of_35 (id, is_kept) SELECT id, is_kept FROM pins; DROP TABLE pins; ALTER TABLE pins_of_35 RENAME TO pins;
         DROP INDEX items_web_links; DROP TRIGGER items_parent_directory_insert; DROP TRIGGER items_parent_directory_update;
         CREATE TRIGGER items_parent_directory_insert BEFORE INSERT ON items
             WHEN NEW.cloud_parent_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM items WHERE local_item_id = NEW.cloud_parent_id AND kind = 'directory')
             BEGIN SELECT RAISE(ABORT, 'items: a row''s parent is the row of a directory'); END;
         CREATE TRIGGER items_parent_directory_update BEFORE UPDATE OF cloud_parent_id ON items
             WHEN NEW.cloud_parent_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM items WHERE local_item_id = NEW.cloud_parent_id AND kind = 'directory')
             BEGIN SELECT RAISE(ABORT, 'items: a row''s parent is the row of a directory'); END;",
    )
    .unwrap();
}

/// Every row of every table but `items`, `meta`, `pins`, this fork's `listed_folders` and the cloud file systems', as SQLite holds its values,
/// whatever the columns are named; but the null a column version 36 added has in every row.
fn rows_of_tables(conn: &Connection) -> Vec<(String, Vec<String>)> {
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT IN ('items', 'meta', 'pins', 'cloud_file_systems', 'listed_folders', 'sqlite_sequence') ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    tables
        .into_iter()
        .map(|table| {
            let mut statement = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
            let width = statement.column_names().filter(|column| *column != "is_removal_confirmed").count();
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
    // Each is this build's without what this fork adds ([`UNDO_LISTED_FOLDERS`]) and without what
    // version 36 added ([`shape_as_before_36`]), but for 35 without the columns of version 35 too,
    // and but for 34 and 35 under the names before version 34. Version 31: without the columns of
    // what a directory counts below it and without the triggers that keep them. Version 33: with
    // all of them. Version 36 is two shapes, the released one and the one of builds before it
    // ([`first_shape_of_36`]), which 36.nextcloud.1 has too, with this fork's table.
    let first_shape_of_36 = first_shape_of_36();
    let older_shapes = [
        ("31", "ALTER TABLE items DROP COLUMN files_below; ALTER TABLE items DROP COLUMN online_only_below; ALTER TABLE items DROP COLUMN unsent_below;"),
        ("33", ""),
        ("34", ""),
        ("35", ""),
        ("36", first_shape_of_36.as_str()),
        ("36", ""),
        ("36.nextcloud.1", first_shape_of_36.as_str()),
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
        store.set_pin(&crate::item_store::tests::listed_drive::reference("F"), true).unwrap();
        store.add_activity(&[ActivityRow { at: 1, kind: ActivityKind::Uploaded, path: "/d/f".into(), detail: String::new() }]).unwrap();
        store.add_conflicts(&[ConflictRow { at: 1, original: "/d/f".into(), kept_copy: "/d/f (copy)".into() }]).unwrap();
        // A file an upload of `f` left with other content: its tags are in columns version 34 renames.
        let left = crate::step_memory::MismatchedItem::of_answer(crate::item_store::tests::reference("BAD"), Some(&"c-h9".into()), None);
        assert_eq!(store.step_memory().remember_mismatched_item(file, &left).unwrap(), crate::step_memory::MismatchedItemStanding::LeftToRemove);
        drop(store);
        let conn = Connection::open(&path).unwrap();
        let is_before_34 = !matches!(version, "34" | "35" | "36" | "36.nextcloud.1");
        let is_released_36 = version == "36" && shape.is_empty();
        if version != "36.nextcloud.1" {
            conn.execute_batch(UNDO_LISTED_FOLDERS).unwrap();
        }
        if !is_released_36 {
            shape_as_before_36(&conn);
        }
        if is_before_34 {
            conn.execute_batch("DROP TRIGGER items_counts_below_insert; DROP TRIGGER items_counts_below_update; DROP TRIGGER items_counts_below_delete;").unwrap();
        }
        conn.execute_batch(shape).unwrap();
        for (table, column) in COLUMNS_OF_35.iter().filter(|_| !matches!(version, "35" | "36" | "36.nextcloud.1")) {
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
        assert_eq!(origin, StoreOrigin::Kept, "version {version}: nothing is rebuilt");
        assert_eq!(store.meta("schema_version").unwrap().as_deref(), Some(SCHEMA_VERSION));
        assert_eq!([directory, file, made].map(|item| store.item_store().find_item(item).unwrap()), rows, "the rows are as they were");
        assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), Some("link".into()), "the cursor is kept");
        assert_eq!(store.item_store().reader().is_full_listing_requested(CloudFileSystemId::OWN).unwrap(), !is_released_36, "version {version}: the drive is listed anew, its shortcuts with their targets and its notebooks as files");
        assert_eq!(store.pins().unwrap(), [crate::item_store::tests::listed_drive::reference("F")], "the pins are kept, each with the drive of its binding");
        assert_eq!(rows_of_tables(&store.conn), held, "version {version}: the activity, the conflicts and the step memory are as they were");
        let counts = store.item_store().reader().find_counts_below(directory).unwrap();
        assert_eq!((counts.files, counts.online_only_files, counts.unsent_items), (1, 1, 1), "version {version}: counted from the rows");
        let unsent: Vec<_> = store.item_store().list_unsent(None, 10).unwrap().iter().map(|item| item.local_item_id).collect();
        assert_eq!(unsent, [made], "version {version}: what was not sent is still to be sent");
        assert_eq!(store.conn.query_row("SELECT count(*) FROM listed_folders", [], |row| row.get::<_, i64>(0)).unwrap(), 0, "version {version}: every folder is to be listed");
        assert_counts_below_hold(&mut store);
        store.item_store().set_content_presence(file, ContentPresence::OnDisk).unwrap();
        assert_counts_below_hold(&mut store);
        assert_eq!(store.item_store().reader().find_counts_below(LocalItemId::ROOT).unwrap().online_only_files, 0, "and kept by the triggers from then on");

        let confirmed: i64 = store.conn.query_row("SELECT COUNT(*) FROM step_memory WHERE is_removal_confirmed IS NOT NULL", [], |row| row.get(0)).unwrap();
        assert_eq!(confirmed, 0, "version {version}: no removal of an older store was answered for");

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

/// A shortcut a build before 36 listed is a file row skipped as shared, which the folder does not
/// show. The full listing the step to 36 asks for makes that row a directory with its target
/// (`docs/design/shared-folders.md` §3.3).
#[test]
fn a_shortcut_an_older_build_skipped_as_shared_is_written_with_its_target_after_the_step_to_36() {
    use crate::item_store::tests::listed_drive::{listed_file, listed_root, listed_shortcut};
    use crate::model::{ChangePageEnd, CloudChange, Placement, SkipReason};

    let dir = tempfile::tempdir().unwrap();
    let path = store_path(&dir);
    let mut store = store_in_file_with_listed_root(&path);
    let skipped_as_shared = |change: CloudChange| match change {
        CloudChange::Present(state) => CloudChange::Present(k1drive_cloud::CloudItemState { placement: Placement::Skipped(SkipReason::Shared), ..state }),
        other => other,
    };
    let listing = store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
    let page = [skipped_as_shared(listed_file("S", "R", "Trips", (0, "h-s"), "e-S")), listed_file("F", "R", "f", (3, "h-f"), "e-F")];
    store.item_store().write_listed_changes(listing.id, &page, listing.began_at_count, &ChangePageEnd::UpToDate("link".into())).unwrap();
    let before = bound(&mut store, "S");
    assert_eq!(before.kind, ItemKind::File, "as an older build wrote it");
    drop(store);
    shape_as_before_36(&Connection::open(&path).unwrap());
    set_stored_version(&path, "35");

    let mut store = TreeStore::open(&path).unwrap();
    assert!(store.item_store().reader().is_full_listing_requested(CloudFileSystemId::OWN).unwrap());
    let listing = store.item_store().begin_full_listing(CloudFileSystemId::OWN).unwrap();
    let page = [listed_root(), listed_shortcut("S", "R", "Trips", "T"), listed_file("F", "R", "f", (3, "h-f"), "e-F")];
    let outcome = store.item_store().write_listed_changes(listing.id, &page, listing.began_at_count, &ChangePageEnd::UpToDate("link-2".into())).unwrap();
    assert!(outcome.changes.iter().all(|change| *change == crate::ListedChangeOutcome::Written), "{outcome:?}");
    let shortcut = bound(&mut store, "S");
    assert_eq!((shortcut.local_item_id, shortcut.kind, shortcut.placement), (before.local_item_id, ItemKind::Directory, Placement::Placed));
    let shared = crate::item_store::tests::shared_folder::find_shared_folder(&mut store, "T").expect("the shortcut's folder");
    assert_eq!((shared.shown_at, shared.inside), (shortcut.local_item_id, None));
    crate::item_store::tests::shown_items::assert_rules_hold(&mut store);
}

/// What `meta` kept of the account's own drive — the drive and its root, the change cursor, the
/// listing under way with the page it goes on from — is the own cloud file system's after the step
/// to 36, and `meta` has none of it: the listing goes on, and ends.
#[test]
fn the_cursor_and_the_listing_under_way_meta_kept_are_the_own_file_systems_after_the_step_to_36() {
    use crate::item_store::tests::listed_drive::{listed_file, listed_root, reference};
    for is_full in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = store_path(&dir);
        let mut store = store_in_file_with_listed_root(&path);
        let begun = if is_full { store.item_store().begin_full_listing(CloudFileSystemId::OWN) } else { store.item_store().begin_delta_listing(CloudFileSystemId::OWN) }.unwrap();
        store.item_store().write_listed_changes(begun.id, &[listed_root()], begun.began_at_count, &crate::ChangePageEnd::NextPage("page-2".into())).unwrap();
        if is_full {
            // A store of version 35 had no change cursor while a full listing was under way.
            store.conn.execute("UPDATE cloud_file_systems SET change_cursor = NULL", []).unwrap();
        }
        let before = store.item_store().find_listing_under_way(CloudFileSystemId::OWN).unwrap();
        let cursor = store.change_cursor(CloudFileSystemId::OWN).unwrap();
        assert_eq!(cursor.is_some(), !is_full);
        drop(store);
        shape_as_before_36(&Connection::open(&path).unwrap());
        set_stored_version(&path, "35");

        let mut store = TreeStore::open(&path).unwrap();
        assert_eq!((store.item_store().find_listing_under_way(CloudFileSystemId::OWN).unwrap(), store.change_cursor(CloudFileSystemId::OWN).unwrap()), (before, cursor), "full: {is_full}");
        let own = store.item_store().reader().read_cloud_file_systems().unwrap().find(CloudFileSystemId::OWN).cloned().unwrap();
        assert_eq!((own.folder, own.shown_at), (reference("R"), LocalItemId::ROOT));
        for key in META_KEYS_BEFORE_36 {
            assert_eq!(store.meta(key).unwrap(), None, "{key}");
        }
        let page = [listed_file("F", "R", "f", (3, "h-f"), "e-F")];
        assert!(store.item_store().write_listed_changes(begun.id, &page, begun.began_at_count, &crate::ChangePageEnd::UpToDate("link-2".into())).unwrap().is_cursor_written());
        assert_eq!(bound(&mut store, "F").cloud_file_system, CloudFileSystemId::OWN);
        crate::item_store::tests::shown_items::assert_rules_hold(&mut store);
    }
}

/// A personal drive whose id begins with a zero, which an older build stored as Graph gave it,
/// without that zero: the step to 36 spells it as `DriveId` does from then on, in the store's
/// drive, the rows' bindings and the pins, so that every row is found by its binding again.
#[test]
fn a_personal_drive_id_stored_without_its_leading_zero_is_given_it_by_the_step_to_36() {
    let dir = tempfile::tempdir().unwrap();
    let path = store_path(&dir);
    let mut store = store_in_file_with_listed_root(&path);
    let file = show_listed_file(&mut store, "F", "R", "f", "h1");
    store.set_pin(&crate::item_store::tests::listed_drive::reference("F"), true).unwrap();
    drop(store);
    let conn = Connection::open(&path).unwrap();
    shape_as_before_36(&conn);
    conn.execute_batch("UPDATE meta SET value = '24470056F5C3E43' WHERE key = 'drive_id'; UPDATE items SET cloud_drive_id = '24470056f5c3e43' WHERE cloud_drive_id = 'd1';").unwrap();
    drop(conn);
    set_stored_version(&path, "35");

    let mut store = TreeStore::open(&path).unwrap();
    let drive = crate::model::DriveId::new("024470056f5c3e43").unwrap();
    assert_eq!(store.drive_id().unwrap().as_deref(), Some(drive.as_str()));
    let reference = crate::model::CloudItemReference { drive_id: drive.clone(), item_id: crate::model::CloudItemId::new("F") };
    assert_eq!(store.item_store().find_bound_item(&reference).unwrap().map(|row| row.local_item_id), Some(file), "the row is found by its binding");
    assert_eq!(store.pins().unwrap(), [reference]);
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
        conn.execute_batch(UNDO_LISTED_FOLDERS).unwrap();
        shape_as_before_36(&conn);
        conn.execute("UPDATE items SET placement = 'skipped:onenote' WHERE cloud_item_id = 'NB'", []).unwrap();
        for (table, column) in COLUMNS_OF_35.iter().filter(|_| version == "34") {
            let name = column.split_whitespace().next().unwrap();
            conn.execute_batch(&format!("ALTER TABLE {table} DROP COLUMN {name};")).unwrap();
        }
        drop(conn);
        set_stored_version(&path, version);

        let (mut store, origin) = TreeStore::open_with_origin(&path).unwrap();
        assert_eq!(origin, StoreOrigin::Kept, "version {version}");
        assert!(store.item_store().reader().is_full_listing_requested(CloudFileSystemId::OWN).unwrap(), "version {version}: a full listing is asked for");
        assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), Some("link".into()));
        let before = bound(&mut store, "NB");
        assert_eq!((before.kind, before.placement), (ItemKind::Directory, Placement::Skipped(SkipReason::Unsupported)));
        let never_shown = store.item_store().reader().find_cloud_items_never_shown_below(docs).unwrap();
        assert_eq!(never_shown, crate::ItemsNeverShown::CannotBeShown, "version {version}: until the listing the directory that holds it is not removed");

        let listing = store.item_store().begin_full_listing(CloudFileSystemId::OWN).unwrap();
        let page = [listed_root(), listed_directory("D", "R", "docs", "e-D"), section, listed_notebook("NB", "D", "Notes")];
        let outcome = store.item_store().write_listed_changes(listing.id, &page, listing.began_at_count, &crate::ChangePageEnd::UpToDate("link-2".into())).unwrap();
        assert!(outcome.changes.iter().all(|change| *change == crate::ListedChangeOutcome::Written), "version {version}: {outcome:?}");
        let notebook = bound(&mut store, "NB");
        assert_eq!((notebook.local_item_id, notebook.kind, notebook.placement), (before.local_item_id, ItemKind::File, Placement::Placed));
        assert_eq!(notebook.cloud.unwrap().place, Some(ItemPlace { parent_local_item_id: docs, name: "Notes.onenote.html".into() }));
        assert_eq!(bound(&mut store, "S").cloud.unwrap().place.unwrap().parent_local_item_id, before.local_item_id);
        assert_eq!(store.item_store().find_folder_visibility(before.local_item_id).unwrap(), FolderVisibility::CanBeShown);
        assert!(!store.item_store().reader().is_full_listing_requested(CloudFileSystemId::OWN).unwrap(), "version {version}: and none is asked for again");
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
    conn.execute_batch(UNDO_LISTED_FOLDERS).unwrap();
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
