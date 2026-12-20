//! When one item takes another's place: the four operations that move a binding. The local
//! item id follows the file the kernel holds; the binding follows what the cloud must see as
//! one item. Where the two part, the binding moves, here and nowhere else.
//!
//! `give_up_binding` and `merge_items` are operations of [`ItemStore`]. `take_over_binding`
//! is done only with the change of a local version that says which item replaces which, and
//! `exchange_binding` as a shortcut comes or goes (`cloud_file_systems`).
//!
//! A binding is given first here too: to an item of the folder that the cloud confirmed as a
//! new item (`bind_item`), and with a row made for an item of the cloud the client did not
//! know (`make_cloud_item`).
//!
//! What is `pub(crate)` here runs inside its caller's transaction and may fail after it wrote
//! (SQLite, the disk, a rule of the schema): on any error the caller drops the transaction
//! and never commits it.
//!
//! Each keeps a binding one item's (the row that had it lets it go before another takes
//! it), and keeps a synced place and a cloud place pointing at a row: what the two sides
//! agreed is in a directory of the cloud, and what the cloud has in it, stay with the row that
//! has that directory's binding.
//!
//! What is the cloud's goes with the binding, in every one of them: the cloud version, its
//! item tag, the cloud file system it is of, the placement, the stamp of the last confirmation
//! and the full listing that saw the item, and the shared folder shown at it. An item that lets
//! its binding go keeps none of it, and is of the file system inside the directory the folder
//! shows it in.

use rusqlite::{params, Connection, Transaction};

use super::cloud_file_systems::{find_inside, move_shown_at, set_own_root, take_below, Seen};
use super::item_pins::{forget_pin_of_binding, move_pin};
use super::item_row::{delete_item, find_bound_item, find_item, find_seen_in_full_listing, insert_item, set_binding, set_seen_in_full_listing, write_item};
use super::{check_empty, refuse, ItemStore};
use crate::cloud_file_system::CloudFileSystemId;
use crate::model::{ContentPresence, Item, ItemKind, LocalItemId, CloudItemReference, Placement};
use crate::TreeError;

impl ItemStore<'_> {
    /// The item, which the folder shows, keeps its id, its local version and its content,
    /// and is an item the cloud does not have; a new row of its kind takes the binding and
    /// all that is the cloud's of the item — the cloud version, its item tag, the placement,
    /// the stamp of the last confirmation and the full listing that saw it — and what
    /// the cloud has in the item, and is returned. Nothing agreed on goes to it: the two
    /// sides agree on nothing of an item that is a conflict copy now. `is_name_ignored` is what the upload rules say of the item's name, written
    /// here as where an item without a binding gets a name: it is asked of the item from
    /// now on ([`is_ignored`](Self::is_ignored)).
    pub fn give_up_binding(&mut self, item: LocalItemId, is_name_ignored: bool) -> Result<LocalItemId, TreeError> {
        self.write(|tx| give_up_binding(tx, item, is_name_ignored))
    }

    /// The item `item` of the folder, which the cloud did not have, is the item
    /// `cloud_item` of the cloud from now on: the cloud confirmed it as a new item. Refused
    /// when the folder shows another item that has the reference. When a row the folder
    /// does not show has it (a daemon died between marking an uploaded file and its commit,
    /// and a listing brought the item since), that row is merged into this one, as
    /// [`merge_items`](Self::merge_items) does.
    pub fn bind_item(&mut self, item: LocalItemId, cloud_item: &CloudItemReference) -> Result<(), TreeError> {
        self.write(|tx| bind_item(tx, item, cloud_item))
    }

    /// A row for an item of the cloud the client did not know, of this kind and of the cloud
    /// file system `file_system`: the binding and nothing else, as at a parent's first mention
    /// in a listing. Its id. Refused when the reference is an item's already.
    pub fn make_cloud_item(&mut self, cloud_item: &CloudItemReference, kind: ItemKind, file_system: CloudFileSystemId) -> Result<LocalItemId, TreeError> {
        self.write(|tx| make_cloud_item(tx, cloud_item, kind, file_system))
    }

    /// A new item here (`local`) and a new item in the cloud (`cloud`, which the folder
    /// does not show) are one: the local row takes the binding and the synced place and
    /// content of the other, and the other row goes. Refused for a shortcut: what is in it
    /// is its owner's, and a directory made here is never one with it.
    pub fn merge_items(&mut self, local: LocalItemId, cloud: LocalItemId) -> Result<(), TreeError> {
        self.write(|tx| merge_items(tx, local, cloud))
    }
}

