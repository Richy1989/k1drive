use std::collections::BTreeSet;

use konedrive_cloud::CloudService;
use konedrive_dbus::DownloadFailure;

use super::text;

/// Every failure has words of its own: a whole sentence, with nothing left unfilled.
#[test]
fn every_failure_has_a_sentence_of_its_own() {
    for service in CloudService::ALL {
        let sentences: Vec<String> = DownloadFailure::ALL.iter().map(|failure| text(&failure.to_string(), service)).collect();
        for sentence in &sentences {
            assert!(sentence.starts_with(char::is_uppercase) && sentence.ends_with('.'), "{sentence}");
            assert!(!sentence.contains(['{', '}']), "{sentence}");
        }
        assert_eq!(sentences.iter().collect::<BTreeSet<_>>().len(), sentences.len(), "two failures share a sentence");
    }
    assert_eq!(text("network", CloudService::GoogleDrive), "Google Drive could not be reached.");
}

#[test]
fn a_local_error_says_the_systems_message() {
    assert_eq!(
        text("local-error: Read-only file system (os error 30)", CloudService::OneDrive),
        "It could not be written on this computer: Read-only file system (os error 30)."
    );
}

/// An event an older version stored carries a sentence, not a code: it is shown as it is.
#[test]
fn a_string_no_failure_spells_is_shown_as_it_came() {
    assert_eq!(text("not enough disk space", CloudService::OneDrive), "not enough disk space");
    assert_eq!(text("no-disk-space", CloudService::OneDrive), "This computer's disk is full.");
}
