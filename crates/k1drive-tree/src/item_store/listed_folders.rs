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
//! from then on. It goes too when an item leaves the folder, and when the cloud confirmed something
//! of an item in it to a step: the step may write that after a listing that was newer, and only
//! another listing of the folder finds it out. Triggers see to it, whatever statement does it.
//! For the same reason a listing is not kept when an item of the folder was confirmed after its
//! page was asked for.
//!
//! What a service that compares asks of the rows ([`KnownFolders`](k1drive_cloud::KnownFolders)) is
//! here too, read over the connection that only reads ([`RowsOfStore`]).
//!
//! **Tested without the rest:**
// test: a_folder_is_kept_with_the_tag_it_was_listed_at_until_a_page_says_to_list_it_again
// test: a_folder_the_cloud_has_no_more_is_not_kept_as_listed
// test: a_folder_with_no_row_is_not_kept_as_listed
// test: no_folder_of_a_page_with_an_outdated_item_is_kept_as_listed
// test: a_full_listing_begins_with_no_folder_listed_and_goes_on_with_those_it_listed
// test: a_folder_whose_binding_another_row_takes_is_not_kept_as_listed
// test: a_folder_is_listed_again_after_an_item_in_it_was_confirmed_or_left_it
// test: a_listing_older_than_what_was_confirmed_in_the_folder_is_not_kept
// test: the_folders_to_be_listed_are_told_with_their_paths
// test: a_folder_is_known_whole_only_with_every_folder_below_it_and_no_listing_under_way
// test: what_is_in_a_folder_is_told_as_the_cloud_has_it
// test: a_folder_is_not_kept_as_listed_while_an_item_in_it_is_refused
// test: a_full_listing_preserves_a_refused_item_and_its_children

use std::collections::HashMap;

use async_trait::async_trait;
use k1drive_cloud::{CloudError, KnownChild, KnownFolder, KnownFolders, KnownRoot, LeftOut, ServerState};
use rusqlite::{params, Connection, OptionalExtension};

use super::cloud_file_systems::find_own_drive;
use super::cloud_versions::ListingUnderWay;
use super::server_state::compare_server_state;
use super::item_row::{find_bound_item, find_item, list_below_in_cloud, list_in_cloud};
use crate::cloud_file_system::CloudFileSystemId;
use crate::model::{CloudItemId, CloudItemReference, Item, ItemKind, ItemTag, LocalItemId};
use crate::{name_in_cloud, Store, TreeError};

/// More names than any path of a service has.
const MAX_NAMES: usize = 10_000;

/// The table, the triggers that take a row of it, and the index of the directories the cloud has.
pub(crate) fn schema() -> String {
    String::from(
        "CREATE TABLE listed_folders (listed_item_id INTEGER PRIMARY KEY, listed_tag TEXT NOT NULL);
         CREATE TRIGGER listed_folders_item_gone AFTER DELETE ON items
             BEGIN DELETE FROM listed_folders WHERE listed_item_id = OLD.local_item_id; END;
         CREATE TRIGGER listed_folders_cloud_gone AFTER UPDATE OF cloud_parent_id, cloud_item_id ON items
             WHEN (NEW.cloud_parent_id IS NULL AND OLD.cloud_parent_id IS NOT NULL) OR NEW.cloud_item_id IS NOT OLD.cloud_item_id
             BEGIN DELETE FROM listed_folders WHERE listed_item_id = OLD.local_item_id; END;
         CREATE TRIGGER listed_folders_item_left AFTER UPDATE OF cloud_parent_id ON items
             WHEN OLD.cloud_parent_id IS NOT NULL AND NEW.cloud_parent_id IS NOT OLD.cloud_parent_id
             BEGIN DELETE FROM listed_folders WHERE listed_item_id = OLD.cloud_parent_id; END;
         CREATE TRIGGER listed_folders_item_confirmed AFTER UPDATE OF confirmed_at_count ON items
             WHEN NEW.confirmed_at_count IS NOT OLD.confirmed_at_count
             BEGIN DELETE FROM listed_folders WHERE listed_item_id IN (OLD.cloud_parent_id, NEW.cloud_parent_id); END;
         CREATE INDEX items_cloud_directories ON items(local_item_id) WHERE kind = 'directory' AND cloud_parent_id IS NOT NULL;"
    )
}

