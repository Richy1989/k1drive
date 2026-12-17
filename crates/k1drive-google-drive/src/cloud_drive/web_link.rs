//! A web link: a Google item with no bytes of its own — a Doc, a Sheet, a shortcut — shown as a
//! small read-only HTML file that opens its page (`docs/design/google-drive.md` §5). What is one
//! ([`is_web_link`]), the extension it is shown under ([`extension_of`]), its bytes
//! ([`bytes_of`]), and a name sent back without its extension ([`strip_extension`]).
//!
//! **State owned:** none: pure functions.
//!
//! **Tested without the rest:**
// test: an_item_with_no_md5_is_a_web_link_shown_under_its_kinds_extension
// test: a_web_links_bytes_open_its_page_and_name_nothing_else
// test: a_name_sent_back_loses_the_extension_it_ends_with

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

/// The bytes of a web link to `page`: a redirect to it and a link, and nothing that changes
/// with the item's name, so that a rename downloads nothing again.
pub(crate) fn bytes_of(page: &str) -> Vec<u8> {
    let page = escape(page);
    format!("<!DOCTYPE html>\n<meta charset=\"utf-8\">\n<meta http-equiv=\"refresh\" content=\"0; url={page}\">\n<a href=\"{page}\">{page}</a>\n").into_bytes()
}

/// `name` without `extension` when it ends with it and keeps a name before it; else whole.
pub(crate) fn strip_extension<'a>(name: &'a str, extension: &str) -> &'a str {
    name.strip_suffix(extension).filter(|stem| !stem.is_empty()).unwrap_or(name)
}

/// `text` as HTML holds it in an attribute and in text.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests;
