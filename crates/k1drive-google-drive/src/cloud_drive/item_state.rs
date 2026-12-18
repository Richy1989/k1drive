//! What a Drive file is to the cloud's side (`docs/design/google-drive.md` §3): the state of an
//! item ([`to_item_state`]), the change of the feed an entry is ([`to_change`]), and the tag a
//! move or a removal must still find ([`item_tag_of`]).
//!
//! **State owned:** none: pure functions.
//!
//! **Tested without the rest**, by Drive's files as Google answers them:
// test: a_file_becomes_a_placed_file_with_its_md5_and_head_revision
// test: a_google_document_becomes_a_web_link_whose_content_is_its_page
// test: the_feeds_entries_are_the_root_an_item_or_a_removal
// test: the_item_tag_changes_with_what_a_move_or_removal_must_find_and_nothing_else

use k1drive_cloud::timestamps::parse_rfc3339;
use k1drive_cloud::{CloudChange, CloudContent, CloudItemId, CloudItemKind, CloudItemReference, CloudItemState, ContentHash, ContentTag, DriveId, ItemTag, Placement, SkipReason};

use super::web_link;
use crate::drive_api::file_resource::{Change, FileResource};
use crate::md5_hasher::Md5Hasher;

/// The MIME type a web link's content is given: an HTML file, which no thumbnail is asked of.
const WEB_LINK_MIME_TYPE: &str = "text/html";

/// The change of the feed `change` is, in the drive whose root is `root`: `None` for a shared
/// drive's own change, which My Drive's feed does not list. An item removed, trashed, or in no
/// folder (no longer in My Drive) is `Removed`.
pub(crate) fn to_change(change: &Change, drive: &DriveId, root: &str) -> Option<CloudChange> {
    if change.change_type == "drive" {
        return None;
    }
    let removed = || CloudChange::Removed(CloudItemId::new(change.file_id.clone()));
    let Some(file) = change.file.as_ref().filter(|_| !change.removed) else {
        return Some(removed());
    };
    Some(match (file.id == root, file.trashed, file.parents.is_empty()) {
        (true, _, _) => CloudChange::Root(to_item_state(file, drive, root)),
        (false, true, _) | (false, _, true) => removed(),
        _ => CloudChange::Present(to_item_state(file, drive, root)),
    })
}

/// The state `file` says, in `drive`, whose root folder is `root`. The root has no parent and
/// no name. A folder has no content; a web link has the bytes of its page
/// ([`web_link::bytes_of`]), with their size and MD5, and the extension it is shown under; one
/// with no page is not placed. Whether it is trashed is the caller's to read.
pub(crate) fn to_item_state(file: &FileResource, drive: &DriveId, root: &str) -> CloudItemState {
    let reference = |id: &str| CloudItemReference { drive_id: drive.clone(), item_id: CloudItemId::new(id) };
    let is_root = file.id == root;
    let kind = match file.is_folder() || is_root {
        true => CloudItemKind::Directory,
        false => CloudItemKind::File,
    };
    let is_web_link = kind == CloudItemKind::File && web_link::is_web_link(file);
    let mtime = file.modified_time.as_deref().and_then(parse_rfc3339).unwrap_or(0);
    let content = (kind == CloudItemKind::File).then(|| match is_web_link {
        true => {
            let bytes = web_link::bytes_of(file.web_view_link.as_deref().unwrap_or_default());
            CloudContent { size: bytes.len() as u64, mtime, hash: Some(Md5Hasher::of(&bytes)), content_tag: None, mime: Some(WEB_LINK_MIME_TYPE.into()) }
        }
        false => CloudContent {
            size: file.size.unwrap_or(0),
            mtime,
            hash: file.md5_checksum.clone().map(ContentHash::new),
            content_tag: file.head_revision_id.clone().map(ContentTag::new),
            mime: Some(file.mime_type.clone()).filter(|mime| !mime.is_empty()),
        },
    });
    let placement = match is_web_link && file.web_view_link.is_none() {
        true => Placement::Skipped(SkipReason::Unsupported),
        false => Placement::Placed,
    };
    CloudItemState {
        item: reference(&file.id),
        parent: (!is_root).then(|| reference(file.parents.first().map(String::as_str).unwrap_or_default())),
        name: match is_root {
            true => String::new(),
            false => file.name.clone(),
        },
        kind,
        content,
        item_tag: Some(item_tag_of(file)),
        placement,
        child_count: None,
        created_at: file.created_time.as_deref().and_then(parse_rfc3339),
        web_link_extension: is_web_link.then(|| web_link::extension_of(&file.mime_type).to_owned()),
        shortcut_target: None,
    }
}

/// The tag of what a move or a removal of `file` must still find: its name, its folder, whether
/// it is trashed, and its content's revision. Not Google's `version`, which rises with changes
/// no feed brings (`docs/design/google-drive.md` §3.2).
pub(crate) fn item_tag_of(file: &FileResource) -> ItemTag {
    let parent = file.parents.first().map(String::as_str).unwrap_or_default();
    let revision = file.head_revision_id.as_deref().unwrap_or_default();
    let described = format!("{}\n{parent}\n{}\n{revision}", file.name, file.trashed);
    ItemTag::new(Md5Hasher::of(described.as_bytes()).into_string())
}

#[cfg(test)]
mod tests;
