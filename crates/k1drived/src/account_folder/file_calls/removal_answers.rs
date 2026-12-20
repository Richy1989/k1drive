//! The person's answer for what was removed here in a folder shared with the account
//! (`docs/design/shared-folders.md` §3.11): `UploadQueue.DeleteRemoved` and `RestoreRemoved`.

use std::path::Path;

use super::FileCalls;
use crate::account_folder::SyncError;
use crate::mount::RemovalsAnswer;

impl FileCalls {
    /// What was removed here in the shared folder at `path`, the full path of its own directory,
    /// and waits for an answer now is removed in its owner's drive too; how many items. Refused
    /// `InvalidArgs` for a path that is no folder shared with the account.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn delete_removed(&self, path: &Path) -> Result<u32, SyncError> {
        self.answer_removals(path, RemovalsAnswer::Delete).await
    }

    /// As [`delete_removed`](Self::delete_removed): the items are shown here again.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn restore_removed(&self, path: &Path) -> Result<u32, SyncError> {
        self.answer_removals(path, RemovalsAnswer::Restore).await
    }

    /// The plan, which the answer wakes, sends the removals or shows the items again.
    async fn answer_removals(&self, path: &Path, answer: RemovalsAnswer) -> Result<u32, SyncError> {
        Ok(self.require_mount()?.files_interface().answer_removals(path, answer).await?)
    }
}