/// The row of `id`, which an operation on bindings changes: refused for an id with no row
/// and for the root, whose binding is the drive's root and stays.
fn read_below_root(conn: &Connection, id: LocalItemId) -> Result<Item, TreeError> {
    if id == LocalItemId::ROOT {
        return Err(refuse("the binding of the root of the folder is not moved".to_owned()));
    }
    find_item(conn, id)?.ok_or_else(|| refuse(format!("item {id} has no row")))
}

/// What the two sides agreed is in the directory `from`, and what the cloud has in it, is in
/// `to` from now on, and the shared folder shown at `from` is shown at `to`.
fn move_children_of_binding(conn: &Connection, from: LocalItemId, to: LocalItemId) -> Result<(), TreeError> {
    conn.prepare_cached("UPDATE items SET synced_parent_id = ?2 WHERE synced_parent_id = ?1")?.execute(params![from.as_i64(), to.as_i64()])?;
    conn.prepare_cached("UPDATE items SET cloud_parent_id = ?2 WHERE cloud_parent_id = ?1")?.execute(params![from.as_i64(), to.as_i64()])?;
    move_shown_at(conn, from, to)
}

/// What is the cloud's of `from` is `to`'s: the binding, the cloud version, its item tag, the
/// MIME type of its content, its duplicate number and web link extension, the file system it is
/// of, the placement and the stamp. `from` keeps none of it but the file system, which the caller
/// says again where its row stays.
fn move_cloud_side(from: &mut Item, to: &mut Item) {
    to.cloud_item = from.cloud_item.take();
    to.cloud = from.cloud.take();
    to.cloud_item_tag = from.cloud_item_tag.take();
    to.cloud_mime = from.cloud_mime.take();
    to.duplicate_number = from.duplicate_number.take();
    to.cloud_web_link_extension = from.cloud_web_link_extension.take();
    to.cloud_file_system = from.cloud_file_system;
    to.placement = std::mem::replace(&mut from.placement, Placement::Placed);
    to.confirmed_at_count = std::mem::take(&mut from.confirmed_at_count);
}

/// The row `from` goes, and `to` has its binding, what is the cloud's of it, and its synced
/// place and content.
fn hand_over(conn: &Connection, mut from: Item, mut to: Item) -> Result<(), TreeError> {
    if from.kind != to.kind {
        return Err(refuse(format!("item {} and item {} are not of one kind: an item of the cloud never changes its kind", from.local_item_id, to.local_item_id)));
    }
    check_empty(conn, from.local_item_id)?;
    move_children_of_binding(conn, from.local_item_id, to.local_item_id)?;
    let seen_in_full_listing = find_seen_in_full_listing(conn, from.local_item_id)?;
    crate::step_memory::follow_binding(conn, from.local_item_id, to.local_item_id)?;
    // The row that has the binding goes before another takes it.
    delete_item(conn, from.local_item_id)?;
    move_cloud_side(&mut from, &mut to);
    to.synced_place = from.synced_place;
    to.synced_content = from.synced_content;
    write_item(conn, &to)?;
    set_seen_in_full_listing(conn, to.local_item_id, seen_in_full_listing)
}

/// The directory `directory` has the binding of `other` from now on, with what is the cloud's of
/// it, in place of its own, and the row of `other` goes: the cloud calls the directory here
/// otherwise, and nothing else of it changes. What was agreed on of it and its pin stay while the
/// folder shows it: the cloud has the directory elsewhere, where the plan moves it. A directory that
/// was removed here is new under its new binding: the removal was of the one before. Inside the caller's transaction, which is dropped on any error.
///
/// Of an `other` the folder shows, the folder keeps what it shows as an item of its own: it gives
/// up its binding first ([`give_up_binding`]).
pub(super) fn exchange_binding(tx: &Transaction<'_>, directory: LocalItemId, other: LocalItemId) -> Result<(), TreeError> {
    let shown = read_below_root(tx, other)?;
    let other = match shown.local {
        Some(_) => give_up_binding(tx, other, shown.is_name_ignored)?,
        None => other,
    };
    let (mut taker, mut giver) = (read_below_root(tx, directory)?, read_below_root(tx, other)?);
    if taker.kind != ItemKind::Directory || giver.kind != ItemKind::Directory {
        return Err(refuse(format!("item {directory} and item {other} are not two directories: no binding is exchanged")));
    }
    match (&taker.cloud_item, &giver.cloud_item) {
        (Some(before), Some(now)) if taker.local.is_some() => move_pin(tx, before, now)?,
        (Some(before), _) => forget_pin_of_binding(tx, before)?,
        (None, _) => {}
    }
    move_children_of_binding(tx, other, directory)?;
    let seen_in_full_listing = find_seen_in_full_listing(tx, other)?;
    crate::step_memory::follow_binding(tx, other, directory)?;
    // The row that has the binding goes before another takes it.
    delete_item(tx, other)?;
    move_cloud_side(&mut giver, &mut taker);
    if taker.local.is_none() {
        taker.synced_place = None;
    }
    write_item(tx, &taker)?;
    set_seen_in_full_listing(tx, directory, seen_in_full_listing)
}

