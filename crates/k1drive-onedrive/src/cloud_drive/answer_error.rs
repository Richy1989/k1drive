//! Graph's answers as the cloud's errors: what a failed read ([`read_error`]) and a failed
//! write ([`write_error`]) leave the daemon to do (`docs/design/cloud-services.md` §3.4).
//!
//! **State owned:** none: pure functions.
//!
//! **Answers for:** which answer says nothing of whether a request reached OneDrive
//! (`CloudError::Transient`: no answer, one that cannot be read, a `408`, a `5xx`; for a
//! read also a `429` or `503` that kept coming, and a token Graph rejects again after a
//! renewal, which passes and says nothing of the item) and which says for certain that it
//! changed nothing (`CloudError::Failed`: any other `4xx`; for a write also a `401`; for a
//! read a link or an answer that cannot be followed, which asked again fails the same).
//!
//! **Tested without the rest**, a table each:
// test: a_failed_read_is_the_cloud_error_of_its_answer
// test: a_failed_write_is_the_cloud_error_of_its_answer

use k1drive_cloud::CloudError;

use crate::drive::{Detail, DriveError, WriteError};

/// What a read that failed with `error` leaves.
pub(crate) fn read_error(error: DriveError) -> CloudError {
    match error {
        DriveError::SignedOut => CloudError::SignedOut,
        DriveError::NotFound => CloudError::NotFound,
        DriveError::ResyncRequired | DriveError::ResyncUpload => CloudError::ChangeFeedExpired,
        DriveError::UrlExpired => CloudError::Transient(error.to_string()),
        DriveError::Transient(detail) => CloudError::Transient(detail.message),
        DriveError::PartNotRead(why) => CloudError::UploadPartNotRead(why),
        DriveError::Failed(detail) => match detail.status.map(|status| status.code()) {
            Some(401 | 408 | 429) => CloudError::Transient(detail.message),
            Some(code) if (500..600).contains(&code) => CloudError::Transient(detail.message),
            _ => CloudError::Failed(detail.message),
        },
    }
}

/// What a write that failed with `error` leaves.
pub(crate) fn write_error(error: WriteError) -> CloudError {
    match error {
        WriteError::Changed => CloudError::ItemChanged,
        WriteError::NameExists => CloudError::NameTaken,
        WriteError::NotFound => CloudError::NotFound,
        WriteError::SessionGone => CloudError::UploadSessionEnded,
        WriteError::QuotaExceeded => CloudError::NoSpace,
        WriteError::Throttled { retry_after } => CloudError::Throttled { retry_after },
        WriteError::Locked => CloudError::Locked,
        WriteError::Forbidden => CloudError::Forbidden,
        WriteError::TooLarge => CloudError::TooLarge,
        WriteError::Refused(detail) => CloudError::Refused(detail.message),
        WriteError::SignedOut => CloudError::SignedOut,
        WriteError::PartNotRead(why) => CloudError::UploadPartNotRead(why),
        WriteError::Transient(detail) | WriteError::Failed(detail) => answered_write(detail),
    }
}

/// A write's answer of no case of its own: certain when Graph answered a `4xx` other than a
/// `408`, lost otherwise.
fn answered_write(detail: Detail) -> CloudError {
    match detail.status {
        Some(status) if status.is_client_error() && status.code() != 408 => CloudError::Failed(detail.message),
        _ => CloudError::Transient(detail.message),
    }
}

#[cfg(test)]
mod tests;
