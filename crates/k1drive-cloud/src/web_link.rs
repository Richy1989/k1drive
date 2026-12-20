//! A web link: a cloud item with no bytes of its own — a Google Doc, a OneNote notebook — shown
//! as a small read-only HTML file that opens its page (`docs/design/cloud-services.md` §6.4). Its
//! bytes ([`bytes_of`]), its content as a listing gives it ([`content_of`]), a range of it as a
//! read ([`read`]), and a name sent back without the extension it is shown under
//! ([`strip_extension`]). Which item is one, and its extension, are each service's.
//!
//! **State owned:** none: pure functions.
//!
//! **Tested without the rest:**
// test: a_web_links_bytes_open_its_page_and_name_nothing_else
// test: a_web_links_content_is_its_bytes_hashed_by_the_drives_hasher
// test: a_read_of_a_web_link_serves_the_range_asked_and_the_whole_hash
// test: a_name_sent_back_loses_the_extension_it_ends_with

use crate::cloud_item::CloudContent;
use crate::content_read::{ByteRange, ContentHasher, ContentRead};

/// The MIME type of a web link's bytes: the thumbnailer asks nothing of it.
pub const MIME_TYPE: &str = "text/html";

/// The bytes of a web link to `page`: a redirect to it and a link, and nothing that changes
/// with the item's name, so that a rename downloads nothing again.
pub fn bytes_of(page: &str) -> Vec<u8> {
    let page = escape(page);
    format!("<!DOCTYPE html>\n<meta charset=\"utf-8\">\n<meta http-equiv=\"refresh\" content=\"0; url={page}\">\n<a href=\"{page}\">{page}</a>\n").into_bytes()
}

/// The content of a web link to `page` at `mtime`: its bytes' size, their hash by `hasher`
/// (a fresh one of the drive's kind), the MIME type of HTML and no content tag, so that the
/// bytes are told by their hash alone.
pub fn content_of(page: &str, mtime: i64, hasher: &mut dyn ContentHasher) -> CloudContent {
    let bytes = bytes_of(page);
    hasher.update(&bytes);
    CloudContent { size: Some(bytes.len() as u64), mtime, hash: Some(hasher.finish()), content_tag: None, mime: Some(MIME_TYPE.into()) }
}

/// The bytes of a web link to `page` in `range`, as a read of a content at `mtime`: the size and
/// the hash, by `hasher` (a fresh one of the drive's kind), of the whole.
pub fn read(page: &str, range: ByteRange, mtime: i64, hasher: &mut dyn ContentHasher) -> ContentRead {
    let bytes = bytes_of(page);
    let size = bytes.len() as u64;
    let from = range.from.min(size);
    let end = range.end.unwrap_or(size).clamp(from, size);
    hasher.update(&bytes);
    let part = bytes[from as usize..end as usize].to_vec();
    ContentRead { served_from: from, size: Some(size), mtime, content_tag: None, hash: Some(hasher.finish()), stream: Box::new(std::io::Cursor::new(part)) }
}

/// `name` without `extension` when it ends with it and keeps a name before it; else whole.
pub fn strip_extension<'a>(name: &'a str, extension: &str) -> &'a str {
    name.strip_suffix(extension).filter(|stem| !stem.is_empty()).unwrap_or(name)
}

/// `text` as HTML holds it in an attribute and in text.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests;
