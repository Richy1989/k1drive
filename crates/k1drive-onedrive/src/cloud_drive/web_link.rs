//! A OneNote notebook (`docs/design/cloud-services.md` §6.4). Graph gives it as a package: an
//! item that holds the notebook's own files. It is a file to [`OneDrive`](super::OneDrive), a web
//! link shown as `<name>.onenote.html` that opens the notebook in OneNote for the web
//! ([`to_web_link`]); what Graph lists in it are items below that file, which the store keeps as
//! its inside.
//!
//! **State owned:** none: pure functions.
//!
//! **Tested without the rest:**
// test: a_notebook_is_a_web_link_and_no_other_item_is
// test: a_notebooks_state_is_a_file_that_opens_its_page

use k1drive_cloud::{CloudItemKind, CloudItemState, Placement, SkipReason};

use crate::drive::{DriveItem, PackageFacet};
use crate::quickxor::QuickXor;

/// The extension a notebook is shown under, after its name.
const EXTENSION: &str = ".onenote.html";

/// Whether `item` is a OneNote notebook of the drive it is listed in, the account's or that of a
/// folder shared with it: a package of the type `oneNote`, and no shortcut (`remoteItem`), which
/// the folder shows only to a folder (`decide_shortcut`).
pub(crate) fn is_notebook(item: &DriveItem) -> bool {
    item.remote_item.is_none() && item.package.as_ref().is_some_and(PackageFacet::is_one_note)
}

/// The page the notebook `item` opens at; `None` for an item that is no notebook, and when Graph
/// gave none.
pub(crate) fn page_of(item: &DriveItem) -> Option<&str> {
    item.web_url.as_deref().filter(|page| is_notebook(item) && !page.is_empty())
}

/// `state`, what Graph says of `notebook` as of any item, as the web link it is: a file of the
/// same id, name, parent, tag and time, whose content is a web link to its page, hashed by
/// QuickXorHash, shown under [`EXTENSION`]; not placed when Graph gave no page.
pub(crate) fn to_web_link(state: CloudItemState, notebook: &DriveItem) -> CloudItemState {
    let page = page_of(notebook);
    CloudItemState {
        kind: CloudItemKind::File,
        content: Some(k1drive_cloud::web_link::content_of(page.unwrap_or_default(), notebook.mtime(), &mut QuickXor::new())),
        placement: page.map_or(Placement::Skipped(SkipReason::Unsupported), |_| Placement::Placed),
        child_count: None,
        web_link_extension: Some(EXTENSION.into()),
        ..state
    }
}

#[cfg(test)]
mod tests;
