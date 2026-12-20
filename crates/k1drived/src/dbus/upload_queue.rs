use std::path::Path;

use k1drive_dbus::rows;
use zbus::interface;

use crate::dbus::fault::Result;
use crate::dbus::properties::*;
use crate::dbus::UploadQueue;

fn kept_back(kept: crate::account_folder::unsynced_items::KeptBack) -> rows::KeptBack {
    rows::KeptBack { path: kept.path, reason: kept.reason }
}

#[interface(name = "io.github.kartas39.K1Drive.UploadQueue")]
impl UploadQueue {
    /// The changes waiting to be uploaded, oldest first, at most `limit` (0 for all).
    async fn changes(&self, limit: u32) -> Result<Vec<rows::Change>> {
        let changes = self.service.unsynced_items().upload_queue(limit).await?;
        Ok(changes
            .into_iter()
            .map(|c| rows::Change { seq: c.seq, kind: c.kind, path: c.path, state: c.state, sent: c.sent, total: c.total, reason: c.reason, next_try: c.next_try })
            .collect())
    }

    /// How many changes made here are unsent, in any state of the folder (`UnsyncedItems::count_unsent`).
    async fn unsent_count(&self) -> Result<u64> {
        Ok(self.service.unsynced_items().count_unsent().await?)
    }

    /// What stays on this computer and why.
    async fn not_uploaded(&self) -> Result<Vec<rows::KeptBack>> {
        Ok(self.service.unsynced_items().not_uploaded().await?.into_iter().map(kept_back).collect())
    }

    /// What is kept back, one row per reason.
    async fn not_uploaded_summary(&self) -> Result<Vec<rows::KeptBackReason>> {
        let summary = self.service.unsynced_items().not_uploaded_summary().await?;
        Ok(summary.into_iter().map(|(group, reason, count, bytes)| rows::KeptBackReason { group, reason, count, bytes }).collect())
    }

    /// The files kept back for one reason, at most `limit` (0 for all), and how many there are.
    #[zbus(out_args("items", "total"))]
    async fn not_uploaded_files(&self, reason: String, limit: u32) -> Result<(Vec<rows::KeptBack>, u32)> {
        let (items, total) = self.service.unsynced_items().not_uploaded_files(reason, limit).await?;
        Ok((items.into_iter().map(kept_back).collect(), total))
    }

    /// What was removed here in the shared folder at `path` and waits for an answer is removed
    /// in its owner's drive too; how many items.
    #[zbus(out_args("count"))]
    async fn delete_removed(&self, path: &str) -> Result<u32> {
        Ok(self.service.file_calls().delete_removed(Path::new(path)).await?)
    }

    /// What was removed here in the shared folder at `path` and waits for an answer is shown
    /// here again; how many items.
    #[zbus(out_args("count"))]
    async fn restore_removed(&self, path: &str) -> Result<u32> {
        Ok(self.service.file_calls().restore_removed(Path::new(path)).await?)
    }

    #[zbus(property)]
    async fn removals_to_confirm(&self) -> Vec<rows::RemovalsToConfirm> {
        REMOVALS_TO_CONFIRM.of(&self.service)
    }

    #[zbus(property)]
    async fn pending_count(&self) -> u32 {
        PENDING_COUNT.of(&self.service)
    }

    #[zbus(property)]
    async fn pending_bytes(&self) -> u64 {
        PENDING_BYTES.of(&self.service)
    }

    #[zbus(property)]
    async fn blocked_count(&self) -> u32 {
        BLOCKED_COUNT.of(&self.service)
    }

    #[zbus(property)]
    async fn quota_full(&self) -> bool {
        QUOTA_FULL.of(&self.service)
    }

    #[zbus(property)]
    async fn quota_waiting_count(&self) -> u32 {
        QUOTA_WAITING_COUNT.of(&self.service)
    }

    #[zbus(property)]
    async fn quota_waiting_bytes(&self) -> u64 {
        QUOTA_WAITING_BYTES.of(&self.service)
    }

    #[zbus(property)]
    async fn too_big_count(&self) -> u32 {
        TOO_BIG_COUNT.of(&self.service)
    }
}
