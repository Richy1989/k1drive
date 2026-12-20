//! The order the parts of a mount over the rows are built in: the one place where a part
//! of the mount is made, each by its `new` with its final list of parameters.
//!
//! 1. a stale mount taken off the folder (`stale_mount`); `BackingDirectory::open`; the
//!    write bits of everything in it given back (`BackingDirectory::restore_write_bits`):
//!    the check at start renames entries and writes marks, and the parts make and remove
//!    what is in it (a build that fails after this takes them off again);
//!    `UploadRules::new(ignore)`; the time the mount starts at, asked of the setup's
//!    clock;
//! 2. `AccessModeSwitch::new(ReadOnly)`; `MountTakeDown::new(switch, report)`;
//!    `WriteOperationThread::start(tree_lock)`; `PlaceChanges::new` with that thread's
//!    id (`WriteOperationThread::thread_id`);
//! 3. THE CHECK AT START (`start_check::check_backing_directory_at_start`), over the
//!    writer, before anything else reads the rows: it undoes or finishes, from the
//!    record the store keeps, a change of a name the daemon died in; and only AFTER it
//!    `PlaceChanges::remove_aside_entries`: what is still set aside then goes (before
//!    it, the entry the check is to put back would be deleted);
//! 4. `ReadConnections::new(store_path)`; `ItemHandles::new`;
//!    `ItemDownloadStates::new`;
//! 5. `ItemInotifyBridge::new` (its queue; its thread starts when the mount is served),
//!    and the store's watcher of the counts below each directory given to it
//!    (`TreeStore::watch_counts_below`: a folder whose emblem may have changed is
//!    announced); `DirectoriesWithDownloads::new`;
//!    `RangeReaders` and `ItemRangeFetcher::new`;
//!    `ItemDownloadLanding::new`; `ItemDownloader::new`;
//! 6. `ItemFreeUp::new`; `ItemContentFiles::new`; `ItemLookup::new`;
//!    `ItemWriteOperations::new`; the parts of the folder steps (`FolderStepParts`);
//!    `ItemFilesInterface::new`;
//! 7. `ItemKernelRequests::new`, which the `Filesystem` of `kernel_requests` is made over.
//!
//! Nothing here mounts: what is built answers a step, the `Files` interface and a write
//! operation without a mount over the folder.
//!
//! **State owned:** none.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, Weak};

use k1drive_tree::Store;

use super::super::access_mode_switch::{AccessMode, AccessModeSwitch};
use super::super::backing_directory::{remove_write_bits, BackingDirectory};
use super::super::directories_with_downloads::DirectoriesWithDownloads;
use super::super::item_announcements::ItemAnnouncement;
use super::super::item_content_files::ItemContentFiles;
use super::super::item_download_landing::ItemDownloadLanding;
use super::super::item_download_states::ItemDownloadStates;
use super::super::item_downloader::ItemDownloader;
use super::super::item_files_interface::ItemFilesInterface;
use super::super::item_free_up::ItemFreeUp;
use super::super::item_handles::ItemHandles;
use super::super::item_inotify_bridge::ItemInotifyBridge;
use super::super::item_kernel_requests::ItemKernelRequests;
use super::super::item_lookup::ItemLookup;
use super::super::item_range_fetcher::ItemRangeFetcher;
use super::super::item_write_operations::ItemWriteOperations;
use super::super::mount_take_down::MountTakeDown;
use super::super::place_changes::PlaceChanges;
use super::super::recorded_place_changes::RecordedPlaceChanges;
use super::super::range_readers::RangeReaders;
use super::super::read_connections::ReadConnections;
use super::super::stale_mount::unmount_stale_mount;
use super::super::start_check::check_backing_directory_at_start;
use super::super::upload_rules::UploadRules;
use super::super::write_operation_thread::WriteOperationThread;
use super::{FolderStepParts, ItemMount, ItemMountError, ItemMountSetup};

/// The parts a stop of the mount reaches, in the order it stops them.
pub(super) struct PartsToStop {
    pub(super) write_operation_thread: Arc<WriteOperationThread>,
    pub(super) inotify_bridge: Arc<ItemInotifyBridge>,
    pub(super) downloader: Arc<ItemDownloader>,
    /// What a test of the stop looks at: the downloader aborts what it holds.
    #[cfg(test)]
    pub(super) download_states: Arc<ItemDownloadStates>,
    pub(super) read_connections: Arc<ReadConnections>,
}

