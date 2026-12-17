use super::*;

#[test]
fn every_failure_is_read_back_from_what_it_writes() {
    let mut failures = DownloadFailure::ALL.to_vec();
    failures.push(DownloadFailure::LocalError(Some("Permission denied (os error 13)".to_owned())));
    for failure in failures {
        assert_eq!(DownloadFailure::parse(&failure.to_string()), failure, "{failure}");
    }
}

#[test]
fn a_local_error_carries_the_systems_message_behind_its_key() {
    let failure = DownloadFailure::parse("local-error: Read-only file system (os error 30)");
    assert_eq!(failure, DownloadFailure::LocalError(Some("Read-only file system (os error 30)".to_owned())));
    assert_eq!((failure.key(), failure.detail()), ("local-error", Some("Read-only file system (os error 30)")));
}

/// What an older version stored, a sentence, is no code: it is kept and written back as it is.
#[test]
fn a_string_no_failure_spells_is_kept_as_it_came() {
    for stored in ["not enough disk space", "it could not be downloaded", "local-error:", "no-disk-space: more"] {
        let failure = DownloadFailure::parse(stored);
        assert_eq!(failure, DownloadFailure::Other(stored.to_owned()));
        assert_eq!(failure.to_string(), stored);
    }
}
