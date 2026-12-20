//! The directories of the cloud whose inside the rows hold as a listing read it, each with the
//! tag it had then: for a service whose changes are found by comparing the tags of folders
//! (Nextcloud). A folder whose tag is still the one kept need not be listed again.
//!
//! **State owned:** the table `listed_folders`, by local item id. Written by a page of a listing
//! alone ([`CloudChange::Listed`](crate::model::CloudChange::Listed)), in the page's transaction,
//! and emptied as a full listing begins, whose own it holds from then on.
//!
//! **Answers for:** a folder with no row here is to be listed. So a row that is missing costs a
//! request, and one that is wrong would hide what changed in the folder for as long as its tag
//! stays. It goes whenever the rows may not hold the folder's inside any more: with the item's row,
//! when the cloud has the folder no more (one restored from the trash may have its old tag, and
//! what was in it has no cloud version by then), and when the row is another item's of the cloud
//! from then on. Two triggers see to it, whatever statement does it.
//!
//! **Tested without the rest:**
// test: a_folder_is_kept_with_the_tag_it_was_listed_at_until_a_page_says_to_list_it_again
// test: a_folder_the_cloud_has_no_more_is_not_kept_as_listed
// test: a_folder_with_no_row_is_not_kept_as_listed
// test: no_folder_of_a_page_with_an_outdated_item_is_kept_as_listed
// test: a_full_listing_begins_with_no_folder_listed_and_goes_on_with_those_it_listed
// test: a_folder_whose_binding_another_row_takes_is_not_kept_as_listed

use rusqlite::{params, Connection};

use crate::model::{Item, ItemKind, ItemTag, LocalItemId};
use crate::TreeError;

/// The table, and the triggers that take a row of it.
pub(crate) fn schema() -> String {
    String::from(
        "CREATE TABLE listed_folders (listed_item_id INTEGER PRIMARY KEY, listed_tag TEXT NOT NULL);
         CREATE TRIGGER listed_folders_item_gone AFTER DELETE ON items
             BEGIN DELETE FROM listed_folders WHERE listed_item_id = OLD.local_item_id; END;
         CREATE TRIGGER listed_folders_cloud_gone AFTER UPDATE OF cloud_parent_id, cloud_item_id ON items
             WHEN (NEW.cloud_parent_id IS NULL AND OLD.cloud_parent_id IS NOT NULL) OR NEW.cloud_item_id IS NOT OLD.cloud_item_id
             BEGIN DELETE FROM listed_folders WHERE listed_item_id = OLD.local_item_id; END;"
    )
}

/// The rows hold what is in `folder` as it was listed at `tag`; with none, it is to be listed. A
/// folder the rows do not say the cloud has is not kept.
pub(super) fn set_listed_tag(conn: &Connection, folder: &Item, tag: Option<&ItemTag>) -> Result<(), TreeError> {
    let is_in_cloud = folder.cloud_item.is_some() && (folder.cloud.is_some() || folder.local_item_id == LocalItemId::ROOT);
    match tag.filter(|_| is_in_cloud && folder.kind == ItemKind::Directory) {
        Some(tag) => conn.prepare_cached("INSERT OR REPLACE INTO listed_folders (listed_item_id, listed_tag) VALUES (?1, ?2)")?.execute(params![folder.local_item_id.as_i64(), tag.as_str()])?,
        None => conn.prepare_cached("DELETE FROM listed_folders WHERE listed_item_id = ?1")?.execute([folder.local_item_id.as_i64()])?,
    };
    Ok(())
}

/// Every folder is to be listed.
pub(super) fn forget_listed_folders(conn: &Connection) -> Result<(), TreeError> {
    conn.execute("DELETE FROM listed_folders", [])?;
    Ok(())
}

#[cfg(test)]
mod tests;
