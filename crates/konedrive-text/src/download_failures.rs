//! Why a file could not be downloaded: the sentence of every `DownloadFailure`, the detail of
//! the activity log's `failed` event and the reason of `Transfers.DownloadEnded`. The same for
//! every client. Each sentence stands alone, after the client's own "could not be downloaded".
//!
//! The place of a sentence: `{detail}`, the system's message of a `local-error`.

use konedrive_dbus::DownloadFailure;

use crate::fill;

/// The sentence of a failure, as the daemon sends it: the words of its key, its message
/// filled in; a string no failure spells — what an older version stored — as it came.
pub fn text(code: &str) -> String {
    let failure = DownloadFailure::parse(code);
    let sentence = match &failure {
        DownloadFailure::NoDiskSpace => "This computer's disk is full.",
        DownloadFailure::Network => "OneDrive could not be reached.",
        DownloadFailure::Io => "Reading it from OneDrive or writing it on this computer failed.",
        DownloadFailure::SignedOut => "The account is signed out.",
        DownloadFailure::Throttled => "OneDrive asked this device to wait.",
        DownloadFailure::ChangedInOneDrive => "It changed in OneDrive, or was removed there, while it was downloaded.",
        DownloadFailure::PlaceHeld => "Something KOneDrive does not know of is in its place in the folder.",
        DownloadFailure::Stopped => "The download was stopped.",
        DownloadFailure::LocalError(None) => "It could not be written on this computer.",
        DownloadFailure::LocalError(Some(_)) => "It could not be written on this computer: {detail}.",
        DownloadFailure::Other(stored) => return stored.clone(),
    };
    fill(sentence, &[("detail", failure.detail().unwrap_or_default())])
}

#[cfg(test)]
mod tests;
