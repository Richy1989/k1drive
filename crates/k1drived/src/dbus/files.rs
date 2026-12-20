use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use zbus::interface;
use zbus::Variant;

use k1drive_dbus::rows::FileRevision;
use k1drive_dbus::{Refusal, RefusalValues};

use crate::dbus::fault::Fault;
use crate::daemon::manager::{AccountManager, Outside};

/// `OutsideRoot` of a path in no account's folder, with the path among its values: of a
/// call on several paths, the one refused.
pub(crate) fn outside(path: &str) -> Fault {
    let values = RefusalValues { path: Some(path.to_owned()), why: None };
    Fault::Refused(Refusal::OutsideRoot, format!("{path} is in no account's folder"), values)
}

impl From<Outside> for Fault {
    fn from(Outside(path): Outside) -> Self {
        outside(&path)
    }
}

/// `io.github.kartas39.K1Drive.Files` (`dbus/io.github.kartas39.K1Drive.Files.xml`): the per-file calls, each
/// routed by path to the account whose folder holds it.
pub(crate) struct Files {
    pub(crate) manager: Arc<AccountManager>,
}


#[interface(name = "io.github.kartas39.K1Drive.Files")]
impl Files {
    async fn hydrate(&self, path: &str) -> Result<(), Fault> {
        let account = self.manager.route(Path::new(path)).await.ok_or_else(|| outside(path))?;
        Ok(account.sync.file_calls().hydrate_now(Path::new(path)).await?)
    }

    async fn dehydrate(&self, path: &str) -> Result<(), Fault> {
        let account = self.manager.route(Path::new(path)).await.ok_or_else(|| outside(path))?;
        Ok(account.sync.file_calls().dehydrate(Path::new(path)).await?)
    }

    async fn item_state(&self, path: &str) -> String {
        match self.manager.route(Path::new(path)).await {
            Some(account) => account.sync.file_calls().item_state(Path::new(path)).await,
            None => "not-managed".into(),
        }
    }

    /// "Always keep on this device" for each path; how many files were queued for
    /// download, over every account.
    #[zbus(out_args("queued"))]
    async fn pin(&self, paths: Vec<String>) -> Result<u32, Fault> {
        let groups = self.manager.route_all(&paths).await?;
        for (account, paths) in &groups {
            account.sync.file_calls().check_pinnable(paths).await?;
        }
        let mut queued = 0;
        for (account, paths) in groups {
            queued += account.sync.file_calls().pin(&paths).await?;
        }
        Ok(queued)
    }

    /// Unchecking "Always keep on this device": no pin holds for each path any more, and
    /// its files stay; how many paths a mark changed for. Every account's paths are
    /// checked first.
    #[zbus(out_args("unpinned"))]
    async fn unpin(&self, paths: Vec<String>) -> Result<u32, Fault> {
        let groups = self.manager.route_all(&paths).await?;
        for (account, paths) in &groups {
            account.sync.file_calls().check_pinnable(paths).await?;
        }
        let mut unpinned = 0;
        for (account, paths) in groups {
            unpinned += account.sync.file_calls().unpin(&paths).await?;
        }
        Ok(unpinned)
    }

    /// What the space below the directory at `path` is made of, for the window's Space page:
    /// `(cloud_bytes, device_bytes, cloud_files, device_files)` of the directory, and its
    /// entries, each after the one it is in (`dbus/io.github.kartas39.K1Drive.Files.xml`).
    #[zbus(out_args("usage", "entries"))]
    async fn space_breakdown(&self, path: &str, levels: u32, smallest_share: f64) -> Result<(SpaceUsageRow, Vec<SpaceEntryRow>), Fault> {
        let account = self.manager.route(Path::new(path)).await.ok_or_else(|| outside(path))?;
        let breakdown = account.sync.file_calls().break_down_space(Path::new(path), levels, smallest_share).await?;
        Ok((usage_row(breakdown.usage), breakdown.entries.into_iter().map(entry_row).collect()))
    }

    /// "Free up space" for each path, which no pin holds for afterwards. Every account's
    /// paths are checked first.
    #[zbus(out_args("files", "bytes", "skipped_pinned"))]
    async fn free_up(&self, paths: Vec<String>) -> Result<(u32, u64, u32), Fault> {
        let groups = self.manager.route_all(&paths).await?;
        for (account, paths) in &groups {
            account.sync.file_calls().check_free_up(paths).await?;
        }
        let mut total = (0, 0, 0);
        for (account, paths) in groups {
            let freed = account.sync.file_calls().free_up(&paths).await?;
            total.0 += freed.files;
            total.1 += freed.bytes;
            total.2 += freed.pinned;
        }
        Ok(total)
    }

