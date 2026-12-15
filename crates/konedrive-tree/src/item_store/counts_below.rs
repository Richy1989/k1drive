//! How many files, how many online-only files and how many unsent items each directory the
//! folder shows has below it, at any depth: what a folder's emblem is answered from without a
//! walk of what it holds (`docs/design/desktop.md` §11.1).
//!
//! **State owned:** three columns of `items`, `files_below`, `online_only_below` and
//! `unsent_below`, on the row of every directory (0 on a file's), and the three triggers that
//! keep them
//! (`items_counts_below_insert`, `items_counts_below_update`, `items_counts_below_delete`).
//! They run after a row is made, after a statement writes what the row counts for or its
//! local place, and after a row goes, whoever writes: what the row counts for, itself and
//! what is below it, is taken from every directory above its old local place and added to
//! every one above its new one, in one statement. No operation writes the columns. Beside
//! them, on the connection a watcher is given to ([`TreeStore::watch_counts_below`]), a
//! table and a trigger of that connection alone (`temp`), which note each directory whose
//! count turned to or from 0, until the store's thread hands the notes to the watcher after
//! the job ([`TreeStore::report_counts_below_turned`]).
//!
//! **What is counted.** A file: a file the folder shows that the cloud has, on disk or not; a
//! directory with none below it is empty to its emblem. An online-only file: a file the folder
//! shows whose content the cloud has and that is not on disk, which the mount answers `online-only`
//! or `hydrating` for. An unsent item: an item the folder shows whose local version is not the one
//! the two sides agreed on (`unsent_since`) and that is not left here ([`left_here`]), which the
//! mount answers a sync mark for. What the folder does not show counts nowhere.
//!
//! **Answers for:** the emblem of a folder in a file manager, read with one row
//! ([`ItemReader::find_counts_below`]) and told when it may have changed: a count that
//! turns to or from 0 is the one change of a count a folder's emblem shows.
//!
//! **Tested without the rest:**
// test: each_directory_counts_what_is_below_it_at_any_depth
// test: a_file_counts_below_once_cloud_has_it_and_until_it_goes
// test: a_file_downloaded_freed_up_or_removed_changes_the_count_of_every_directory_above_it
// test: a_moved_directory_takes_what_it_counts_from_the_directories_above_its_old_place_to_those_above_its_new_one
// test: what_is_left_here_counts_as_unsent_nowhere
// test: the_directories_whose_count_turned_to_or_from_0_are_told_after_the_job_with_their_place

use rusqlite::{params, OptionalExtension};

use super::item_row::{find_item, left_here};
use super::ItemReader;
use crate::model::{Item, ItemKind, ItemPlace, LocalItemId, NOT_ON_DISK};
use crate::{TreeError, TreeStore, MAX_CHAIN};

/// What is below a directory the folder shows, at any depth, as its row counts it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CountsBelow {
    /// Files that the cloud has, on disk or not.
    pub files: u64,
    /// Files whose content the cloud has and that is not on disk.
    pub online_only_files: u64,
    /// Items with a change not sent, which are not left here.
    pub unsent_items: u64,
}

/// Told, after a job of the store's thread, the directories whose count of files, of
/// online-only files or of unsent items below turned to or from 0 in that job, each with the place it
/// has now; the root, which has no place, is left out.
pub type CountsBelowWatcher = Box<dyn Fn(Vec<(LocalItemId, ItemPlace)>) + Send>;

/// The three columns as `items` has them: in a new store's table, and as the step from an
/// older version adds those it lacks, each by its name.
pub(crate) const COLUMNS: [(&str, &str); 3] = [
    ("online_only_below", "online_only_below INTEGER NOT NULL DEFAULT 0"),
    ("unsent_below", "unsent_below INTEGER NOT NULL DEFAULT 0"),
    ("files_below", "files_below INTEGER NOT NULL DEFAULT 0"),
];

/// The three triggers, by name: what the step from an older version makes anew.
pub(crate) const TRIGGERS: [&str; 3] = ["items_counts_below_insert", "items_counts_below_update", "items_counts_below_delete"];

/// SQL for "the row `row` (`NEW.`, `OLD.`, or the empty text) is a file the folder shows that
/// the cloud has": 1 or 0.
fn is_file(row: &str) -> String {
    format!("({row}kind = '{file}' AND {row}local_parent_id IS NOT NULL AND {row}cloud_item_id IS NOT NULL)", file = ItemKind::File.as_str())
}

/// SQL for "the row `row` is an online-only file the folder shows": 1 or 0.
fn is_online_only_file(row: &str) -> String {
    format!(
        "({row}kind = '{file}' AND {row}local_parent_id IS NOT NULL AND {row}cloud_item_id IS NOT NULL AND {row}content_presence = '{NOT_ON_DISK}')",
        file = ItemKind::File.as_str()
    )
}

/// SQL for "the row `row` is an unsent item the folder shows that is not left here": 1 or 0.
fn is_unsent_item(row: &str) -> String {
    format!("({row}local_parent_id IS NOT NULL AND {row}unsent_since IS NOT NULL AND NOT {})", left_here(row))
}

