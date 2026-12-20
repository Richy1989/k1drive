//! What the server says of files and folders: the `207 Multi-Status` answer of a `PROPFIND` or
//! a `SEARCH`, read into its entries ([`DavEntry`]).
//!
//! **State owned:** none: a pure function.
//!
//! **Answers for:** an answer is read whole or not at all. An entry that lacks what tells it
//! (its id, its tag, a file's size) refuses the whole answer, and so does anything in it that is no
//! entry: an entry left out in silence would be taken for one that was deleted.
//!
//! **Tested without the rest:**
// test: the_entries_of_an_answer_are_read_with_their_properties
// test: a_sha1_is_read_in_either_case
// test: an_answer_that_lacks_something_is_refused_whole
// test: an_answer_with_something_unknown_in_it_is_refused_whole
// test: an_answer_to_a_write_says_whether_all_of_it_was_done
// test: an_empty_fingerprint_is_told_from_none
// test: a_tag_is_read_without_its_quotes_and_a_weak_one_is_refused
// test: an_answer_to_a_write_of_another_item_or_without_its_property_is_not_done
// test: a_kind_or_encryption_said_twice_or_unknown_is_refused
// test: one_completed_write_does_not_cover_another_missing_status
// test: a_result_hidden_in_another_response_is_not_an_absent_item
// test: a_list_of_tags_and_a_value_in_pieces_are_refused

use k1drive_cloud::timestamps::parse_http_date;
use percent_encoding::percent_decode_str;
use roxmltree::{Document, Node};
use url::Url;

const DAV: &str = "DAV:";
const OWNCLOUD: &str = "http://owncloud.org/ns";
const NEXTCLOUD: &str = "http://nextcloud.org/ns";

/// The properties a search asks for, as the body of a request holds them.
pub(crate) const PROPERTIES: &str = "<d:prop><d:resourcetype/><d:getetag/><d:getlastmodified/><d:getcontentlength/><d:getcontenttype/>\
     <oc:fileid/><oc:checksums/><nc:is-encrypted/></d:prop>";

/// [`PROPERTIES`] with the data fingerprint, which every item says: so each answer tells by itself
/// which state of the server it is of.
pub(crate) const PROPERTIES_AND_STATE: &str = "<d:prop><d:resourcetype/><d:getetag/><d:getlastmodified/><d:getcontentlength/><d:getcontenttype/>\
     <oc:fileid/><oc:checksums/><nc:is-encrypted/><oc:data-fingerprint/></d:prop>";

/// The namespaces [`PROPERTIES`] is written with.
pub(crate) const NAMESPACES: &str = r#"xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns" xmlns:nc="http://nextcloud.org/ns""#;

/// A file or a folder as the server describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DavEntry {
    /// Its path at the server, unescaped, with no `/` at its end.
    pub path: String,
    /// `oc:fileid`: kept when the item is renamed or moved.
    pub id: String,
    /// The entry's tag: of a file's content, and of a folder with everything below it.
    pub etag: String,
    /// When the content was last modified, Unix seconds; 0 where the server did not say it.
    pub mtime: i64,
    pub kind: DavKind,
    /// `oc:data-fingerprint`, the server's: another one than before says that the server
    /// was put back from a backup. Most often empty, which is a value too; `None` where it is not said.
    pub data_fingerprint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DavKind {
    File {
        size: u64,
        mime: Option<String>,
        /// In lower-case hexadecimal, where a client sent one with the content.
        sha1: Option<String>,
    },
    Folder {
        /// Encrypted end to end: the server has only scrambled names and contents of what is in
        /// it.
        is_encrypted: bool,
    },
}

/// Why an answer is not taken.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UnreadableAnswer {
    #[error("it is not XML: {0}")]
    NotXml(String),
    #[error("it is no multi-status answer")]
    NotMultiStatus,
    #[error("it holds something unknown")]
    Unexpected,
    #[error("an entry has no readable address")]
    NoAddress,
    #[error("an entry has no {0}")]
    Lacks(&'static str),
}

