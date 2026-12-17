use super::*;

#[test]
fn versions_are_read_and_written_back() {
    for text in ["0.2.4", "0.3.99", "10.0.0"] {
        assert_eq!(BuildVersion::parse(text).unwrap().to_string(), text);
    }
    assert_eq!(BuildVersion::parse("v1.0.0").unwrap().to_string(), "1.0.0");
    for text in ["", "1.0", "1.0.0.0", "1.0.0-beta", "0.3.1-dev.7", "1.0.x", "1234567.0.0"] {
        assert_eq!(BuildVersion::parse(text), None, "{text}");
    }
}

#[test]
fn versions_are_ordered_by_their_numbers() {
    // A release, main after it, the next release.
    let order = ["0.2.4", "0.3.1", "0.3.99", "0.4.0", "0.10.0"];
    for pair in order.windows(2) {
        let (older, newer) = (BuildVersion::parse(pair[0]).unwrap(), BuildVersion::parse(pair[1]).unwrap());
        assert!(older.is_older_than(&newer) && !newer.is_older_than(&older), "{pair:?}");
    }
}
