//! How a transfer ended: [`TransferOutcome`], the `outcome` of `Transfers.DownloadEnded` and
//! `Transfers.UploadEnded`.
//!
//! The daemon decides it as the transfer leaves `Transfers.Downloads` or `Transfers.Uploads`
//! (`konedrived`'s `mount::item_downloader::decide_download_outcome` and
//! `sync_plan_task::step_settlement::decide_upload_outcome`); a client shows it and
//! works nothing out of its own.

/// How a transfer ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransferOutcome {
    /// The file landed on this computer, or its content is in OneDrive.
    Done,
    /// It does not go on until the user acts: a program's download failed, OneDrive refused
    /// the upload for good, OneDrive or the disk is full.
    Failed,
    /// It failed for a cause that passes by itself, and the daemon tries it again: the
    /// network, a file locked or changed while it was sent, OneDrive's wait.
    Retry,
    /// It was stopped before its end, and no failure: a pause, a stop or a sign-out, a pin
    /// taken off, the file changed or removed meanwhile. What follows is the sync plan's.
    Stopped,
}

impl TransferOutcome {
    /// Every outcome.
    pub const ALL: [TransferOutcome; 4] = [Self::Done, Self::Failed, Self::Retry, Self::Stopped];

    /// The outcome as the signals spell it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Retry => "retry",
            Self::Stopped => "stopped",
        }
    }

    /// The outcome `outcome` spells; `None` for a spelling this build does not know.
    pub fn parse(outcome: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|known| known.as_str() == outcome)
    }
}

#[cfg(test)]
mod tests;