/// SQL for what the row `row` counts for in `files_below` of each directory above it: itself,
/// and what is below it.
fn files_counted(row: &str) -> String {
    format!("({} + {row}files_below)", is_file(row))
}

/// SQL for what the row `row` counts for in `online_only_below` of each directory above it.
fn online_only_counted(row: &str) -> String {
    format!("({} + {row}online_only_below)", is_online_only_file(row))
}

/// SQL for what the row `row` counts for in `unsent_below` of each directory above it.
fn unsent_counted(row: &str) -> String {
    format!("({} + {row}unsent_below)", is_unsent_item(row))
}

/// SQL for the directory `parent` (a column of a trigger's row) and every directory above it
/// in the folder, as a list of local item ids; none when `parent` is null. `UNION`, not
/// `UNION ALL`: the walk ends whatever the rows say.
fn directories_from(parent: &str) -> String {
    format!(
        "WITH RECURSIVE above(id) AS (
             SELECT {parent} WHERE {parent} IS NOT NULL
             UNION
             SELECT items.local_parent_id FROM above JOIN items ON items.local_item_id = above.id WHERE items.local_parent_id IS NOT NULL)
         SELECT id FROM above"
    )
}

/// The three triggers that keep the columns: what a new store is made with, and what the
/// step from the version before makes.
pub(crate) fn schema() -> String {
    let (files_new, files_old) = (files_counted("NEW."), files_counted("OLD."));
    let (online_only_new, online_only_old) = (online_only_counted("NEW."), online_only_counted("OLD."));
    let (unsent_new, unsent_old) = (unsent_counted("NEW."), unsent_counted("OLD."));
    let (new_directories, old_directories) = (directories_from("NEW.local_parent_id"), directories_from("OLD.local_parent_id"));
    format!(
        "CREATE TRIGGER items_counts_below_insert AFTER INSERT ON items
             WHEN {files_new} != 0 OR {online_only_new} != 0 OR {unsent_new} != 0
             BEGIN UPDATE items SET files_below = files_below + {files_new}, online_only_below = online_only_below + {online_only_new},
                     unsent_below = unsent_below + {unsent_new}
                 WHERE local_item_id IN ({new_directories}); END;
         CREATE TRIGGER items_counts_below_update
             AFTER UPDATE OF kind, local_parent_id, cloud_item_id, content_presence, unsent_since, is_name_ignored, is_below_ignored_directory ON items
             WHEN OLD.local_parent_id IS NOT NEW.local_parent_id OR {files_old} != {files_new} OR {online_only_old} != {online_only_new}
                 OR {unsent_old} != {unsent_new}
             BEGIN UPDATE items SET
                     files_below = files_below
                         + (CASE WHEN local_item_id IN ({new_directories}) THEN {files_new} ELSE 0 END)
                         - (CASE WHEN local_item_id IN ({old_directories}) THEN {files_old} ELSE 0 END),
                     online_only_below = online_only_below
                         + (CASE WHEN local_item_id IN ({new_directories}) THEN {online_only_new} ELSE 0 END)
                         - (CASE WHEN local_item_id IN ({old_directories}) THEN {online_only_old} ELSE 0 END),
                     unsent_below = unsent_below
                         + (CASE WHEN local_item_id IN ({new_directories}) THEN {unsent_new} ELSE 0 END)
                         - (CASE WHEN local_item_id IN ({old_directories}) THEN {unsent_old} ELSE 0 END)
                 WHERE local_item_id IN ({old_directories}) OR local_item_id IN ({new_directories}); END;
         CREATE TRIGGER items_counts_below_delete AFTER DELETE ON items
             WHEN {files_old} != 0 OR {online_only_old} != 0 OR {unsent_old} != 0
             BEGIN UPDATE items SET files_below = files_below - {files_old}, online_only_below = online_only_below - {online_only_old},
                     unsent_below = unsent_below - {unsent_old}
                 WHERE local_item_id IN ({old_directories}); END;"
    )
}

/// SQL for every row's three counts, counted anew from the rows below it, as `(id, files,
/// online_only, unsent)`: one walk up from each row that counts, no deeper than
/// `MAX_CHAIN`. What the step from an older version sets the columns from
/// ([`count_anew`]), and what the tests hold the triggers' counts against.
pub(crate) fn counted_anew() -> String {
    let (files, online_only, unsent) = (is_file(""), is_online_only_file(""), is_unsent_item(""));
    format!(
        "SELECT items.local_item_id AS id, COALESCE(sums.files, 0) AS files, COALESCE(sums.online_only, 0) AS online_only, COALESCE(sums.unsent, 0) AS unsent
         FROM items LEFT JOIN (
             WITH RECURSIVE up(id, files, online_only, unsent, depth) AS (
                 SELECT local_parent_id, {files}, {online_only}, {unsent}, 0 FROM items WHERE local_parent_id IS NOT NULL AND ({files} OR {online_only} OR {unsent})
                 UNION ALL
                 SELECT items.local_parent_id, up.files, up.online_only, up.unsent, up.depth + 1 FROM up JOIN items ON items.local_item_id = up.id
                     WHERE items.local_parent_id IS NOT NULL AND up.depth < {MAX_CHAIN})
             SELECT id, SUM(files) AS files, SUM(online_only) AS online_only, SUM(unsent) AS unsent FROM up GROUP BY id) AS sums ON sums.id = items.local_item_id"
    )
}

