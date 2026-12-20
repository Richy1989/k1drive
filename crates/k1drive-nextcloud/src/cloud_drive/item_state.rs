//! The state the folder is told of an item, made of what the server says of it
//! ([`to_item_state`]).
//!
//! **State owned:** none: pure functions.
//!
//! **Answers for:** a folder's tag moves with everything below it, so a folder is told by its
//! name and its place alone: a change deep in the tree is no change of every folder above it.
//!
//! **Tested without the rest:**
// test: a_files_state_holds_its_content_and_its_tags
// test: a_folders_state_does_not_move_with_what_is_in_it
// test: a_folder_encrypted_end_to_end_is_not_shown

use k1drive_cloud::{CloudContent, CloudItemId, CloudItemKind, CloudItemReference, CloudItemState, ContentTag, DriveId, ItemTag, Placement, SkipReason};

use crate::webdav::multistatus::{DavEntry, DavKind};

/// The name of the person's root folder, which the server gives none.
const ROOT_NAME: &str = "Nextcloud";

/// `entry`, of the name `name` in the folder `parent`, as a state of `drive`; the root with no
/// parent.
pub(crate) fn to_item_state(entry: &DavEntry, drive: &DriveId, parent: Option<&str>, name: &str) -> CloudItemState {
    let reference = |id: &str| CloudItemReference { drive_id: drive.clone(), item_id: CloudItemId::new(id) };
    let place = format!("{}/{name}", parent.unwrap_or_default());
    let (kind, content, item_tag, placement) = match &entry.kind {
        DavKind::File { size, mime, .. } => {
            // A listing may run before lost-answer recovery. The stored SHA-1 was
            // supplied by the uploader, so it cannot establish content equality.
            let content = CloudContent { size: Some(*size), mtime: entry.mtime, hash: None, content_tag: Some(ContentTag::from(entry.etag.as_str())), mime: mime.clone() };
            (CloudItemKind::File, Some(content), format!("{}@{place}", entry.etag), Placement::Placed)
        }
        DavKind::Folder { is_encrypted } => {
            let placement = if *is_encrypted { Placement::Skipped(SkipReason::Unsupported) } else { Placement::Placed };
            (CloudItemKind::Directory, None, format!("folder@{place}"), placement)
        }
    };
    CloudItemState {
        item: reference(&entry.id),
        parent: parent.map(reference),
        name: if parent.is_some() { name.to_owned() } else { ROOT_NAME.to_owned() },
        kind,
        content,
        item_tag: Some(ItemTag::new(item_tag)),
        placement,
        child_count: None,
        created_at: None,
        web_link_extension: None,
        shortcut_target: None,
    }
}

#[cfg(test)]
mod tests;
