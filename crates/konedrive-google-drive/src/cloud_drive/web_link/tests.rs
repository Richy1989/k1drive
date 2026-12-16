use super::*;

fn file(mime_type: &str, md5: Option<&str>) -> FileResource {
    FileResource { id: "F".into(), name: "Budget".into(), mime_type: mime_type.into(), md5_checksum: md5.map(Into::into), ..FileResource::default() }
}

#[test]
fn an_item_with_no_md5_is_a_web_link_shown_under_its_kinds_extension() {
    assert!(is_web_link(&file("application/vnd.google-apps.spreadsheet", None)));
    assert!(is_web_link(&file("application/vnd.google-apps.shortcut", None)));
    assert!(!is_web_link(&file("text/plain", Some("d41d8cd98f00b204e9800998ecf8427e"))));
    assert!(!is_web_link(&file(crate::drive_api::file_resource::FOLDER_MIME_TYPE, None)), "a folder is a folder");
    assert_eq!(extension_of("application/vnd.google-apps.document"), ".gdoc.html");
    assert_eq!(extension_of("application/vnd.google-apps.spreadsheet"), ".gsheet.html");
    assert_eq!(extension_of("application/vnd.google-apps.presentation"), ".gslides.html");
    assert_eq!(extension_of("application/vnd.google-apps.shortcut"), ".glink.html");
    assert_eq!(extension_of("application/vnd.google-gsuite.encrypted"), ".glink.html", "a type Google adds");
}

#[test]
fn a_web_links_bytes_open_its_page_and_name_nothing_else() {
    let bytes = String::from_utf8(bytes_of("https://docs.google.com/spreadsheets/d/X/edit?a=1&b=\"2\"")).unwrap();
    assert!(bytes.contains("content=\"0; url=https://docs.google.com/spreadsheets/d/X/edit?a=1&amp;b=&quot;2&quot;\""), "{bytes}");
    assert!(bytes.contains("<a href=\"https://docs.google.com/spreadsheets/d/X/edit?a=1&amp;b=&quot;2&quot;\">"), "{bytes}");
    assert_eq!(bytes_of("https://x/1"), bytes_of("https://x/1"), "the same page, the same bytes");
}

#[test]
fn a_name_sent_back_loses_the_extension_it_ends_with() {
    assert_eq!(strip_extension("Budget 2026.gsheet.html", ".gsheet.html"), "Budget 2026");
    assert_eq!(strip_extension("Budget 2026.html", ".gsheet.html"), "Budget 2026.html", "sent whole");
    assert_eq!(strip_extension(".gsheet.html", ".gsheet.html"), ".gsheet.html", "no name is left before it");
}