/// SQL that sets the three columns of every row from [`counted_anew`]: what the step from an
/// older version runs once.
pub(crate) fn count_anew() -> String {
    format!(
        "UPDATE items SET files_below = counted.files, online_only_below = counted.online_only, unsent_below = counted.unsent
         FROM ({}) AS counted WHERE items.local_item_id = counted.id",
        counted_anew()
    )
}

/// The table of the notes and the trigger that writes them, of the watching connection
/// alone: neither is in the store's file.
const NOTES: &str = "CREATE TEMP TABLE IF NOT EXISTS counts_below_turned (local_item_id INTEGER PRIMARY KEY);
     CREATE TEMP TRIGGER IF NOT EXISTS counts_below_turned_noted AFTER UPDATE OF files_below, online_only_below, unsent_below ON main.items
         WHEN (OLD.files_below = 0) != (NEW.files_below = 0) OR (OLD.online_only_below = 0) != (NEW.online_only_below = 0)
             OR (OLD.unsent_below = 0) != (NEW.unsent_below = 0)
         BEGIN INSERT OR IGNORE INTO counts_below_turned (local_item_id) VALUES (NEW.local_item_id); END;";

impl TreeStore {
    /// From now on `watcher` is told, after each job of the store's thread, the directories
    /// whose count below turned to or from 0 ([`CountsBelowWatcher`]); it replaces the
    /// watcher before. Called by the mount's build on the store's thread, with the
    /// announcer of the folder's changes.
    pub fn watch_counts_below(&mut self, watcher: CountsBelowWatcher) -> Result<(), TreeError> {
        self.conn.execute_batch(NOTES)?;
        self.counts_below_watcher = Some(watcher);
        Ok(())
    }

    /// Hands the directories noted since the last call to the watcher, with their places,
    /// and forgets the notes once every place is read: a read that fails leaves them for
    /// after the next job. Called by the store's thread after each job, once the job's
    /// transaction is committed or dropped. Nothing without a watcher.
    pub(crate) fn report_counts_below_turned(&mut self) -> Result<(), TreeError> {
        if self.counts_below_watcher.is_none() {
            return Ok(());
        }
        let noted: Vec<i64> = self.conn.prepare_cached("SELECT local_item_id FROM temp.counts_below_turned")?.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
        if noted.is_empty() {
            return Ok(());
        }
        let mut turned = Vec::new();
        for id in noted.into_iter().map(LocalItemId::new) {
            if let Some(place) = find_item(&self.conn, id)?.and_then(|row| row.local).and_then(|local| local.place) {
                turned.push((id, place));
            }
        }
        self.conn.execute("DELETE FROM temp.counts_below_turned", [])?;
        match &self.counts_below_watcher {
            Some(watcher) if !turned.is_empty() => watcher(turned),
            _ => {}
        }
        Ok(())
    }
}

impl ItemReader<'_> {
    /// What the row of the directory `directory` counts below it; nothing counted for a row
    /// that is not there. One read by the key: the mount's answer to the state and the sync
    /// mark of a directory.
    pub fn find_counts_below(&self, directory: LocalItemId) -> Result<CountsBelow, TreeError> {
        let counts: Option<(i64, i64, i64)> = self
            .conn()
            .prepare_cached("SELECT files_below, online_only_below, unsent_below FROM items WHERE local_item_id = ?1")?
            .query_row(params![directory.as_i64()], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .optional()?;
        let (files, online_only, unsent) = counts.unwrap_or_default();
        Ok(CountsBelow { files: files.max(0) as u64, online_only_files: online_only.max(0) as u64, unsent_items: unsent.max(0) as u64 })
    }

    /// The directories above `item` in the folder, its own first and the root last, each
    /// row whole; none for an item the folder does not show. Called for the directories
    /// whose emblem an item's download or blocked change concerns.
    pub fn list_directories_above(&self, item: LocalItemId) -> Result<Vec<Item>, TreeError> {
        let mut directories = Vec::new();
        let mut at = find_item(self.conn(), item)?.and_then(|row| row.local).and_then(|local| local.place).map(|place| place.parent_local_item_id);
        while let Some(id) = at.filter(|_| directories.len() <= MAX_CHAIN) {
            let Some(row) = find_item(self.conn(), id)? else { break };
            at = row.local.as_ref().and_then(|local| local.place.as_ref()).map(|place| place.parent_local_item_id);
            directories.push(row);
        }
        Ok(directories)
    }
}

#[cfg(test)]
mod tests;
