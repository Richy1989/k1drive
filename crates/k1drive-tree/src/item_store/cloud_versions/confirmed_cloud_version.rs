//! What the cloud confirmed of an item to a step of the client, written into its row, and
//! the count of confirmations, which the guard against an outdated listing compares a
//! row's stamp with. The count is raised here and nowhere else.

use crate::model::{ItemTag};
use rusqlite::{Connection, Transaction};

use crate::item_store::cloud_file_systems::{find_inside, take_below, Seen};
use crate::item_store::item_pins::forget_pin_of_binding;
use crate::item_store::item_row::{find_item, shown_cloud_version, write_item};
use crate::item_store::{refuse, ItemStore};
use crate::model::{ContentVersion, Item, ItemKind, ItemVersion, LocalItemId, Placement};
use crate::{meta, TreeError};

impl ItemStore<'_> {
    /// How many times the cloud confirmed something to a step of the client so far: what a
    /// cycle reads when a fetch begins, and gives with every page of it.
    pub fn confirmation_count(&self) -> Result<u64, TreeError> {
        read_confirmation_count(&self.store.conn)
    }

    /// [`confirm_cloud_version`] in a transaction of its own.
    pub fn confirm_cloud_version(&mut self, item: LocalItemId, confirmed: &ConfirmedCloudVersion) -> Result<u64, TreeError> {
        self.write(|tx| confirm_cloud_version(tx, item, confirmed))
    }
}

/// What the cloud confirmed of an item to a step of the client, as it answered the step's
/// request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmedCloudVersion {
    /// The cloud has the item, as this version, under this item tag: the answer to an
    /// upload, a move or a rename. Its name is the one the store keeps, with the web link
    /// extension `web_link_extension` of a web link
    /// ([`name_in_store_of`](crate::name_in_store_of)), and is written as the folder shows
    /// it (`item_row::shown_cloud_version`).
    Present { version: ItemVersion, item_tag: ItemTag, web_link_extension: Option<String> },
    /// The cloud does not have the item any more: the answer to a removal.
    Removed,
}

/// The count of confirmations; 0 before the first.
pub(in crate::item_store) fn read_confirmation_count(conn: &Connection) -> Result<u64, TreeError> {
    Ok(meta::get(conn, meta::CONFIRMATION_COUNT)?.and_then(|count| count.parse().ok()).unwrap_or(0))
}

/// The cloud confirmed something of `item` to a step of the client: the row has what was
/// confirmed as its cloud version, with the item tag of that answer, and is stamped with the
/// count of confirmations, which is raised. The count. One statement writes the three, so
/// that no row is stamped that does not hold what was confirmed: a page fetched before the
/// confirmation is then told from one that says it.
///
/// What the two sides agree on from then is the step's to write, in the same transaction,
/// in the part that was confirmed (the place of a move, the content of an upload). A
/// confirmed removal is whole: the row is left with its binding alone, stamped, without the
/// pin its binding had (`item_pins`), and stays
/// until a listing that began after it has ended, so that a page fetched before the removal
/// finds the binding taken and does not make the item again.
///
/// The MIME type the cloud gives for the content is not in the answer written here, and the
/// one the row had is taken away: the cloud tells it from the name and the content, either
/// of which the step may have changed. The next listing names the item and writes it.
///
/// The item is of the cloud file system inside the directory it was confirmed to be in, with what
/// is below it; one that was removed stays of the one it was of.
///
/// Inside the caller's transaction; on any error the caller drops it. Refused, with nothing
/// written and no count raised, for what the cloud cannot have confirmed: of an id with no
/// row or an item with no binding; a removal of the root or of an item the folder shows; a
/// version that is not one of the item's kind, has a content the cloud did not give, or a
/// place that is not in the row of a directory.
pub(crate) fn confirm_cloud_version(tx: &Transaction<'_>, item: LocalItemId, confirmed: &ConfirmedCloudVersion) -> Result<u64, TreeError> {
    let mut row = find_item(tx, item)?.ok_or_else(|| refuse(format!("item {item} has no row: nothing is confirmed of it")))?;
    let Some(binding) = row.cloud_item.clone() else {
        return Err(refuse(format!("item {item} has no binding: the cloud confirms nothing of it")));
    };
    let file_system_before = row.cloud_file_system;
    match confirmed {
        ConfirmedCloudVersion::Present { version, item_tag, web_link_extension } => {
            check_confirmed_version(tx, &row, version)?;
            if let Some(place) = &version.place {
                row.cloud_file_system = find_inside(tx, place.parent_local_item_id)?;
            }
            let web_link_extension = web_link_extension.clone().filter(|_| row.kind == ItemKind::File);
            let (shown, duplicate_number) = shown_cloud_version(Some(&row), version, web_link_extension.as_deref());
            row.cloud = Some(shown);
            row.cloud_item_tag = Some(item_tag.clone());
            row.duplicate_number = duplicate_number;
            row.cloud_web_link_extension = web_link_extension;
        }
        ConfirmedCloudVersion::Removed => {
            if item == LocalItemId::ROOT || row.local.is_some() {
                return Err(refuse(format!("item {item} is the root or an item the folder shows: its removal is not confirmed")));
            }
            row.cloud = None;
            row.cloud_item_tag = None;
            row.duplicate_number = None;
            row.cloud_web_link_extension = None;
            row.placement = Placement::Placed;
            row.synced_place = None;
            row.synced_content = None;
            // A pin follows the binding, and the cloud has nothing of this one any more.
            forget_pin_of_binding(tx, &binding)?;
        }
    }
    row.cloud_mime = None;
    let count = read_confirmation_count(tx)? + 1;
    row.confirmed_at_count = count;
    write_item(tx, &row)?;
    if row.cloud_file_system != file_system_before {
        take_below(tx, item, row.cloud_file_system, Seen::AsItWas)?;
    }
    meta::set(tx, meta::CONFIRMATION_COUNT, Some(&count.to_string()))?;
    Ok(count)
}

/// `version` can be what the cloud has of `row`: the root has no place and every other item
/// has one, in the row of a directory that is not its own; a file has a content, told as
/// the cloud tells one, and a directory has none.
fn check_confirmed_version(conn: &Connection, row: &Item, version: &ItemVersion) -> Result<(), TreeError> {
    let item = row.local_item_id;
    match &version.place {
        None if item == LocalItemId::ROOT => {}
        Some(place) if item != LocalItemId::ROOT && place.parent_local_item_id != item => {
            let is_in_directory = find_item(conn, place.parent_local_item_id)?.is_some_and(|parent| parent.kind == ItemKind::Directory);
            if !is_in_directory {
                return Err(refuse(format!("item {} is no directory with a row: item {item} is not confirmed to be in it", place.parent_local_item_id)));
            }
        }
        _ => return Err(refuse(format!("the root has no place and every other item has one outside itself: not so for item {item}"))),
    }
    match (&version.content, row.kind) {
        (None, ItemKind::Directory) | (Some(ContentVersion::Hashed { .. }), ItemKind::File) => Ok(()),
        _ => Err(refuse(format!("a file has a content as the cloud tells one and a directory has none: not so for item {item}"))),
    }
}