/// Builds the parts in the order of the module's doc and answers the mount, not over the
/// folder, with what answers the kernel. Blocking (the check at start walks the backing
/// directory): called by `ItemMount::build` off the runtime, and by the fixture. A build
/// that fails leaves the folder on disk without its write bits, as it was.
pub(in crate::mount) fn build(setup: ItemMountSetup, runtime: tokio::runtime::Handle) -> Result<(ItemMount, ItemKernelRequests), ItemMountError> {
    // A mount a daemon that died left on the folder goes first: nothing opens under it.
    unmount_stale_mount(&setup.root.path);
    let backing_directory = Arc::new(BackingDirectory::open(&setup.root.path)?);
    backing_directory.restore_write_bits();
    build_over(Arc::clone(&backing_directory), setup, runtime).inspect_err(|_| remove_write_bits(&backing_directory.resolve_root_directory_path()))
}

/// Steps 1 to 7 over a backing directory that is open and has its write bits.
fn build_over(backing_directory: Arc<BackingDirectory>, setup: ItemMountSetup, runtime: tokio::runtime::Handle) -> Result<(ItemMount, ItemKernelRequests), ItemMountError> {
    let ItemMountSetup { root, store_path, store, drive_id, source, report, pool, split_download_share, download_after, tree_lock, ignore, sync_plan_wake, shared_folder_states, running_steps, published_plan, take_down_report, clock } = setup;
    let folder = root.path;
    let mount_started_at = clock();
    let upload_rules = Arc::new(UploadRules::new(ignore));

    let access_mode_switch = Arc::new(AccessModeSwitch::new(AccessMode::ReadOnly));
    let mount_take_down = Arc::new(MountTakeDown::new(Arc::clone(&access_mode_switch), take_down_report));
    let write_operation_thread = Arc::new(WriteOperationThread::start(tree_lock)?);
    let place_changes = Arc::new(PlaceChanges::new(Arc::clone(&backing_directory), write_operation_thread.thread_id()));
    let recorded_place_changes = Arc::new(RecordedPlaceChanges::new(Arc::clone(&place_changes), store.clone(), Arc::clone(&mount_take_down)));

    // Before anything else reads the rows: afterwards they say what the disk has.
    let start_check_findings = check_backing_directory_at_start(Arc::clone(&backing_directory), Arc::clone(&upload_rules), drive_id, &store)?;
    // Only now: before the check, the entry a record puts back would be deleted.
    let removed = place_changes.remove_aside_entries()?;
    if removed > 0 {
        tracing::info!("{removed} entries of {} that were still set aside are removed", folder.display());
    }

    let read_connections = Arc::new(ReadConnections::new(store_path.clone()));
    let item_handles = Arc::new(ItemHandles::new());
    let download_states = Arc::new(ItemDownloadStates::new());

    let inotify_bridge = Arc::new(ItemInotifyBridge::new(folder.clone()));
    watch_counts_below(&store, &inotify_bridge, &mount_take_down)?;
    let directories_with_downloads = Arc::new(DirectoriesWithDownloads::new(Arc::clone(&inotify_bridge)));
    let range_readers = Arc::new(RangeReaders::new(Arc::clone(&pool), runtime.clone()));
    let range_fetcher = Arc::new(ItemRangeFetcher::new(range_readers, Arc::clone(&source), report.throttle_wait.clone()));
    let download_landing = Arc::new(ItemDownloadLanding::new(Arc::clone(&recorded_place_changes), store.clone()));
    let downloader = Arc::new(ItemDownloader::new(
        Arc::clone(&backing_directory),
        Arc::clone(&download_states),
        Arc::clone(&directories_with_downloads),
        download_landing,
        Arc::clone(&running_steps),
        Arc::clone(&sync_plan_wake),
        Arc::clone(&inotify_bridge),
        Arc::clone(&write_operation_thread),
        source,
        pool,
        split_download_share,
        report.clone(),
        folder.clone(),
        runtime.clone(),
    ));

    let free_up = Arc::new(ItemFreeUp::new(Arc::clone(&place_changes), store.clone(), Arc::clone(&item_handles), Arc::clone(&download_states), Arc::clone(&running_steps), Arc::clone(&inotify_bridge)));
    let item_content_files = Arc::new(ItemContentFiles::new(Arc::clone(&place_changes), store_path, Arc::clone(&item_handles)));
    let lookup = Arc::new(ItemLookup::new(
        Arc::clone(&read_connections),
        Arc::clone(&place_changes),
        Arc::clone(&item_handles),
        Arc::clone(&download_states),
        directories_with_downloads,
        Arc::clone(&access_mode_switch),
        Arc::clone(&shared_folder_states),
        Arc::clone(&running_steps),
        published_plan,
        Arc::clone(&backing_directory),
        mount_started_at,
    ));
    let write_operations = Arc::new(ItemWriteOperations::new(
        Arc::clone(&place_changes),
        Arc::clone(&recorded_place_changes),
        Arc::clone(&backing_directory),
        store.clone(),
        Arc::clone(&read_connections),
        Arc::clone(&item_handles),
        Arc::clone(&download_states),
        Arc::clone(&upload_rules),
        Arc::clone(&access_mode_switch),
        Arc::clone(&running_steps),
        Arc::clone(&sync_plan_wake),
        shared_folder_states,
        Arc::clone(&mount_take_down),
        report.clone(),
        folder.clone(),
    ));
    let folder_step_parts = FolderStepParts {
        place_changes: Arc::clone(&place_changes),
        recorded_place_changes,
        store: store.clone(),
        write_operation_thread: Arc::clone(&write_operation_thread),
        upload_rules: Arc::clone(&upload_rules),
        item_handles: Arc::clone(&item_handles),
        inotify_bridge: Arc::clone(&inotify_bridge),
        downloader: Arc::clone(&downloader),
        download_states: Arc::clone(&download_states),
        range_fetcher: Arc::clone(&range_fetcher),
        mount_take_down,
        folder: folder.clone(),
    };
    let files_interface = Arc::new(ItemFilesInterface::new(
        folder,
        store.clone(),
        Arc::clone(&download_states),
        Arc::clone(&downloader),
        Arc::clone(&free_up),
        Arc::clone(&item_handles),
        Arc::clone(&write_operation_thread),
        sync_plan_wake,
        Arc::clone(&inotify_bridge),
        running_steps,
        Arc::clone(&backing_directory),
    ));

    let kernel_requests = ItemKernelRequests::new(
        lookup,
        Arc::clone(&read_connections),
        place_changes,
        Arc::clone(&item_handles),
        write_operations,
        Arc::clone(&write_operation_thread),
        Arc::clone(&inotify_bridge),
        Arc::clone(&downloader),
        Arc::clone(&download_states),
        range_fetcher,
        free_up,
        Arc::clone(&access_mode_switch),
        store.clone(),
        download_after,
    );
    let mount = ItemMount {
        backing_directory,
        access_mode_switch,
        folder_step_parts,
        item_content_files,
        files_interface,
        start_check_findings,
        store,
        upload_rules,
        parts_to_stop: PartsToStop {
            write_operation_thread,
            inotify_bridge,
            downloader,
            #[cfg(test)]
            download_states,
            read_connections,
        },
        session: Mutex::new(None),
        is_stopped: AtomicBool::new(false),
    };
    Ok((mount, kernel_requests))
}

