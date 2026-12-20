use super::*;

const ANSWER: &str = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:s="http://sabredav.org/ns" xmlns:oc="http://owncloud.org/ns" xmlns:nc="http://nextcloud.org/ns">
 <d:response><d:href>/nc/remote.php/dav/files/me/My%20Files/</d:href>
  <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype><d:getetag>&quot;e1&quot;</d:getetag><d:getlastmodified>Sun, 06 Nov 1994 08:49:37 GMT</d:getlastmodified><oc:fileid>7</oc:fileid><nc:is-encrypted>0</nc:is-encrypted></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  <d:propstat><d:prop><d:getcontentlength/><oc:checksums/></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat></d:response>
 <d:response><d:href>/nc/remote.php/dav/files/me/My%20Files/%C3%BC%20100%25.txt</d:href>
  <d:propstat><d:prop><d:resourcetype/><d:getetag>&quot;e2&quot;</d:getetag><d:getlastmodified>Sun, 06 Nov 1994 08:49:37 GMT</d:getlastmodified><d:getcontentlength>3</d:getcontentlength><d:getcontenttype>text/plain</d:getcontenttype><oc:fileid>8</oc:fileid><oc:checksums><oc:checksum>MD5:x SHA1:A9993E364706816ABA3E25717850C26C9CD0D89D</oc:checksum></oc:checksums></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
</d:multistatus>"#;

fn base() -> Url {
    Url::parse("https://example.org/nc/remote.php/dav/files/me/My%20Files").unwrap()
}

#[test]
fn the_entries_of_an_answer_are_read_with_their_properties() {
    let entries = read_multistatus(ANSWER, &base()).unwrap();
    assert_eq!(
        entries,
        [
            DavEntry { path: "/nc/remote.php/dav/files/me/My Files".into(), id: "7".into(), etag: "e1".into(), mtime: 784_111_777, kind: DavKind::Folder { is_encrypted: false }, data_fingerprint: None },
            DavEntry {
                path: "/nc/remote.php/dav/files/me/My Files/ü 100%.txt".into(),
                id: "8".into(),
                etag: "e2".into(),
                mtime: 784_111_777,
                kind: DavKind::File { size: 3, mime: Some("text/plain".into()), sha1: Some("a9993e364706816aba3e25717850c26c9cd0d89d".into()) },
                data_fingerprint: None,
            },
        ]
    );
}

#[test]
fn a_sha1_is_read_in_either_case() {
    let sum = "a9993e364706816aba3e25717850c26c9cd0d89d";
    for (text, read) in [(format!("sha1:{sum}"), Some(sum)), (format!("md5:x SHA1:{}", sum.to_uppercase()), Some(sum)), ("SHA1:abc".into(), None), ("SHA256:x".into(), None), (String::new(), None)] {
        assert_eq!(read_sha1(&text).as_deref(), read, "{text}");
    }
}

#[test]
fn an_answer_that_lacks_something_is_refused_whole() {
    let without = |part: &str| read_multistatus(&ANSWER.replacen(part, "", 1), &base());
    assert_eq!(without("<oc:fileid>8</oc:fileid>"), Err(UnreadableAnswer::Lacks("id")));
    assert_eq!(without("<d:getetag>&quot;e2&quot;</d:getetag>"), Err(UnreadableAnswer::Lacks("tag")));
    assert_eq!(without("<d:getcontentlength>3</d:getcontentlength>"), Err(UnreadableAnswer::Lacks("size")));
    assert_eq!(without("<d:href>/nc/remote.php/dav/files/me/My%20Files/</d:href>"), Err(UnreadableAnswer::NoAddress));
    let cut_short = &ANSWER[..ANSWER.len() - 40];
    assert!(matches!(read_multistatus(cut_short, &base()), Err(UnreadableAnswer::NotXml(_))));
    assert_eq!(read_multistatus("<html><body>Maintenance</body></html>", &base()), Err(UnreadableAnswer::NotMultiStatus));
}