/// The entries of `answer`, whose addresses are relative to `base`.
pub(crate) fn read_multistatus(answer: &str, base: &Url) -> Result<Vec<DavEntry>, UnreadableAnswer> {
    let document = Document::parse(answer).map_err(|e| UnreadableAnswer::NotXml(e.pos().to_string()))?;
    let root = document.root_element();
    if !root.has_tag_name((DAV, "multistatus")) {
        return Err(UnreadableAnswer::NotMultiStatus);
    }
    let mut entries = Vec::new();
    for node in root.children() {
        if node.has_tag_name((DAV, "response")) {
            entries.push(read_entry(node, base)?);
        } else if node.is_element() || node.is_text() && !node.text().unwrap_or_default().trim().is_empty() {
            return Err(UnreadableAnswer::Unexpected);
        }
    }
    // A share may give one id several paths. A path must still identify just one entry.
    let mut paths = std::collections::HashSet::new();
    if entries.iter().any(|entry| !paths.insert(&entry.path)) {
        return Err(UnreadableAnswer::Unexpected);
    }
    Ok(entries)
}

/// Whether `answer` to a write of the item at `at` says that all of it was done: one that says
/// nothing does not, nor one that speaks of another item, and each of `properties` set must be
/// said to be done.
pub(crate) fn is_all_done(answer: &str, at: &Url, properties: &[(&str, &str)]) -> Result<bool, UnreadableAnswer> {
    let document = Document::parse(answer).map_err(|e| UnreadableAnswer::NotXml(e.pos().to_string()))?;
    let root = document.root_element();
    if !root.has_tag_name((DAV, "multistatus")) {
        return Err(UnreadableAnswer::NotMultiStatus);
    }
    let mut any = false;
    for response in root.children().filter(significant) {
        if !response.has_tag_name((DAV, "response")) || !write_completed(response, at, properties) {
            return Ok(false);
        }
        any = true;
    }
    Ok(any)
}

fn significant(node: &Node<'_, '_>) -> bool {
    node.is_element() || node.is_text() && !node.text().unwrap_or_default().trim().is_empty()
}

/// Each response needs its own status or a status for each group of properties, and is of the
/// item at `at`.
fn write_completed(response: Node<'_, '_>, at: &Url, properties: &[(&str, &str)]) -> bool {
    let (mut href, mut status, mut groups) = (false, false, false);
    let mut done = Vec::new();
    for node in response.children().filter(significant) {
        if node.has_tag_name((DAV, "href")) && !href && !node.children().any(|c| c.is_element()) && node.text().is_some_and(|text| is_at(text, at)) {
            href = true;
        } else if node.has_tag_name((DAV, "status")) && !status && completed_status(node) {
            status = true;
        } else if node.has_tag_name((DAV, "propstat")) {
            let (mut prop, mut completed) = (None, false);
            for field in node.children().filter(significant) {
                if field.has_tag_name((DAV, "prop")) && prop.is_none() {
                    prop = Some(field);
                } else if field.has_tag_name((DAV, "status")) && !completed && completed_status(field) {
                    completed = true;
                } else {
                    return false;
                }
            }
            let Some(prop) = prop.filter(|_| completed) else { return false };
            done.extend(prop.children().filter(Node::is_element).map(|field| (field.tag_name().namespace().unwrap_or_default().to_owned(), field.tag_name().name().to_owned())));
            groups = true;
        } else {
            return false;
        }
    }
    let is_each_done = properties.iter().all(|(namespace, name)| done.iter().any(|(ns, n)| ns == namespace && n == name));
    href && status != groups && is_each_done
}

/// Whether `href`, as an answer writes it, names the item at `at`.
fn is_at(href: &str, at: &Url) -> bool {
    let Ok(address) = at.join(href.trim()) else { return false };
    address.origin() == at.origin() && address.query().is_none() && address.fragment().is_none() && decoded_path(&address).is_some_and(|path| Some(path) == decoded_path(at))
}

