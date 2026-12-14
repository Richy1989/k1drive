//! Why a download did not land: [`DownloadFailure`], the detail of `ActivityLog`'s `failed`
//! event and the reason of `Transfers.DownloadEnded`.
//!
//! The daemon decides it from how the download ended (`konedrived`'s
//! `mount::item_downloader::decide_download_failure`) and sends it as its **code**: a key, and
//! for [`DownloadFailure::LocalError`] the system's message behind it, `local-error: <message>`.
//! A client decides by the variant and shows the words `konedrive-text` has for it; it never
//! compares a sentence. A string this build does not know — the sentence an older version
//! stored — is kept as it is ([`DownloadFailure::Other`]).

use std::fmt;

/// Why a download did not land.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DownloadFailure {
    /// This computer's disk, or the user's quota on it, is full.
    NoDiskSpace,
    /// OneDrive could not be reached: its fetches kept failing.
    Network,
    /// Reading it from OneDrive or writing it on this computer failed, and the daemon does not
    /// tell which (`EIO`): a stream that kept breaking off, an answer that could not be used, a
    /// content that did not match its hash, or a write or a sync of the disk. The daemon's
    /// journal tells which.
    Io,
    /// The account is signed out.
    SignedOut,
    /// OneDrive asked the account to wait.
    Throttled,
    /// The file changed in OneDrive, or went from there, while it was downloaded.
    ChangedInOneDrive,
    /// Something the folder's records do not know of is at the file's name on disk.
    PlaceHeld,
    /// The download was stopped before its end: a pause, a stop of the sync, a pin taken off.
    Stopped,
    /// The file could not be written on this computer: the system's message, when there is one.
    LocalError(Option<String>),
    /// A string no variant spells: kept and shown as it is.
    Other(String),
}

/// How [`DownloadFailure::LocalError`] is spelled, before its message.
const LOCAL_ERROR: &str = "local-error";

impl DownloadFailure {
    /// Every variant but [`DownloadFailure::Other`], [`DownloadFailure::LocalError`] without
    /// a message.
    pub const ALL: [DownloadFailure; 9] = [
        Self::NoDiskSpace,
        Self::Network,
        Self::Io,
        Self::SignedOut,
        Self::Throttled,
        Self::ChangedInOneDrive,
        Self::PlaceHeld,
        Self::Stopped,
        Self::LocalError(None),
    ];

    /// The code without its message: what a client's words are keyed by. Of
    /// [`DownloadFailure::Other`], the string as it came.
    pub fn key(&self) -> &str {
        match self {
            Self::NoDiskSpace => "no-disk-space",
            Self::Network => "network",
            Self::Io => "io-error",
            Self::SignedOut => "signed-out",
            Self::Throttled => "throttled",
            Self::ChangedInOneDrive => "changed-in-onedrive",
            Self::PlaceHeld => "place-held",
            Self::Stopped => "stopped",
            Self::LocalError(_) => LOCAL_ERROR,
            Self::Other(stored) => stored,
        }
    }

    /// The message behind the key: the system's, of [`DownloadFailure::LocalError`].
    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::LocalError(message) => message.as_deref(),
            _ => None,
        }
    }

    /// The failure `code` spells; a string this build does not know is
    /// [`DownloadFailure::Other`]. Writing it back ([`fmt::Display`]) gives the same string.
    pub fn parse(code: &str) -> Self {
        if let Some(known) = Self::ALL.iter().find(|failure| failure.key() == code) {
            return known.clone();
        }
        match code.strip_prefix(LOCAL_ERROR).and_then(|rest| rest.strip_prefix(": ")) {
            Some(message) if !message.is_empty() => Self::LocalError(Some(message.to_owned())),
            _ => Self::Other(code.to_owned()),
        }
    }
}

/// The code as it is sent: the key, and `: <message>` behind it when there is one.
impl fmt::Display for DownloadFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.detail() {
            Some(message) => write!(f, "{}: {message}", self.key()),
            None => f.write_str(self.key()),
        }
    }
}

#[cfg(test)]
mod tests;
