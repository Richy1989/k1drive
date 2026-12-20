use std::any::Any;

use tokio::io::AsyncReadExt;

use super::*;
use crate::cloud_item::ContentHash;

/// A hasher that writes down the bytes it took, so that a test sees what was hashed.
#[derive(Default)]
struct Taken(Vec<u8>);

impl ContentHasher for Taken {
    fn update(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    fn finish(&self) -> ContentHash {
        ContentHash::new(format!("{} bytes", self.0.len()))
    }

    fn combine(&mut self, _part: &dyn ContentHasher) {
        unreachable!("a web link is hashed whole")
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

const PAGE: &str = "https://onedrive.live.com/personal/c/_layouts/15/doc.aspx?resid=R&cid=c";

#[test]
fn a_web_links_bytes_open_its_page_and_name_nothing_else() {
    let bytes = String::from_utf8(bytes_of("https://docs.google.com/spreadsheets/d/X/edit?a=1&b=\"2\"")).unwrap();
    assert!(bytes.contains("content=\"0; url=https://docs.google.com/spreadsheets/d/X/edit?a=1&amp;b=&quot;2&quot;\""), "{bytes}");
    assert!(bytes.contains("<a href=\"https://docs.google.com/spreadsheets/d/X/edit?a=1&amp;b=&quot;2&quot;\">"), "{bytes}");
    assert_eq!(bytes_of("https://x/1"), bytes_of("https://x/1"), "the same page, the same bytes");
}

#[test]
fn a_web_links_content_is_its_bytes_hashed_by_the_drives_hasher() {
    let mut hasher = Taken::default();
    let content = content_of(PAGE, 1_700_000_000, &mut hasher);
    let bytes = bytes_of(PAGE);
    assert_eq!(hasher.0, bytes, "the hasher took the bytes, whole");
    assert_eq!(content.size, Some(bytes.len() as u64));
    assert_eq!(content.hash, Some(ContentHash::new(format!("{} bytes", bytes.len()))));
    assert_eq!(content.mtime, 1_700_000_000);
    assert_eq!(content.content_tag, None, "told by the hash alone");
    assert_eq!(content.mime.as_deref(), Some("text/html"));
}

#[tokio::test]
async fn a_read_of_a_web_link_serves_the_range_asked_and_the_whole_hash() {
    let bytes = bytes_of(PAGE);
    let size = bytes.len() as u64;
    let mut read = super::read(PAGE, ByteRange { from: 9, end: Some(20) }, 5, &mut Taken::default());
    let mut part = Vec::new();
    read.stream.read_to_end(&mut part).await.unwrap();
    assert_eq!(part, bytes[9..20]);
    assert_eq!((read.served_from, read.size, read.mtime, read.content_tag), (9, Some(size), 5, None));
    assert_eq!(read.hash, Some(ContentHash::new(format!("{size} bytes"))), "the hash is the whole content's");

    let mut past = super::read(PAGE, ByteRange { from: size + 4, end: None }, 5, &mut Taken::default());
    let mut nothing = Vec::new();
    past.stream.read_to_end(&mut nothing).await.unwrap();
    assert!(nothing.is_empty(), "a range past the end serves nothing");
    assert_eq!(past.served_from, size);
}

#[test]
fn a_name_sent_back_loses_the_extension_it_ends_with() {
    assert_eq!(strip_extension("Budget 2026.gsheet.html", ".gsheet.html"), "Budget 2026");
    assert_eq!(strip_extension("Notes.onenote.html", ".onenote.html"), "Notes");
    assert_eq!(strip_extension("Budget 2026.html", ".gsheet.html"), "Budget 2026.html", "sent whole");
    assert_eq!(strip_extension(".gsheet.html", ".gsheet.html"), ".gsheet.html", "no name is left before it");
}