fn completed_status(status: Node<'_, '_>) -> bool {
    matches!(status_code(status), Some("200" | "201" | "204"))
}

fn status_code<'a>(status: Node<'a, '_>) -> Option<&'a str> {
    if status.children().count() != 1 || !status.first_child()?.is_text() {
        return None;
    }
    let mut words = status.text()?.split_whitespace();
    match words.next()? {
        "HTTP/1.0" | "HTTP/1.1" | "HTTP/2" => words.next(),
        _ => None,
    }
}

/// The last name of each address of `answer` that has a size, with the size.
pub(crate) fn read_sizes(answer: &str) -> Result<Vec<(String, u64)>, UnreadableAnswer> {
    let document = Document::parse(answer).map_err(|e| UnreadableAnswer::NotXml(e.pos().to_string()))?;
    if !document.root_element().has_tag_name((DAV, "multistatus")) {
        return Err(UnreadableAnswer::NotMultiStatus);
    }
    let responses = document.root_element().children().filter(|node| node.has_tag_name((DAV, "response")));
    Ok(responses
        .filter_map(|response| {
            let name = child(response, DAV, "href")?.text()?.trim().trim_end_matches('/').rsplit('/').next()?.to_owned();
            let size = response.descendants().find(|node| node.has_tag_name((DAV, "getcontentlength")))?.text()?.trim().parse().ok()?;
            Some((name, size))
        })
        .collect())
}

fn read_entry(response: Node<'_, '_>, base: &Url) -> Result<DavEntry, UnreadableAnswer> {
    // A missing optional property has a separate 404 group. Anything else
    // incomplete or ambiguous invalidates the answer, including for other ids.
    let mut href = None;
    let mut properties = None;
    for node in response.children().filter(significant) {
        if node.has_tag_name((DAV, "href")) && href.is_none() && node.children().count() == 1 {
            href = Some(node.text().map(str::trim).filter(|text| !text.is_empty()).ok_or(UnreadableAnswer::NoAddress)?);
        } else if node.has_tag_name((DAV, "propstat")) {
            let (mut prop, mut status) = (None, None);
            for field in node.children().filter(significant) {
                if field.has_tag_name((DAV, "prop")) && prop.is_none() {
                    prop = Some(field);
                } else if field.has_tag_name((DAV, "status")) && status.is_none() {
                    status = Some(status_code(field).ok_or(UnreadableAnswer::Unexpected)?);
                } else {
                    return Err(UnreadableAnswer::Unexpected);
                }
            }
            match (status, prop) {
                (Some("200"), Some(group)) if properties.is_none() => properties = Some(group),
                (Some("404"), Some(_)) => {}
                _ => return Err(UnreadableAnswer::Unexpected),
            }
        } else {
            return Err(UnreadableAnswer::Unexpected);
        }
    }
    if response.descendants().skip(1).any(|node| node.has_tag_name((DAV, "response")) || node.has_tag_name((DAV, "error"))) {
        return Err(UnreadableAnswer::Unexpected);
    }
    let address = base.join(href.ok_or(UnreadableAnswer::NoAddress)?).map_err(|_| UnreadableAnswer::NoAddress)?;
    if address.origin() != base.origin() || address.query().is_some() || address.fragment().is_some() {
        return Err(UnreadableAnswer::NoAddress);
    }
    let path = decoded_path(&address).ok_or(UnreadableAnswer::NoAddress)?;
    let found = properties.ok_or(UnreadableAnswer::Lacks("properties"))?;
    // Each is said once, as one text: the first piece of a text that is cut up is another value.
    for (namespace, name) in [(OWNCLOUD, "fileid"), (OWNCLOUD, "data-fingerprint"), (DAV, "getetag"), (DAV, "getcontentlength"), (NEXTCLOUD, "is-encrypted")] {
        let mut fields = found.children().filter(|node| node.has_tag_name((namespace, name)));
        if fields.next().is_some_and(|field| field.children().count() > 1 || field.children().any(|child| !child.is_text())) || fields.next().is_some() {
            return Err(UnreadableAnswer::Unexpected);
        }
    }
    // What an item is, said once: the first of two would be a guess.
    if found.children().filter(|node| node.has_tag_name((DAV, "resourcetype"))).count() > 1 {
        return Err(UnreadableAnswer::Unexpected);
    }
    let text = |namespace, name| child(found, namespace, name).and_then(|node| node.text()).map(str::trim).filter(|text| !text.is_empty());

    let is_folder = child(found, DAV, "resourcetype").is_some_and(|kind| child(kind, DAV, "collection").is_some());
    let kind = if is_folder {
        // A spelling not known here is no "no": what is encrypted is never read as plain.
        let is_encrypted = match text(NEXTCLOUD, "is-encrypted") {
            None | Some("0" | "false") => false,
            Some("1" | "true") => true,
            Some(_) => return Err(UnreadableAnswer::Unexpected),
        };
        DavKind::Folder { is_encrypted }
    } else {
        DavKind::File {
            size: text(DAV, "getcontentlength").and_then(|size| size.parse().ok()).ok_or(UnreadableAnswer::Lacks("size"))?,
            mime: text(DAV, "getcontenttype").map(str::to_owned),
            sha1: child(found, OWNCLOUD, "checksums").and_then(|sums| sums.descendants().filter_map(|node| node.text()).find_map(read_sha1)),
        }
    };
    Ok(DavEntry {
        path,
        // A number, always: another is looked for by none.
        id: text(OWNCLOUD, "fileid").filter(|id| id.bytes().all(|b| b.is_ascii_digit())).ok_or(UnreadableAnswer::Lacks("id"))?.to_owned(),
        etag: text(DAV, "getetag").and_then(read_etag).ok_or(UnreadableAnswer::Lacks("tag"))?,
        mtime: text(DAV, "getlastmodified").and_then(read_http_time).unwrap_or(0),
        kind,
        data_fingerprint: child(found, OWNCLOUD, "data-fingerprint").map(|node| node.text().unwrap_or_default().trim().to_owned()),
    })
}