/// The rows hold what is in `folder` as it was listed at `tag`, by a page whose fetch began at the
/// count `fetch_began_at_count` of confirmations; with no tag, it is to be listed. A folder the rows
/// do not say the cloud has is not kept, nor one with an item confirmed since.
pub(super) fn set_listed_tag(conn: &Connection, folder: &Item, tag: Option<&ItemTag>, fetch_began_at_count: u64) -> Result<(), TreeError> {
    let is_in_cloud = folder.cloud_item.is_some() && (folder.cloud.is_some() || folder.local_item_id == LocalItemId::ROOT);
    let is_confirmed_since = || -> Result<bool, TreeError> {
        let sql = "SELECT EXISTS (SELECT 1 FROM items INDEXED BY items_cloud_place WHERE cloud_parent_id = ?1 AND confirmed_at_count > ?2)";
        Ok(conn.prepare_cached(sql)?.query_row(params![folder.local_item_id.as_i64(), fetch_began_at_count as i64], |row| row.get(0))?)
    };
    let tag = match tag.filter(|_| is_in_cloud && folder.kind == ItemKind::Directory) {
        Some(tag) if !is_confirmed_since()? => Some(tag),
        _ => None,
    };
    match tag {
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

fn listed_tag(conn: &Connection, folder: LocalItemId) -> Result<Option<ItemTag>, TreeError> {
    let tag: Option<String> = conn.prepare_cached("SELECT listed_tag FROM listed_folders WHERE listed_item_id = ?1")?.query_row([folder.as_i64()], |row| row.get(0)).optional()?;
    Ok(tag.map(ItemTag::new))
}

/// The row of the own drive's item `id`.
fn find_row(conn: &Connection, id: &CloudItemId) -> Result<Option<Item>, TreeError> {
    match find_own_drive(conn)? {
        Some(drive_id) if !id.as_str().is_empty() => find_bound_item(conn, &CloudItemReference { drive_id, item_id: id.clone() }),
        _ => Ok(None),
    }
}

/// `row`, which the cloud has, as a folder with what is above it; `None` where the rows do not lead
/// up to the root.
fn describe_place(conn: &Connection, row: &Item) -> Result<Option<KnownFolder>, TreeError> {
    let Some(item_id) = row.cloud_item.as_ref().map(|item| item.item_id.clone()) else { return Ok(None) };
    let (mut above, mut path, mut at) = (Vec::new(), Vec::new(), row.clone());
    while at.local_item_id != LocalItemId::ROOT {
        let Some(parent) = at.cloud.as_ref().and_then(|cloud| cloud.place.as_ref()).map(|place| place.parent_local_item_id) else { return Ok(None) };
        // A path is asked of the service as text: a name that is none is no name it gave.
        let Some(name) = name_in_cloud(&at).and_then(|name| name.into_string().ok()) else { return Ok(None) };
        // Two folders that were moved while they were listed can be said to be in each other. No
        // folder is left out for being deep: a full listing would take what is in it for gone.
        if path.len() > MAX_NAMES {
            return Ok(None);
        }
        path.push(name);
        let Some(next) = find_item(conn, parent)? else { return Ok(None) };
        let Some(id) = next.cloud_item.as_ref().map(|item| item.item_id.clone()) else { return Ok(None) };
        above.push(id);
        at = next;
    }
    path.reverse();
    Ok(Some(KnownFolder { item_id, above, path }))
}

/// At most `limit` of the directories the cloud has that are not kept as listed, the root aside.
fn list_unlisted(conn: &Connection, left_out: &LeftOut, limit: usize) -> Result<Vec<KnownFolder>, TreeError> {
    let mut statement = conn.prepare_cached(
        "SELECT local_item_id, cloud_item_id FROM items INDEXED BY items_cloud_directories
         WHERE kind = 'directory' AND cloud_parent_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM listed_folders WHERE listed_item_id = local_item_id)
         ORDER BY local_item_id",
    )?;
    let mut rows = statement.query([])?;
    let mut folders = Vec::new();
    while let Some(row) = rows.next()? {
        let item_id = CloudItemId::new(row.get::<_, String>(1)?);
        if left_out.folders.contains(&item_id) || left_out.with_all_below.contains(&item_id) {
            continue;
        }
        let Some(item) = find_item(conn, LocalItemId::new(row.get(0)?))? else { continue };
        let Some(folder) = describe_place(conn, &item)? else { continue };
        if folder.above.iter().any(|above| left_out.with_all_below.contains(above)) {
            continue;
        }
        folders.push(folder);
        if folders.len() >= limit {
            break;
        }
    }
    Ok(folders)
}

fn list_known_children(conn: &Connection, folder: &CloudItemId) -> Result<Vec<KnownChild>, TreeError> {
    let Some(folder) = find_row(conn, folder)? else { return Ok(Vec::new()) };
    let mut tags = HashMap::new();
    let mut statement = conn.prepare_cached(
        "SELECT listed_item_id, listed_tag FROM items INDEXED BY items_cloud_place JOIN listed_folders ON listed_item_id = local_item_id WHERE cloud_parent_id = ?1",
    )?;
    let mut rows = statement.query([folder.local_item_id.as_i64()])?;
    while let Some(row) = rows.next()? {
        tags.insert(row.get::<_, i64>(0)?, ItemTag::new(row.get::<_, String>(1)?));
    }
    let children = list_in_cloud(conn, folder.local_item_id)?.into_iter();
    Ok(children
        .filter_map(|child| {
            let listed_tag = tags.remove(&child.local_item_id.as_i64());
            Some(KnownChild { item_id: child.cloud_item?.item_id, item_tag: child.cloud_item_tag, placement: child.placement, listed_tag })
        })
        .collect())
}

fn find_tag_known_whole(conn: &Connection, folder: &CloudItemId) -> Result<Option<ItemTag>, TreeError> {
    let Some(folder) = find_row(conn, folder)? else { return Ok(None) };
    if ListingUnderWay::find(conn, CloudFileSystemId::OWN)?.is_some() {
        return Ok(None);
    }
    for below in list_below_in_cloud(conn, folder.local_item_id)? {
        if below.kind == ItemKind::Directory && listed_tag(conn, below.local_item_id)?.is_none() {
            return Ok(None);
        }
    }
    listed_tag(conn, folder.local_item_id)
}

/// What a store's rows know of the drive ([`KnownFolders`]). It holds the store open: whoever made
/// it drops it when the folder stops.
pub struct RowsOfStore(Store);

impl RowsOfStore {
    pub fn new(store: Store) -> Self {
        Self(store)
    }

    async fn read<T: Send + 'static>(&self, read: impl FnOnce(&Connection) -> Result<T, TreeError> + Send + 'static) -> Result<T, CloudError> {
        self.0.read_items(move |reader| read(reader.conn())).await.map_err(|error| CloudError::Failed(error.to_string()))
    }
}