/// Gives the store the watcher of the directories whose count below turned to or from 0
/// (`TreeStore::watch_counts_below`): each is announced to whoever watches the folder, as
/// a change of its own, at the place it has then — but not once a take-down was asked,
/// nor after the bridge is gone. The watcher holds neither the bridge nor the mount: a
/// mount built later gives its own.
fn watch_counts_below(store: &Store, inotify_bridge: &Arc<ItemInotifyBridge>, mount_take_down: &Arc<MountTakeDown>) -> Result<(), ItemMountError> {
    let (inotify_bridge, mount_take_down): (Weak<ItemInotifyBridge>, Weak<MountTakeDown>) = (Arc::downgrade(inotify_bridge), Arc::downgrade(mount_take_down));
    let watcher = move |turned: Vec<(k1drive_tree::LocalItemId, k1drive_tree::ItemPlace)>| {
        let (Some(inotify_bridge), Some(mount_take_down)) = (inotify_bridge.upgrade(), mount_take_down.upgrade()) else { return };
        if mount_take_down.is_asked() {
            return;
        }
        for (item, place) in turned {
            inotify_bridge.announce(vec![ItemAnnouncement::MarksChanged { item, place }]);
        }
    };
    store.call_blocking(move |tree| tree.watch_counts_below(Box::new(watcher))).map_err(ItemMountError::Store)
}
