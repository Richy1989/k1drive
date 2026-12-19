//! What the `sync` commands share: a path made absolute, a refusal explained in terms of the
//! user's own file, and the check that a folder a command touched does not need attention.

use anyhow::{anyhow, bail, Context as _};
use k1drive_dbus::accounts::FolderProxies;
use k1drive_dbus::RefusalValues;
use k1drivectl::text::folder::needs_attention_text;
use k1drivectl::text::formats::{no_such_path_text, NOT_UTF8_PATH};
use k1drivectl::text::refusals::{explain_sync_error, is_unanswered, Context, SyncAction};

use crate::daemon::{Chosen, Daemon, Folders};

/// Passes a folder call's result through, turning a refusal into what the person running
/// this should read (`explain_sync_error`): matched by the D-Bus error name, and said in
/// terms of their own file.
pub(super) async fn explained<T>(
    chosen: &Chosen,
    proxy: &FolderProxies<'_>,
    action: SyncAction<'_>,
    result: zbus::Result<T>,
) -> anyhow::Result<T> {
    let error = match result {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    // Two refusals name the registered folder, and one depends on what it shows. If even
    // reading them fails, they simply do not; the refusal is the thing to report. A daemon
    // that did not answer the call is not asked anything more.
    let (root, source) = if is_unanswered(&error) {
        Default::default()
    } else {
        (proxy.folder.path().await.unwrap_or_default(), proxy.folder.source().await.unwrap_or_default())
    };
    let prefix = chosen.prefix();
    let context = Context { root: &root, source: &source, folders: &[], prefix: &prefix, several: false, service: chosen.account.service };
    Err(anyhow!("{}", explain_sync_error(action, &error, context)))
}

/// Passes a `Files` call's result on `paths` through, as [`explained`] does. `Files` finds
/// the account by the path, so the refusal is explained against the folder that holds the
/// path it is about — the one the refusal names, else the first given — and, for a path in
/// none, against every account's folder.
pub(super) async fn explained_paths<T>(
    daemon: &Daemon,
    action: PathAction,
    paths: &[String],
    result: zbus::Result<T>,
) -> anyhow::Result<T> {
    let error = match result {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    // A daemon that did not answer the call is not asked for its folders.
    let folders = if is_unanswered(&error) { Folders::default() } else { daemon.folders().await.unwrap_or_default() };
    let refused = RefusalValues::from_error(&error).path;
    let named = refused.clone().unwrap_or_else(|| paths.join(", "));
    // A sentence about one file is said of the one path given, or of the one refused.
    let several = refused.is_none() && paths.len() > 1;
    let about = refused.as_deref().or(paths.first().map(String::as_str)).unwrap_or_default();
    let held_by = folders.holder(about);
    let root = held_by.map(|f| f.root.clone()).unwrap_or_default();
    let source = match held_by {
        Some(folder) => folder.sync.folder.source().await.unwrap_or_default(),
        None => String::new(),
    };
    let roots = folders.roots();
    let prefix = folders.prefix(held_by);
    // The service of the account that holds the path; with none, the first account's.
    let service = held_by.or(folders.folders.first()).map(|folder| folder.service).unwrap_or_default();
    let context = Context { root: &root, source: &source, folders: &roots, prefix: &prefix, several, service };
    Err(anyhow!("{}", explain_sync_error(action.about(&named), &error, context)))
}

/// A `Files` call, for [`explained_paths`].
#[derive(Clone, Copy)]
pub(super) enum PathAction {
    Hydrate,
    Dehydrate,
    Pin,
    Unpin,
    Free,
    Open,
    Revisions,
    RestoreRevision,
}

impl PathAction {
    /// The call, about `named`: the path its refusal is about, or the paths given.
    fn about(self, named: &str) -> SyncAction<'_> {
        match self {
            PathAction::Hydrate => SyncAction::Hydrate(named),
            PathAction::Dehydrate => SyncAction::Dehydrate(named),
            PathAction::Pin => SyncAction::Pin(named),
            PathAction::Unpin => SyncAction::Unpin(named),
            PathAction::Free => SyncAction::Free(named),
            PathAction::Open => SyncAction::Open(named),
            PathAction::Revisions => SyncAction::Revisions(named),
            PathAction::RestoreRevision => SyncAction::RestoreRevision(named),
        }
    }
}

/// `Some(detail)` when the folder's state is `error` after the call just made: `LastError`
/// is the detail. Every command that changes something checks this after its own call went
/// through: any of them can run while the folder is unhealthy already (a mount a fault
/// took down, a start that failed), and that must show in the command's exit
/// status though the thing it asked for was done.
pub(super) async fn folder_trouble(proxy: &FolderProxies<'_>) -> anyhow::Result<Option<String>> {
    if proxy.folder.state().await? == "error" {
        Ok(Some(proxy.folder.last_error().await?))
    } else {
        Ok(None)
    }
}

/// Fails with the detail when [`folder_trouble`] finds one. For the commands whose own
/// success line is true anyway (a folder really was forgotten) while the folder as a whole
/// may still need attention.
pub(super) async fn fail_if_folder_unhealthy(proxy: &FolderProxies<'_>) -> anyhow::Result<()> {
    if let Some(detail) = folder_trouble(proxy).await? {
        bail!("{}", needs_attention_text(&proxy.folder.path().await.unwrap_or_default(), &detail));
    }
    Ok(())
}

/// [`fail_if_folder_unhealthy`] for every folder that holds one of `paths`.
pub(super) async fn fail_if_holders_unhealthy(folders: &Folders, paths: &[String]) -> anyhow::Result<()> {
    let mut checked: Vec<&str> = Vec::new();
    for folder in paths.iter().filter_map(|path| folders.holder(path)) {
        if checked.contains(&folder.root.as_str()) {
            continue;
        }
        checked.push(&folder.root);
        if let Some(detail) = folder_trouble(&folder.sync).await? {
            bail!("{}", needs_attention_text(&folder.root, &detail));
        }
    }
    Ok(())
}

/// `path` as the daemon takes it: absolute, and there. The directory the name is in is
/// resolved; the name itself is not, so that a symbolic link given as the last component
/// reaches the daemon as the link, which the daemon opens with `O_NOFOLLOW`.
pub(super) fn absolute_str(path: &str) -> anyhow::Result<String> {
    let given = std::path::Path::new(path);
    std::fs::symlink_metadata(given).with_context(|| no_such_path_text(path))?;
    let absolute = match (given.parent(), given.file_name()) {
        (Some(parent), Some(name)) => {
            let parent = if parent.as_os_str().is_empty() { std::path::Path::new(".") } else { parent };
            std::fs::canonicalize(parent).with_context(|| no_such_path_text(path))?.join(name)
        }
        // `/`, `.`, `..` and the like: no last name to keep.
        _ => std::fs::canonicalize(given).with_context(|| no_such_path_text(path))?,
    };
    absolute.to_str().map(str::to_owned).context(NOT_UTF8_PATH)
}

/// `path` as `sync register` hands it to the daemon: absolute, and nothing looked at of the
/// folder itself, since whether it can be the account's folder, there at all included, is
/// the daemon's to say (`docs/design/accounts.md` §7.1). The directory the name is in is
/// resolved when it is there, as [`absolute_str`] resolves it: a symbolic link given as the
/// last component reaches the daemon as the link, which it refuses as a folder; resolved
/// here, `sync register <link>` would register the link's target instead. With no such
/// directory, the path is made absolute against the working directory by its letters.
pub(super) fn folder_path_str(path: &str) -> anyhow::Result<String> {
    let given = std::path::Path::new(path);
    let resolved = match (given.parent(), given.file_name()) {
        (Some(parent), Some(name)) => {
            let parent = if parent.as_os_str().is_empty() { std::path::Path::new(".") } else { parent };
            std::fs::canonicalize(parent).ok().map(|parent| parent.join(name))
        }
        // `/`, `.`, `..` and the like: no last name to keep.
        _ => std::fs::canonicalize(given).ok(),
    };
    let absolute = match resolved {
        Some(resolved) => resolved,
        None => std::path::absolute(given).with_context(|| no_such_path_text(path))?,
    };
    absolute.to_str().map(str::to_owned).context(NOT_UTF8_PATH)
}