#[async_trait]
impl KnownFolders for RowsOfStore {
    async fn compare_server_state(&self, mark: Option<&str>, starts_listing: bool) -> Result<ServerState, CloudError> {
        let mark = mark.map(str::to_owned);
        self.0.call(move |store| compare_server_state(&store.conn, mark.as_deref(), starts_listing)).await.map_err(|error| CloudError::Failed(error.to_string()))
    }

    async fn find_root(&self) -> Result<Option<KnownRoot>, CloudError> {
        self.read(|conn| {
            let root = find_item(conn, LocalItemId::ROOT)?.and_then(|root| root.cloud_item);
            root.map(|root| Ok(KnownRoot { item_id: root.item_id, listed_tag: listed_tag(conn, LocalItemId::ROOT)? })).transpose()
        })
        .await
    }

    async fn list_unlisted(&self, left_out: LeftOut, limit: usize) -> Result<Vec<KnownFolder>, CloudError> {
        self.read(move |conn| list_unlisted(conn, &left_out, limit)).await
    }

    async fn list_children(&self, folder: &CloudItemId) -> Result<Vec<KnownChild>, CloudError> {
        let folder = folder.clone();
        self.read(move |conn| list_known_children(conn, &folder)).await
    }

    async fn find_path(&self, item: &CloudItemId) -> Result<Option<Vec<String>>, CloudError> {
        let item = item.clone();
        self.read(move |conn| match find_row(conn, &item)? {
            Some(row) => Ok(describe_place(conn, &row)?.map(|place| place.path)),
            None => Ok(None),
        })
        .await
    }

    async fn find_tag_known_whole(&self, folder: &CloudItemId) -> Result<Option<ItemTag>, CloudError> {
        let folder = folder.clone();
        self.read(move |conn| find_tag_known_whole(conn, &folder)).await
    }
}

#[cfg(test)]
mod tests;