/// The file `replacing` takes the binding and the synced place and content of the file
/// `replaced`, which the folder does not show any more, and the replaced row goes: the cloud
/// sees one item whose content changed. Inside the caller's transaction: on any error the
/// caller drops its transaction and never commits it.
///
/// It is not an operation of [`ItemStore`] by itself: which item replaces which is said by
/// a change of a local version, a file saved over another
/// ([`SavedOver`](crate::LocalVersionChange::SavedOver)) or made where one was removed
/// ([`Made`](crate::LocalVersionChange::Made)), and it is done with that change.
pub(crate) fn take_over_binding(tx: &Transaction<'_>, replacing: LocalItemId, replaced: LocalItemId) -> Result<(), TreeError> {
    if replacing == replaced {
        return Err(refuse(format!("item {replacing} does not take over its own binding")));
    }
    let (taker, giver) = (read_below_root(tx, replacing)?, read_below_root(tx, replaced)?);
    if taker.cloud_item.is_some() || taker.local.is_none() {
        return Err(refuse(format!("item {replacing} takes no binding over: it has one already and would lose it, or the folder does not show it")));
    }
    if giver.cloud_item.is_none() {
        return Err(refuse(format!("item {replaced} has no binding to take over")));
    }
    if giver.local.is_some() {
        return Err(refuse(format!("the folder still shows item {replaced}: its row does not go from under its file")));
    }
    if giver.kind != ItemKind::File || taker.kind != ItemKind::File {
        return Err(refuse(format!("item {replacing} and item {replaced} are not two files: only a file's binding is taken over")));
    }
    hand_over(tx, giver, taker)
}

/// [`ItemStore::give_up_binding`], inside the caller's transaction. On any error the
/// caller drops its transaction and never commits it.
pub(crate) fn give_up_binding(tx: &Transaction<'_>, item: LocalItemId, is_name_ignored: bool) -> Result<LocalItemId, TreeError> {
    let mut giver = read_below_root(tx, item)?;
    if giver.local.is_none() {
        return Err(refuse(format!("the folder does not show item {item}: with no binding its row would be of nothing")));
    }
    let Some(cloud_item) = giver.cloud_item.clone() else {
        return Err(refuse(format!("item {item} has no binding to give up")));
    };
    let seen_in_full_listing = find_seen_in_full_listing(tx, item)?;
    // What is the cloud's of the giver, for the row that takes the binding.
    let mut given = giver.clone();
    move_cloud_side(&mut giver, &mut given);
    giver.synced_place = None;
    giver.synced_content = None;
    giver.is_name_ignored = is_name_ignored;
    if let Some(place) = giver.local.as_ref().and_then(|local| local.place.as_ref()) {
        giver.cloud_file_system = find_inside(tx, place.parent_local_item_id)?;
    }
    // The row that has the binding lets it go before another takes it.
    write_item(tx, &giver)?;
    set_seen_in_full_listing(tx, item, 0)?;
    let taker = insert_item(tx, giver.kind, Some(&cloud_item), None, ContentPresence::NotOnDisk, false, given.cloud_file_system)?;
    let mut taker_row = find_item(tx, taker)?.ok_or_else(|| refuse(format!("item {taker} has no row")))?;
    move_cloud_side(&mut given, &mut taker_row);
    write_item(tx, &taker_row)?;
    set_seen_in_full_listing(tx, taker, seen_in_full_listing)?;
    move_children_of_binding(tx, item, taker)?;
    // What was made in it here is of what it is of itself from now on.
    take_below(tx, item, giver.cloud_file_system, Seen::AsItWas)?;
    crate::step_memory::follow_binding(tx, item, taker)?;
    Ok(taker)
}

