//! Why a file could not be downloaded: the sentence of every `DownloadFailure`, the detail of
//! the activity log's `failed` event and the reason of `Transfers.DownloadEnded`. The same for
//! every client. Each sentence stands alone, after the client's own "could not be downloaded".
//!
//! The places of a sentence: `{detail}`, the system's message of a `local-error`; `{service}`,
//! the name of the account's service.

use konedrive_cloud::CloudService;
use konedrive_dbus::DownloadFailure;

use crate::fill;

/// The sentence of a failure of a file of an account of `service`, as the daemon sends it: the
/// words of its key, its message filled in; a string no failure spells — what an older version
/// stored — as it came.
pub fn text(code: &str, service: CloudService) -> String {
    let failure = DownloadFailure::parse(code);
    let sentence = match &failure {
        DownloadFailure::NoDiskSpace => "This computer's disk is full.",
        DownloadFailure::Network => "{service} could not be reached.",
        DownloadFailure::Io => "Reading it from {service} or writing it on this computer failed.",
        DownloadFailure::SignedOut => "The account is signed out.",
        DownloadFailure::Throttled => "{service} asked this device to wait.",
        DownloadFailure::ChangedInOneDrive => "It changed in {service}, or was removed there, while it was downloaded.",
        DownloadFailure::PlaceHeld => "Something KOneDrive does not know of is in its place in the folder.",
        DownloadFailure::Stopped => "The download was stopped.",
        DownloadFailure::LocalError(None) => "It could not be written on this computer.",
        DownloadFailure::LocalError(Some(_)) => "It could not be written on this computer: {detail}.",
        DownloadFailure::Other(stored) => return stored.clone(),
    };
    fill(sentence, &[("detail", failure.detail().unwrap_or_default()), ("service", service.name())])
}

#[cfg(test)]
mod tests;
