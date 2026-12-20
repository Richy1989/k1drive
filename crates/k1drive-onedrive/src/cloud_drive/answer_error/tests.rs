use std::time::Duration;

use super::*;
use crate::drive::Status;

fn answered(code: u16) -> Detail {
    Detail { message: format!("Graph returned {code}"), status: Some(Status::new(code)), code: None }
}

fn said(message: &str) -> Detail {
    Detail::from(message)
}

#[test]
fn a_failed_read_is_the_cloud_error_of_its_answer() {
    let table = [
        (DriveError::SignedOut, CloudError::SignedOut),
        (DriveError::NotFound, CloudError::NotFound),
        (DriveError::ResyncRequired, CloudError::ChangeFeedExpired),
        (DriveError::ResyncUpload, CloudError::ChangeFeedExpired),
        (DriveError::Transient(said("cannot reach Microsoft Graph")), CloudError::Transient("cannot reach Microsoft Graph".into())),
        (DriveError::Transient(answered(429)), CloudError::Transient("Graph returned 429".into())),
        (DriveError::Failed(answered(401)), CloudError::Transient("Graph returned 401".into())),
        (DriveError::Failed(answered(408)), CloudError::Transient("Graph returned 408".into())),
        (DriveError::Failed(answered(502)), CloudError::Transient("Graph returned 502".into())),
        (DriveError::Failed(answered(403)), CloudError::Failed("Graph returned 403".into())),
        (DriveError::Failed(answered(400)), CloudError::Failed("Graph returned 400".into())),
        (DriveError::Failed(said("refusing to follow a link to another host: h")), CloudError::Failed("refusing to follow a link to another host: h".into())),
    ];
    for (error, expected) in table {
        let shown = format!("{error:?}");
        assert_eq!(read_error(error), expected, "{shown}");
    }
    assert!(matches!(read_error(DriveError::UrlExpired), CloudError::Transient(_)));
}

#[test]
fn a_failed_read_of_a_shared_folder_says_its_right_and_a_feed_the_drive_has_not() {
    let not_supported = Detail::answered("not supported", Status::new(400), "notSupported");
    let table = [
        (DriveError::Failed(answered(403)), CloudError::Forbidden),
        (DriveError::Transient(answered(501)), CloudError::Unsupported),
        (DriveError::Failed(not_supported), CloudError::Unsupported),
        (DriveError::NotFound, CloudError::NotFound),
        (DriveError::Failed(answered(400)), CloudError::Failed("Graph returned 400".into())),
        (DriveError::Transient(answered(503)), CloudError::Transient("Graph returned 503".into())),
    ];
    for (error, expected) in table {
        let shown = format!("{error:?}");
        assert_eq!(folder_read_error(error), expected, "{shown}");
    }
}

#[test]
fn a_failed_write_is_the_cloud_error_of_its_answer() {
    let wait = Some(Duration::from_secs(7));
    let table = [
        (WriteError::Changed, CloudError::ItemChanged),
        (WriteError::NameExists, CloudError::NameTaken),
        (WriteError::NotFound, CloudError::NotFound),
        (WriteError::SessionGone, CloudError::UploadSessionEnded),
        (WriteError::QuotaExceeded, CloudError::NoSpace),
        (WriteError::Throttled { retry_after: wait }, CloudError::Throttled { retry_after: wait }),
        (WriteError::Locked, CloudError::Locked),
        (WriteError::Forbidden, CloudError::Forbidden),
        (WriteError::TooLarge, CloudError::TooLarge),
        (WriteError::Refused(said("bad name")), CloudError::Refused("bad name".into())),
        (WriteError::SignedOut, CloudError::SignedOut),
        (WriteError::Failed(answered(401)), CloudError::Failed("Graph returned 401".into())),
        (WriteError::Failed(answered(405)), CloudError::Failed("Graph returned 405".into())),
        (WriteError::Failed(answered(408)), CloudError::Transient("Graph returned 408".into())),
        (WriteError::Transient(answered(500)), CloudError::Transient("Graph returned 500".into())),
        (WriteError::Transient(said("cannot reach Microsoft Graph")), CloudError::Transient("cannot reach Microsoft Graph".into())),
        (WriteError::Failed(said("a link from Graph cannot be parsed")), CloudError::Transient("a link from Graph cannot be parsed".into())),
    ];
    for (error, expected) in table {
        let shown = format!("{error:?}");
        assert_eq!(write_error(error), expected, "{shown}");
    }
}