    /// What the context menu may offer for the selection `paths`, under the keys of
    /// `dbus/io.github.kartas39.K1Drive.Files.xml`. Never refused for a path it does not take: such a
    /// path is not among `paths` in the answer. Changes nothing and opens no file.
    #[zbus(out_args("menu"))]
    async fn menu(&self, paths: Vec<String>) -> HashMap<&'static str, Variant<'static>> {
        let menu = self.manager.menu(&paths).await;
        HashMap::from([
            ("paths", Variant::from(menu.paths)),
            ("always-keep", Variant::from(menu.always_keep.as_str())),
            ("free-up", Variant::from(menu.free_up.as_str())),
            ("free-up-why", Variant::from(menu.free_up_why.map_or("", |why| why.as_str()))),
            ("open-online", Variant::from(menu.open_online.as_str())),
            ("open-online-path", Variant::from(menu.open_online_path)),
            ("revision-history", Variant::from(menu.revision_history.as_str())),
            ("service", Variant::from(menu.service.map_or("", |service| service.as_str()))),
        ])
    }

    /// The address of the page the cloud's web interface has for the file or folder at
    /// `path`; of the drive's root for an account's folder itself. Asks the cloud, and
    /// changes nothing.
    #[zbus(out_args("url"))]
    async fn web_url(&self, path: &str) -> Result<String, Fault> {
        if let Some(account) = self.manager.folder_itself(Path::new(path)).await {
            return Ok(account.sync.file_calls().root_web_url().await?);
        }
        let account = self.manager.route(Path::new(path)).await.ok_or_else(|| outside(path))?;
        Ok(account.sync.file_calls().web_url(Path::new(path)).await?)
    }

    /// The revisions the cloud keeps of the file at `path`, newest first, and the file's item tag
    /// now, which `RestoreRevision` names. Asks the cloud, and changes nothing.
    #[zbus(out_args("etag", "revisions"))]
    async fn revisions(&self, path: &str) -> Result<(String, Vec<FileRevision>), Fault> {
        let account = self.manager.route(Path::new(path)).await.ok_or_else(|| outside(path))?;
        let (etag, revisions) = account.sync.file_calls().list_revisions(Path::new(path)).await?;
        Ok((etag, revisions.into_iter().map(revision_row).collect()))
    }

    /// Makes revision `revision_id` the current content of the file at `path` in the cloud,
    /// while the file there is still what `etag` says.
    async fn restore_revision(&self, path: &str, etag: &str, revision_id: &str) -> Result<(), Fault> {
        let account = self.manager.route(Path::new(path)).await.ok_or_else(|| outside(path))?;
        Ok(account.sync.file_calls().restore_revision(Path::new(path), etag, revision_id).await?)
    }
}

/// A revision as the bus carries it: a time the cloud did not say is 0, a name empty, a size -1.
/// A `SpaceUsage` of `Files.SpaceBreakdown`: `(tttt)`.
type SpaceUsageRow = (u64, u64, u64, u64);

/// A `SpaceEntry` of `Files.SpaceBreakdown`: `(usst(tttt))`.
type SpaceEntryRow = (u32, String, &'static str, u64, SpaceUsageRow);

fn usage_row(usage: k1drive_tree::SpaceUsage) -> SpaceUsageRow {
    (usage.cloud_bytes, usage.device_bytes, usage.cloud_files, usage.device_files)
}

/// The row of `entry`, its parent counted from 1 and 0 for the directory asked.
fn entry_row(entry: k1drive_tree::SpaceEntry) -> SpaceEntryRow {
    use k1drive_dbus::rows::{SPACE_DIRECTORY, SPACE_FILE, SPACE_SMALLER_ITEMS};
    use k1drive_tree::SpaceEntryKind;
    let parent = entry.parent.map_or(0, |at| u32::try_from(at + 1).unwrap_or(u32::MAX));
    let (kind, items) = match entry.kind {
        SpaceEntryKind::File => (SPACE_FILE, 0),
        SpaceEntryKind::Directory => (SPACE_DIRECTORY, 0),
        SpaceEntryKind::SmallerItems { items } => (SPACE_SMALLER_ITEMS, items),
    };
    (parent, entry.name, kind, items, usage_row(entry.usage))
}

fn revision_row(revision: k1drive_cloud::FileRevision) -> FileRevision {
    FileRevision {
        id: revision.id.as_str().to_owned(),
        modified_at: revision.modified_at.unwrap_or(0),
        modified_by: revision.modified_by.unwrap_or_default(),
        size: revision.size.and_then(|size| i64::try_from(size).ok()).unwrap_or(-1),
    }
}