#[test]
fn a_tag_is_read_without_its_quotes_and_a_weak_one_is_refused() {
    for text in ["\"abc\"", "abc", " \"abc\" "] {
        assert_eq!(read_etag(text).as_deref(), Some("abc"), "{text}");
    }
    // An ending is a part of the tag: it does not name the version without it.
    assert_eq!(read_etag("\"abc-gzip\"").as_deref(), Some("abc-gzip"));
    for text in ["W/\"abc\"", "w/\"abc\"", "\"\"", "\"a\", \"b\"", "\"abc"] {
        assert_eq!(read_etag(text), None, "{text}");
    }
}

/// The address a write in the tests of its answer is sent to.
fn at_x() -> Url {
    Url::parse("https://example.org/x").unwrap()
}

#[test]
fn an_answer_to_a_write_of_another_item_or_without_its_property_is_not_done() {
    let answer = |href: &str, property: &str| {
        format!(r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>{href}</d:href><d:propstat><d:prop>{property}</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#)
    };
    let modified = [("DAV:", "lastmodified")];
    assert_eq!(is_all_done(&answer("/x", "<d:lastmodified/>"), &at_x(), &modified), Ok(true));
    assert_eq!(is_all_done(&answer("https://example.org/x/", "<d:lastmodified/>"), &at_x(), &modified), Ok(true));
    for href in ["/y", "/x/y", "https://elsewhere.org/x", "/x?y", ""] {
        assert_eq!(is_all_done(&answer(href, "<d:lastmodified/>"), &at_x(), &modified), Ok(false), "{href}");
    }
    for property in ["", "<d:getlastmodified/>", r#"<o:lastmodified xmlns:o="http://owncloud.org/ns"/>"#] {
        assert_eq!(is_all_done(&answer("/x", property), &at_x(), &modified), Ok(false), "{property}");
    }
    let status_only = r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/x</d:href><d:status>HTTP/1.1 200 OK</d:status></d:response></d:multistatus>"#;
    assert_eq!(is_all_done(status_only, &at_x(), &[]), Ok(true));
    assert_eq!(is_all_done(status_only, &at_x(), &modified), Ok(false));
}

#[test]
fn a_kind_or_encryption_said_twice_or_unknown_is_refused() {
    let folder = ANSWER.replacen("<nc:is-encrypted>0</nc:is-encrypted>", "", 1);
    assert_eq!(read_multistatus(&folder, &base()).unwrap()[0].kind, DavKind::Folder { is_encrypted: false });
    for (said, is_encrypted) in [("0", false), ("false", false), ("1", true), ("true", true)] {
        let answer = ANSWER.replacen("<nc:is-encrypted>0</nc:is-encrypted>", &format!("<nc:is-encrypted>{said}</nc:is-encrypted>"), 1);
        assert_eq!(read_multistatus(&answer, &base()).unwrap()[0].kind, DavKind::Folder { is_encrypted }, "{said}");
    }
    for replacement in [
        "<nc:is-encrypted>yes</nc:is-encrypted>",
        "<nc:is-encrypted>0</nc:is-encrypted><nc:is-encrypted>1</nc:is-encrypted>",
        "<nc:is-encrypted>0</nc:is-encrypted><d:resourcetype/>",
    ] {
        let answer = ANSWER.replacen("<nc:is-encrypted>0</nc:is-encrypted>", replacement, 1);
        assert!(read_multistatus(&answer, &base()).is_err(), "{replacement}");
    }
}

#[test]
fn an_empty_fingerprint_is_told_from_none() {
    let read = |property: &str| {
        let answer = format!(
            r#"<d:multistatus {NAMESPACES}><d:response><d:href>/r/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype><d:getetag>"e"</d:getetag><oc:fileid>1</oc:fileid>{property}</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#
        );
        read_multistatus(&answer, &base()).unwrap().remove(0).data_fingerprint
    };
    assert_eq!(read(""), None);
    assert_eq!(read("<oc:data-fingerprint/>").as_deref(), Some(""));
    assert_eq!(read("<oc:data-fingerprint>abc</oc:data-fingerprint>").as_deref(), Some("abc"));
}

/// What is asked for and not there is told by its absence: an answer with anything in it that is not
/// understood tells nothing.
#[test]
fn an_answer_with_something_unknown_in_it_is_refused_whole() {
    let read = |inside: &str| read_multistatus(&format!("<d:multistatus {NAMESPACES}>{inside}</d:multistatus>"), &base());
    assert_eq!(read(""), Ok(Vec::new()));
    assert!(read("<d:responsedescription>incomplete</d:responsedescription>").is_err());
    assert!(read("<d:responsedescription><d:error/></d:responsedescription>").is_err());
    for unknown in ["<d:error/>", "<response/>", "<oc:response/>", "Maintenance"] {
        assert_eq!(read(unknown), Err(UnreadableAnswer::Unexpected), "{unknown}");
    }
    let id = |id: &str| read_multistatus(&ANSWER.replacen("<oc:fileid>8</oc:fileid>", &format!("<oc:fileid>{id}</oc:fileid>"), 1), &base());
    assert!(id("88").is_ok());
    assert_eq!(id("8a"), Err(UnreadableAnswer::Lacks("id")));
}

#[test]
fn an_answer_to_a_write_says_whether_all_of_it_was_done() {
    let read = |statuses: &[&str]| {
        let groups: String = statuses.iter().map(|status| format!("<d:propstat><d:prop/><d:status>HTTP/1.1 {status}</d:status></d:propstat>")).collect();
        is_all_done(&format!(r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/x</d:href>{groups}</d:response></d:multistatus>"#), &at_x(), &[])
    };
    assert_eq!(read(&["200 OK"]), Ok(true));
    for statuses in [&[][..], &["403 Forbidden"], &["200 OK", "424 Failed Dependency"], &["2"], &["2xx"], &["202 Accepted"], &[""]] {
        assert_eq!(read(statuses), Ok(false), "{statuses:?}");
    }
    assert_eq!(is_all_done("<html/>", &at_x(), &[]), Err(UnreadableAnswer::NotMultiStatus));
}

#[test]
fn one_completed_write_does_not_cover_another_missing_status() {
    let answer = r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/a</d:href><d:status>HTTP/1.1 200 OK</d:status></d:response><d:response><d:href>/b</d:href></d:response></d:multistatus>"#;
    assert!(!matches!(is_all_done(answer, &Url::parse("https://example.org/a").unwrap(), &[]), Ok(true)));
}

#[test]
fn a_result_hidden_in_another_response_is_not_an_absent_item() {
    for extra in ["<d:response/>", "<d:error/>", "<d:href>/another</d:href>", "<d:propstat/>"] {
        let answer = ANSWER.replacen("</d:response>", &format!("{extra}</d:response>"), 1);
        assert!(read_multistatus(&answer, &base()).is_err(), "{extra}");
    }
    for replacement in ["HTTP/1.1 503 Busy", "incorrect 200 OK"] {
        assert!(read_multistatus(&ANSWER.replace("HTTP/1.1 404 Not Found", replacement), &base()).is_err());
    }
}

#[test]
fn two_items_at_one_decoded_path_make_the_listing_unusable() {
    let answer = ANSWER.replace("My%20Files/%C3%BC%20100%25.txt", "My%20%46iles");
    assert!(read_multistatus(&answer, &base()).is_err());
}

#[test]
fn a_list_of_tags_and_a_value_in_pieces_are_refused() {
    for text in ["\"a\", \"b\"", "\"a\" \"b\"", "W/\"a\", W/\"b\"", "a\"b"] {
        assert_eq!(read_etag(text), None, "{text}");
    }
    for (whole, pieces) in [("<oc:fileid>8</oc:fileid>", "<oc:fileid>8<!-- -->9</oc:fileid>"), ("<d:getcontentlength>3</d:getcontentlength>", "<d:getcontentlength>3<!-- -->0</d:getcontentlength>"), ("&quot;e2&quot;", "&quot;e2<!-- -->3&quot;")] {
        assert!(ANSWER.contains(whole));
        assert!(read_multistatus(&ANSWER.replacen(whole, pieces, 1), &base()).is_err(), "{pieces}");
    }
}