/// [`ItemStore::merge_items`], inside the caller's transaction. On any error the
/// caller drops its transaction and never commits it.
pub(crate) fn merge_items(tx: &Transaction<'_>, local: LocalItemId, cloud: LocalItemId) -> Result<(), TreeError> {
    if local == cloud {
        return Err(refuse(format!("item {local} is not merged with itself")));
    }
    let (taker, giver) = (read_below_root(tx, local)?, read_below_root(tx, cloud)?);
    if taker.cloud_item.is_some() || taker.local.is_none() {
        return Err(refuse(format!("item {local} is not a new item of the folder: it has a binding, or the folder does not show it")));
    }
    if giver.cloud_item.is_none() || giver.local.is_some() {
        return Err(refuse(format!("item {cloud} is not a new cloud item: it has no binding, or the folder shows it as an item of its own")));
    }
    if find_inside(tx, cloud)? != giver.cloud_file_system {
        return Err(refuse(format!("item {cloud} is a shortcut: what is in item {local} does not go into the folder of its owner")));
    }
    let file_system = giver.cloud_file_system;
    hand_over(tx, giver, taker)?;
    // What was made in it here goes where the cloud has the directory.
    take_below(tx, local, file_system, Seen::AsItWas)?;
    Ok(())
}

/// [`ItemStore::bind_item`], inside the caller's transaction. On any error the
/// caller drops its transaction and never commits it.
pub(crate) fn bind_item(tx: &Transaction<'_>, item: LocalItemId, cloud_item: &CloudItemReference) -> Result<(), TreeError> {
    let taker = read_below_root(tx, item)?;
    if taker.cloud_item.is_some() || taker.local.is_none() {
        return Err(refuse(format!("item {item} is not a new item of the folder: it has a binding, or the folder does not show it")));
    }
    match find_bound_item(tx, cloud_item)? {
        None => {
            crate::step_memory::drop_facts_of_binding(tx, item)?;
            set_binding(tx, item, cloud_item)
        }
        Some(holder) if holder.local.is_some() => Err(refuse(format!("the folder shows item {} as the cloud item {}: item {item} is not bound to it too", holder.local_item_id, cloud_item.item_id.as_str()))),
        Some(holder) => merge_items(tx, item, holder.local_item_id),
    }
}

/// [`ItemStore::make_cloud_item`], inside the caller's transaction. On any error the
/// caller drops its transaction and never commits it.
pub(crate) fn make_cloud_item(tx: &Transaction<'_>, cloud_item: &CloudItemReference, kind: ItemKind, file_system: CloudFileSystemId) -> Result<LocalItemId, TreeError> {
    if let Some(holder) = find_bound_item(tx, cloud_item)? {
        return Err(refuse(format!("item {} is the cloud item {} already", holder.local_item_id, cloud_item.item_id.as_str())));
    }
    insert_item(tx, kind, Some(cloud_item), None, ContentPresence::NotOnDisk, false, file_system)
}

/// The root of the folder is bound to `root`, the root of the drive, and the account's own file
/// system is that folder. The reference is row 1's whatever row was made first: a row that has it
/// already (a page of a listing named children before the root, and their parent got a row at that
/// first mention) goes, and what the cloud has in it, and what was agreed to be in it, is in the
/// root. Inside the caller's transaction, which is dropped on any error.
pub(crate) fn bind_root(conn: &Connection, root: &CloudItemReference) -> Result<(), TreeError> {
    match find_bound_item(conn, root)? {
        Some(holder) if holder.local_item_id == LocalItemId::ROOT => return Ok(()),
        Some(holder) if holder.local.is_some() || holder.kind != ItemKind::Directory => {
            return Err(refuse(format!("item {} is bound to the root of the drive, and is a file or an item the folder shows: it is not the root", holder.local_item_id)));
        }
        Some(holder) => {
            move_children_of_binding(conn, holder.local_item_id, LocalItemId::ROOT)?;
            crate::step_memory::follow_binding(conn, holder.local_item_id, LocalItemId::ROOT)?;
            delete_item(conn, holder.local_item_id)?;
        }
        None => {}
    }
    set_binding(conn, LocalItemId::ROOT, root)?;
    set_own_root(conn, root)
}

#[cfg(test)]
mod tests;
