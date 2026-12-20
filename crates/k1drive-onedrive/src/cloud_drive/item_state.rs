//! What a Graph item is to the cloud's side: the state of an item ([`to_item_state`]), the
//! change of the feed it is ([`to_change`]), which of OneDrive's own items the folder
//! cannot show (`docs/design/cloud-services.md` §3.2), and what a shortcut points to
//! (`docs/design/shared-folders.md` §3.3).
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
// test: a_shortcut_to_a_folder_of_another_drive_is_a_directory_with_its_target
// test: a_shared_folders_drive_named_without_its_leading_zero_is_the_drive_its_items_name
// test: a_shortcut_to_a_file_a_library_or_the_own_drive_is_skipped
// test: a_notebook_is_one_change_a_file_that_opens_it
// test: a_size_below_0_or_left_out_is_no_size_of_a_file_and_nothing_to_a_directory_or_a_notebook

use k1drive_cloud::{CloudChange, CloudContent, CloudItemId, CloudItemKind, CloudItemReference, CloudItemState, ContentHash, ContentTag, DriveId, ItemTag, Placement, SkipReason};

use super::web_link;
use crate::drive::item::valid_size;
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
/// notebook is a file that opens it ([`web_link::to_web_link`]), in the drive it is in. `Err` when
/// no drive is known for it. Whether it was removed is the caller's to read (`DriveItem::deleted`).
pub(crate) fn to_item_state(item: &DriveItem, own: Option<&DriveId>) -> Result<CloudItemState, String> {
    let named = item.parent_reference.as_ref().and_then(|parent| parent.drive_id.clone()).and_then(DriveId::new);
    let Some(drive_id) = named.or_else(|| own.cloned()) else {
        return Err(format!("Graph named no drive of item {}", item.id));
    };
    let reference = |id: &str| CloudItemReference { drive_id: drive_id.clone(), item_id: CloudItemId::new(id) };
    let is_root = item.root.is_some();
    let shortcut = decide_shortcut(item, &drive_id);
    let shortcut_target = match &shortcut {
        Some(Shortcut::Folder(target)) => Some(target.clone()),
        Some(Shortcut::Skipped(_)) | None => None,
    };
    let kind = match item.folder.is_some() || item.package.is_some() || is_root || shortcut_target.is_some() {
        true => CloudItemKind::Directory,
        false => CloudItemKind::File,
    };
    let content = (kind == CloudItemKind::File).then(|| CloudContent {
        // Left out, it is no more known than one below 0: Graph says the 0 of an empty file.
        size: valid_size(item.size),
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
        placement: match (is_root, shortcut) {
            (true, _) => Placement::Placed,
            (false, Some(Shortcut::Folder(_))) => Placement::Placed,
            (false, Some(Shortcut::Skipped(reason))) => Placement::Skipped(reason),
            (false, None) => decide_placement(item),
        },
        child_count,
        created_at: item.created_date_time.as_deref().and_then(k1drive_cloud::timestamps::parse_rfc3339),
        web_link_extension: None,
        shortcut_target,
    };
    Ok(if web_link::is_notebook(item) { web_link::to_web_link(state, item) } else { state })
}

/// What a shortcut of the drive `drive_id` is to the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Shortcut {
    /// A folder of another drive, listed from there.
    Folder(CloudItemReference),
    /// Not shown, and why: a file or a notebook, a SharePoint library, or no folder of another
    /// drive.
    Skipped(SkipReason),
}

/// Whether `item`, of the drive `drive_id`, is a shortcut (`remoteItem`), and what the folder
/// makes of it: a folder of another drive is shown with its target; a shortcut into a
/// SharePoint library (`docs/design/shared-folders.md` §3.6), a shortcut to a file or to a
/// OneNote notebook, a folder with a `package` facet, one whose target is not named, and
/// one into the drive's own items are not shown. `None` for an item that is no shortcut.
fn decide_shortcut(item: &DriveItem, drive_id: &DriveId) -> Option<Shortcut> {
    let remote = item.remote_item.as_ref()?;
    let target_drive = remote.parent_reference.as_ref();
    if target_drive.and_then(|parent| parent.drive_type.as_deref()) == Some("documentLibrary") {
        return Some(Shortcut::Skipped(SkipReason::Library));
    }
    let target = match (remote.id.as_deref(), target_drive.and_then(|parent| parent.drive_id.clone()).and_then(DriveId::new)) {
        (Some(id), Some(target_drive)) if !id.is_empty() && target_drive != *drive_id => CloudItemReference { drive_id: target_drive, item_id: CloudItemId::new(id) },
        _ => return Some(Shortcut::Skipped(SkipReason::Shared)),
    };
    Some(match remote.folder.is_some() && remote.package.is_none() {
        true => Shortcut::Folder(target),
        false => Shortcut::Skipped(SkipReason::Shared),
    })
}

/// Which of OneDrive's own items the folder cannot show, of an item that is no shortcut
/// ([`decide_shortcut`]): a package, the Personal Vault, and an item that is neither a file nor
/// a directory. A OneNote notebook, a package too, is decided in [`web_link`]. The folder's own
/// reasons (a name, an id) are the listing's.
fn decide_placement(item: &DriveItem) -> Placement {
    let reason = if item.package.is_some() {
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