fn child<'a, 'input>(node: Node<'a, 'input>, namespace: &str, name: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|child| child.tag_name().namespace() == Some(namespace) && child.tag_name().name() == name)
}

/// The path of `url`, unescaped, with no `/` at its end; `None` where it is no UTF-8.
pub(crate) fn decoded_path(url: &Url) -> Option<String> {
    let path = percent_decode_str(url.path()).decode_utf8().ok()?;
    Some(path.trim_end_matches('/').to_owned())
}

/// The tag `text` writes, without its quotes. `None` where it is not one strong tag: a weak one
/// (`W/`) is not held to one version, and a write sent with a list of tags is held to any of them.
/// A tag is read as it is written: one with an ending that another lacks is another tag.
pub(crate) fn read_etag(text: &str) -> Option<String> {
    let text = text.trim();
    if text.starts_with("W/") {
        return None;
    }
    let text = text.strip_prefix('"').and_then(|text| text.strip_suffix('"')).unwrap_or(text);
    (!text.is_empty() && !text.contains('"')).then(|| text.to_owned())
}

/// The SHA-1 among checksums as clients write them: `SHA1:… MD5:… ADLER32:…`, in either case.
pub(crate) fn read_sha1(text: &str) -> Option<String> {
    let sum = text.split_whitespace().filter_map(|sum| sum.split_once(':')).find(|(kind, _)| kind.eq_ignore_ascii_case("sha1"))?.1;
    (sum.len() == 40 && sum.bytes().all(|b| b.is_ascii_hexdigit())).then(|| sum.to_ascii_lowercase())
}

fn read_http_time(text: &str) -> Option<i64> {
    let since = parse_http_date(text)?.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(since.as_secs()).ok()
}

#[cfg(test)]
mod tests;
