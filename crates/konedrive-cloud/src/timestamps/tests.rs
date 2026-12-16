use super::*;

#[test]
fn utc_timestamps_are_unix_seconds() {
    assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(parse_rfc3339("2024-05-01T10:00:00Z"), Some(1_714_557_600));
    assert_eq!(parse_rfc3339("2024-05-01T10:00:00.123Z"), Some(1_714_557_600), "fractions are dropped");
    assert_eq!(parse_rfc3339("2000-02-29T23:59:59Z"), Some(951_868_799));
    assert_eq!(parse_rfc3339("1969-12-31T23:59:59Z"), Some(-1));
}

#[test]
fn unix_seconds_format_back_to_utc_timestamps() {
    for (seconds, text) in [
        (0, "1970-01-01T00:00:00Z"),
        (1_714_557_600, "2024-05-01T10:00:00Z"),
        (951_868_799, "2000-02-29T23:59:59Z"),
        (-1, "1969-12-31T23:59:59Z"),
    ] {
        assert_eq!(format_rfc3339(seconds), text);
        assert_eq!(parse_rfc3339(text), Some(seconds));
    }
}

#[test]
fn anything_else_is_not_a_utc_timestamp() {
    for bad in ["", "2024-05-01", "2024-05-01T10:00:00", "2024-13-01T00:00:00Z", "2024-05-01T25:00:00Z", "x-05-01T10:00:00Z"] {
        assert_eq!(parse_rfc3339(bad), None, "{bad:?}");
    }
}

#[test]
fn retry_after_reads_seconds_and_http_dates() {
    let now = UNIX_EPOCH + Duration::from_secs(784_111_777); // Sun, 06 Nov 1994 08:49:37 GMT
    let wait = |value: &str| read_retry_after(value, now);
    assert_eq!(wait("120"), Some(Duration::from_secs(120)));
    assert_eq!(wait("Sun, 06 Nov 1994 08:50:07 GMT"), Some(Duration::from_secs(30)));
    assert_eq!(wait("Sunday, 06-Nov-94 08:50:07 GMT"), Some(Duration::from_secs(30)), "RFC 850");
    assert_eq!(wait("Sun Nov  6 08:50:07 1994"), Some(Duration::from_secs(30)), "asctime");
    assert_eq!(wait("Sun, 06 Nov 1994 08:00:00 GMT"), Some(Duration::ZERO), "already past");
    assert_eq!(wait("999999"), Some(MAX_RETRY_AFTER), "bounded");
    assert_eq!(wait("soon"), None);
}
