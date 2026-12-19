//! What a Graph item is to the cloud's side: the state of an item ([`to_item_state`]), the
//! change of the feed it is ([`to_change`]), and which of OneDrive's own items the folder
//! cannot show (`docs/design/cloud-services.md` §3.2).
//!
//! **State owned:** none: pure functions.
//!
//! **Tested without the rest**, by Graph's items as Graph answers them:
// test: a_file_item_becomes_a_placed_file_state
// test: the_root_removals_and_directories_are_told_apart
// test: an_item_of_onedrives_own_kinds_is_not_placed
// test: an_item_is_in_the_drive_its_answer_names_else_in_the_drives_own
// test: a_hash_is_kept_as_its_kind_writes_it_and_one_that_cannot_be_read_is_none
// test: an_item_whose_answer_names_no_parent_is_never_the_root
// test: a_notebook_is_one_change_a_file_that_opens_it

use k1drive_cloud::{CloudChange, CloudContent, CloudItemId, CloudItemKind, CloudItemReference, CloudItemState, ContentHash, ContentTag, DriveId, ItemTag, Placement, SkipReason};

use super::web_link;
use crate::drive::DriveItem;
use crate::quickxor::{decode_base64, encode_base64};

/// The change of the feed `item` is: the root, an item removed, or an item as it is now,
/// in `own`, the drive the token reaches, where its answer names no drive.
pub(crate) fn to_change(item: &DriveItem, own: Option<&DriveId>) -> Result<CloudChange, String> {
    if item.deleted.is_some() {
        return Ok(CloudChange::Removed(CloudItemId::new(item.id.clone())));
    }
    let state = to_item_state(item, own)?;
    Ok(match item.root.is_some() {
        true => CloudChange::Root(state),
        false => CloudChange::Present(state),
    })
}

/// The state `item` says, in the drive its answer names, else in `own`. The root has no parent and
/// no name: no parent is the root's alone, and an item that is not the root and whose answer names
/// no directory it is in has the parent of the empty id, as an answer that names an empty one,
/// which the store refuses as no parent. A directory has no content, nor has a package; a OneNote
/// notebook of the drive's own is a file that opens it ([`web_link::to_web_link`]). `Err` when no
/// drive is known for it. Whether it was removed is the caller's to read (`DriveItem::deleted`).
pub(crate) fn to_item_state(item: &DriveItem, own: Option<&DriveId>) -> Result<CloudItemState, String> {
    let named = item.parent_reference.as_ref().and_then(|parent| parent.drive_id.clone()).and_then(DriveId::new);
    let Some(drive_id) = named.or_else(|| own.cloned()) else {
        return Err(format!("Graph named no drive of item {}", item.id));
    };
    let reference = |id: &str| CloudItemReference { drive_id: drive_id.clone(), item_id: CloudItemId::new(id) };
    let is_root = item.root.is_some();
    let kind = match item.folder.is_some() || item.package.is_some() || is_root {
        true => CloudItemKind::Directory,
        false => CloudItemKind::File,
    };
    let content = (kind == CloudItemKind::File).then(|| CloudContent {
        size: item.size.unwrap_or(0),
        mtime: item.mtime(),
        hash: content_hash_of(item),
        content_tag: item.c_tag.clone().map(ContentTag::new),
        mime: item.file.as_ref().and_then(|file| file.mime_type.clone()),
    });
    let child_count = item.folder.as_ref().and_then(|folder| folder.get("childCount")).and_then(serde_json::Value::as_u64);
    let state = CloudItemState {
        item: reference(&item.id),
        parent: match is_root {
            true => None,
            false => Some(reference(item.parent_reference.as_ref().and_then(|parent| parent.id.as_deref()).unwrap_or_default())),
        },
        name: match is_root {
            true => String::new(),
            false => item.name.clone().unwrap_or_default(),
        },
        kind,
        content,
        item_tag: item.e_tag.clone().map(ItemTag::new),
        placement: match is_root {
            true => Placement::Placed,
            false => decide_placement(item),
        },
        child_count,
        created_at: item.created_date_time.as_deref().and_then(k1drive_cloud::timestamps::parse_rfc3339),
        web_link_extension: None,
    };
    Ok(if web_link::is_notebook(item) { web_link::to_web_link(state, item) } else { state })
}

/// Which of OneDrive's own items the folder cannot show: an item shared with the account
/// (`remoteItem`), a package, the Personal Vault, and an item that is neither a file nor a
/// directory. A OneNote notebook of the drive's own, a package too, is decided in
/// [`web_link`]. The folder's own reasons (a name, an id) are the listing's.
fn decide_placement(item: &DriveItem) -> Placement {
    let reason = if item.remote_item.is_some() {
        Some(SkipReason::Shared)
    } else if item.package.is_some() {
        Some(SkipReason::Unsupported)
    } else if item.special_folder.as_ref().and_then(|special| special.name.as_deref()) == Some("vault") {
        Some(SkipReason::PersonalVault)
    } else if item.file.is_none() && item.folder.is_none() {
        Some(SkipReason::Unsupported)
    } else {
        None
    };
    reason.map_or(Placement::Placed, Placement::Skipped)
}

/// The QuickXorHash Graph gives of `item`'s content, as the hasher writes it; `None` for a
/// text that is no such hash, which no content can be checked against.
pub(crate) fn content_hash_of(item: &DriveItem) -> Option<ContentHash> {
    let bytes = decode_base64(item.quick_xor_hash()?)?;
    Some(ContentHash::new(encode_base64(&bytes)))
}

#[cfg(test)]
mod tests;
