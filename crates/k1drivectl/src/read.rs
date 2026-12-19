//! What the commands read of the daemon into the types `text/` prints.

use k1drive_dbus::accounts::{AccountProxy, FolderProxies};
use k1drive_dbus::Refusal;
use k1drive_text::CloudService;
use k1drivectl::text::accounts::AccountRow;
use k1drivectl::text::status::{AccountStatus, FolderStatus, LocalScan};
use k1drivectl::text::transfers::{QueueTotals, TransferSummary};
use zbus::zvariant::OwnedObjectPath;

use crate::daemon::Daemon;

/// What a read of a property gave, or `None` when the daemon has no such property: a daemon
/// of an older build, not restarted, must not make a command of this build fail. Every other
/// failure is the read's.
async fn served<T>(read: impl std::future::Future<Output = zbus::Result<T>>) -> zbus::Result<Option<T>> {
    match read.await {
        Ok(value) => Ok(Some(value)),
        Err(error) if k1drive_dbus::is_unknown_property(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// [`served`], for a value whose line is printed only when it says something: nothing when
/// the daemon has no such property.
async fn said<T: Default>(read: impl std::future::Future<Output = zbus::Result<T>>) -> zbus::Result<T> {
    Ok(served(read).await?.unwrap_or_default())
}

/// [`served`], for two values of one line.
async fn both<A, B>(
    first: impl std::future::Future<Output = zbus::Result<A>>,
    second: impl std::future::Future<Output = zbus::Result<B>>,
) -> zbus::Result<Option<(A, B)>> {
    Ok(served(first).await?.zip(served(second).await?))
}

/// [`served`], for what `Folder` says of the account as a whole: `None` also while the
/// account's `Folder` is not on the bus (an account being added has its `Account` there
/// first), so that the account is printed without its `Overall:` line.
async fn decided<T>(read: impl std::future::Future<Output = zbus::Result<T>>) -> zbus::Result<Option<T>> {
    match served(read).await {
        Err(error) if Refusal::says_gone(&error) => Ok(None),
        other => other,
    }
}

/// The service of `account`: OneDrive from a daemon that has no `Service`, or says one this
/// build does not know.
pub(crate) async fn service_of(account: &AccountProxy<'_>) -> zbus::Result<CloudService> {
    Ok(said(account.service()).await.map(|word| CloudService::from_word(&word).unwrap_or_default())?)
}

/// How many changes an account that waits to switch to read-only has still to send
/// (`Account.ReadOnlyWanted`, `Account.UnsentBeforeReadOnly`); `None` with no such wish.
pub(crate) async fn read_only_wish(account: &AccountProxy<'_>) -> zbus::Result<Option<u64>> {
    if !said(account.read_only_wanted()).await? {
        return Ok(None);
    }
    Ok(Some(said(account.unsent_before_read_only()).await?))
}

/// The account at `path`, as `status` shows it.
pub(crate) async fn account_status(daemon: &Daemon, path: &OwnedObjectPath) -> zbus::Result<AccountStatus> {
    let account = daemon.account(path).await?;
    let FolderProxies { folder, transfers, .. } = daemon.sync(path).await?;
    Ok(AccountStatus {
        service: service_of(&account).await?,
        label: served(account.label()).await?,
        state: served(account.state()).await?,
        mode: served(account.mode()).await?,
        display_name: served(account.display_name()).await?,
        email: said(account.email()).await?,
        quota: both(account.quota_used(), account.quota_total()).await?,
        last_error: said(account.last_error()).await?,
        read_only_wish: read_only_wish(&account).await?,
        overall: decided(folder.overall()).await?,
        trouble: decided(folder.trouble()).await?.unwrap_or_default(),
        retry_after: decided(transfers.retry_after()).await?.unwrap_or_default(),
        registration: both(account.client_id(), account.tenant()).await?,
    })
}

/// The account at `path`, as `account list` shows it.
pub(crate) async fn account_row(daemon: &Daemon, path: &OwnedObjectPath) -> zbus::Result<AccountRow> {
    let (account, sync) = (daemon.account(path).await?, daemon.sync(path).await?);
    Ok(AccountRow {
        service: service_of(&account).await?,
        id: account.id().await?,
        label: account.label().await?,
        email: account.email().await?,
        state: account.state().await?,
        mode: account.mode().await?,
        client_id: served(account.client_id()).await?,
        folder: sync.folder.path().await?,
        root_state: sync.folder.state().await?,
    })
}

/// The folder of the account at `path`, as `sync status` shows it.
pub(crate) async fn folder_status(daemon: &Daemon, path: &OwnedObjectPath) -> zbus::Result<FolderStatus> {
    let FolderProxies { folder, transfers, queue, conflicts, scan, .. } = daemon.sync(path).await?;
    let account = daemon.account(path).await?;
    let scan = match served(scan.state()).await? {
        None => None,
        Some(state) => Some(LocalScan {
            state,
            reason: said(scan.reason()).await?,
            started: said(scan.started()).await?,
            finished: said(scan.finished()).await?,
            took: said(scan.took()).await?,
        }),
    };
    Ok(FolderStatus {
        service: service_of(&account).await?,
        path: said(folder.path()).await?,
        state: served(folder.state()).await?,
        last_error: said(folder.last_error()).await?,
        overall: served(folder.overall()).await?,
        trouble: said(folder.trouble()).await?,
        retry_after: said(transfers.retry_after()).await?,
        source: said(folder.source()).await?,
        items: both(folder.items_listed(), folder.items_placed()).await?,
        skipped: said(folder.skipped_count()).await?,
        last_checked: served(folder.last_checked()).await?,
        live_changes: said(folder.live_changes()).await?,
        mode: served(account.mode()).await?,
        writable: served(folder.writable()).await?,
        download_left: both(transfers.download_left_count(), transfers.download_left_bytes()).await?,
        scan,
        pending: both(queue.pending_count(), queue.pending_bytes()).await?,
        blocked: said(queue.blocked_count()).await?,
        removals_to_confirm: said(queue.removals_to_confirm()).await?,
        quota_full: said(queue.quota_full()).await?,
        quota_waiting: said(queue.quota_waiting_count()).await?,
        quota_waiting_bytes: said(queue.quota_waiting_bytes()).await?,
        too_big: said(queue.too_big_count()).await?,
        paused: said(folder.paused()).await?,
        paused_until: said(folder.paused_until()).await?,
        held_back: said(folder.held_back()).await?,
        retry_after_refusal: said(transfers.retry_after_refusal()).await?,
        local_bytes: served(folder.local_bytes()).await?,
        pinned: both(folder.pinned_count(), folder.pinned_bytes()).await?,
        conflicts: said(conflicts.count()).await?,
    })
}

/// What `sync transfers` and `sync upload-queue` say first, from `Transfers`.
pub(crate) async fn transfer_summary(proxy: &FolderProxies<'_>) -> zbus::Result<TransferSummary> {
    let transfers = &proxy.transfers;
    Ok(TransferSummary {
        active_downloads: transfers.active_downloads().await?,
        download_speed: transfers.download_speed().await?,
        downloads: QueueTotals {
            left_count: transfers.download_left_count().await?,
            left_bytes: transfers.download_left_bytes().await?,
            done_bytes: transfers.download_done_bytes().await?,
            time_left: transfers.download_time_left().await?,
        },
        thumbnail_downloads: transfers.thumbnail_downloads().await?,
        active_uploads: transfers.active_uploads().await?,
        upload_speed: transfers.upload_speed().await?,
        uploads: QueueTotals {
            left_count: transfers.upload_left_count().await?,
            left_bytes: transfers.upload_left_bytes().await?,
            done_bytes: transfers.upload_done_bytes().await?,
            time_left: transfers.upload_time_left().await?,
        },
        pool_in_use: transfers.pool_in_use().await?,
        pool_size: transfers.pool_size().await?,
        large_files: transfers.large_files().await?,
        large_streams: transfers.large_streams().await?,
        large_stream_limit: transfers.large_stream_limit().await?,
        retry_after: transfers.retry_after().await?,
    })
}
