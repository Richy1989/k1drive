//! Which Google items are web links — a Doc, a Sheet, a shortcut: items with no bytes of their
//! own, shown as a small read-only HTML file that opens their page (`docs/design/google-drive.md`
//! §5) — and the extension each kind is shown under ([`is_web_link`], [`extension_of`]). The
//! file itself, its bytes, content and reads, is every service's: `k1drive_cloud::web_link`.
//!
//! **State owned:** none: pure functions.
//!
//! **Tested without the rest:**
// test: an_item_with_no_md5_is_a_web_link_shown_under_its_kinds_extension

use crate::drive_api::file_resource::FileResource;

/// The MIME types of Google's own kinds begin with it.
const GOOGLE_KIND_PREFIX: &str = "application/vnd.google-apps.";

/// Whether `file` is a web link: no folder, and no `md5Checksum`, which Google gives every file
/// with bytes of its own and no other.
pub(crate) fn is_web_link(file: &FileResource) -> bool {
    !file.is_folder() && file.md5_checksum.is_none()
}

/// The extension a web link of `mime_type` is shown under: its kind's, in the form Google's
/// Drive for desktop gives, then `.html`; `.glink.html` for a shortcut and every other type.
pub(crate) fn extension_of(mime_type: &str) -> &'static str {
    match mime_type.strip_prefix(GOOGLE_KIND_PREFIX).unwrap_or_default() {
        "document" => ".gdoc.html",
        "spreadsheet" => ".gsheet.html",
        "presentation" => ".gslides.html",
        "form" => ".gform.html",
        "drawing" => ".gdraw.html",
        "map" => ".gmap.html",
        "site" => ".gsite.html",
        "script" => ".gscript.html",
        "jam" => ".gjam.html",
        "vid" => ".gvid.html",
        _ => ".glink.html",
    }
}

#[cfg(test)]
mod tests;
