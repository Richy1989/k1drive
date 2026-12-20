//! A folder served as a FUSE mount over the rows: the holder of the mount's parts, what
//! it is made with, and the parts it hands to the folder's sync (`docs/design/mount.md`
//! §2.1).
//!
//! **State owned:** the session and its connection, whether the mount was stopped, and
//! the parts, each of which owns its own state. [`ItemMount`] holds them, calls them in
//! order at its build, its stop and a switch of the access mode, and has no behaviour of
//! its own (`item_mount::build_order` has the order they are built in, and is the one
//! place a part of the mount is made).
//!
//! **The write bits of the folder on disk** are given back by the build, before the check
//! at start, and taken off again by the stop (and by a build that fails): the folder on
//! disk can be changed only while a mount is built over it. A Forget gives them back for
//! good.
//!
//! **Built, then served.** [`ItemMount::build`] makes every part, runs the check at start
//! and answers a mount that is NOT over the folder yet, with what answers the kernel's
//! requests. [`ItemMount::serve`] takes those and puts the mount over the folder with a
//! `fuser::Filesystem` it makes over them (`kernel_requests::KernelRequests`). A test
//! mounts nothing: the folder's start, its stop, its take-down and the switch
//! of the access mode are tested over a mount that was built and not served.
//!
//! **What the folder's sync takes from it:** the runner of the steps towards the folder,
//! the local contents for the steps towards the cloud, the open handles (whether a file is
//! open for writing), the `Files` interface, the findings of the check at start, and the
//! switch of the access mode.
//!
//! **Tested without the rest**, over the fixture, with no kernel:
// test: the_parts_are_built_in_an_order_in_which_each_has_what_it_is_made_with
// test: the_check_at_start_runs_before_any_part_reads_the_rows
// test: the_entries_still_set_aside_are_removed_after_the_check_and_never_before
// test: a_mount_that_stops_aborts_the_downloads_fails_the_waiters_closes_the_reading_connections_and_drops_the_queued_jobs
// test: after_a_stop_and_the_drop_of_the_mount_no_clone_of_the_store_is_held_by_it
// test: a_switch_to_read_only_is_made_on_the_write_operation_thread
// test: a_build_that_fails_leaves_the_folder_without_its_write_bits
// test: a_stopped_mount_leaves_the_folder_without_its_write_bits_and_a_forget_gives_them_back
// test: the_flags_of_ignored_names_are_gone_over_as_a_job_of_the_write_operation_thread
// test: a_mount_that_asked_to_be_taken_down_refuses_the_switch_to_read_write

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use k1drive_cloud::transfer_pool::TransferPool;
use k1drive_tree::{DriveId, Store, TreeError};

use super::access_mode_switch::AccessModeSwitch;
use super::backing_directory::{remove_write_bits, BackingDirectory};
use super::fuse_connection::{DeadMount, FuseConnection, MountIdentity};
use super::kernel_requests::{InterruptibleRequests, KernelRequests};
use super::item_content_files::ItemContentFiles;
use super::item_download_states::ItemDownloadStates;
use super::item_downloader::ItemDownloader;
use super::item_files_interface::ItemFilesInterface;
use super::item_handles::ItemHandles;
use super::item_inotify_bridge::ItemInotifyBridge;
use super::item_kernel_requests::ItemKernelRequests;
use super::item_range_fetcher::ItemRangeFetcher;
use super::mount_take_down::{MountTakeDown, TakeDownReport};
use super::place_changes::PlaceChanges;
use super::recorded_place_changes::RecordedPlaceChanges;
use super::start_check::StartCheckFindings;
use super::upload_rules::UploadRules;
use super::write_operation_thread::WriteOperationThread;
use crate::sync_parts::published_plan::PublishedPlan;
use crate::folder::root::SyncRoot;
use crate::sync_parts::running_steps::RunningSteps;
use crate::sync_parts::shared_folder_states::SharedFolderStates;
use crate::sync_parts::sync_plan_wake::SyncPlanWake;
use crate::content_source::source::{ContentSource, Share};
use crate::local::SharedIgnore;
use crate::status::report::Report;

/// The order the parts of a mount are built in.
pub(in crate::mount) mod build_order;

/// What a mount over the rows is made with: what the folder's start hands it.
pub(crate) struct ItemMountSetup {
    pub(crate) root: SyncRoot,
    /// The folder's tree store: its file, for the reading connections, and its one writer.
    pub(crate) store_path: PathBuf,
    pub(crate) store: Store,
    /// The folder's drive, for the check at start (`sync_tasks::start_order`).
    pub(crate) drive_id: DriveId,
    pub(crate) source: Arc<dyn ContentSource>,
    pub(crate) report: Report,
    pub(crate) pool: Arc<TransferPool>,
    pub(crate) split_download_share: Arc<Share>,
    /// `[transfers] download_after`.
    pub(crate) download_after: u64,
    /// The folder's tree lock: each job of the write-operation thread runs under it, and
    /// each commit of a step.
    pub(crate) tree_lock: Arc<tokio::sync::Mutex<()>>,
    /// The account's ignore list: what is never uploaded.
    pub(crate) ignore: SharedIgnore,
    /// Woken after every row a write operation writes.
    pub(crate) sync_plan_wake: Arc<SyncPlanWake>,
    /// Which folders shared with the account take no change, and where a removal is noted.
    pub(crate) shared_folder_states: Arc<SharedFolderStates>,
    /// Read for the sync mark and by `make`.
    pub(crate) running_steps: Arc<RunningSteps>,
    pub(crate) published_plan: Arc<PublishedPlan>,
    /// Who is told that the mount must be taken down: the owner of the folder's state.
    pub(crate) take_down_report: TakeDownReport,
    /// Unix seconds: the account's clock, which the tests hold. Asked once, at the build:
    /// the time the mount started at, which a directory with nothing on disk shows as its
    /// own (`item_attributes::decide_directory_mtime`).
    pub(crate) clock: Arc<dyn Fn() -> i64 + Send + Sync>,
}

/// The parts of a mount that the runner of the plan's steps towards the folder is made of
/// (`crate::folder_steps::FolderSteps::new`, which takes them in this order): handed out
/// together by [`ItemMount::folder_step_parts`], and by nothing else.
#[derive(Clone)]
pub(crate) struct FolderStepParts {
    pub(crate) place_changes: Arc<PlaceChanges>,
    pub(crate) recorded_place_changes: Arc<RecordedPlaceChanges>,
    pub(crate) store: Store,
    pub(crate) write_operation_thread: Arc<WriteOperationThread>,
    pub(crate) upload_rules: Arc<UploadRules>,
    pub(crate) item_handles: Arc<ItemHandles>,
    pub(crate) inotify_bridge: Arc<ItemInotifyBridge>,
    pub(crate) downloader: Arc<ItemDownloader>,
    pub(crate) download_states: Arc<ItemDownloadStates>,
    pub(crate) range_fetcher: Arc<ItemRangeFetcher>,
    pub(crate) mount_take_down: Arc<MountTakeDown>,
    /// The folder's path, which is the mount.
    pub(crate) folder: PathBuf,
}

/// A folder's mount over the rows.
pub(crate) struct ItemMount {
    backing_directory: Arc<BackingDirectory>,
    access_mode_switch: Arc<AccessModeSwitch>,
    /// What the runner of the steps towards the folder is made of: the mount holds the
    /// parts, not the runner.
    folder_step_parts: FolderStepParts,
    item_content_files: Arc<ItemContentFiles>,
    files_interface: Arc<ItemFilesInterface>,
    start_check_findings: StartCheckFindings,
    /// The store's writer and the upload rules: what the go-over of the ignored names
    /// runs with ([`rewrite_ignored_names`](Self::rewrite_ignored_names)).
    store: Store,
    upload_rules: Arc<UploadRules>,
    /// The parts a stop reaches, in the order it stops them (`build_order::PartsToStop`).
    parts_to_stop: build_order::PartsToStop,
    /// `None` until served.
    session: std::sync::Mutex<Option<ServedSession>>,
    /// Whether the mount was stopped: a second stop, and the drop after one, do nothing.
    is_stopped: AtomicBool,
}

fn to_io_error(error: impl ToString) -> std::io::Error {
    std::io::Error::other(error.to_string())
}

/// What a mount has once it is served.
struct ServedSession {
    session: fuser::BackgroundSession,
    /// The connection the kernel numbers the mount by, read when it went over the folder.
    fuse_connection: FuseConnection,
    /// The requests that wait on the runtime: given up at the stop.
    interruptible_requests: Arc<InterruptibleRequests>,
}

/// How many threads answer the kernel's requests of one mount (`docs/design/mount.md` §2.1).
const SESSION_THREADS: usize = 4;

/// Waits for a served mount's session to end, its mount taken off `folder` by fuser where its
/// connection still lives (the abort failed); from then on the daemon opens the folder by its
/// path again. `EBUSY` is fuser's "detached, and still in use": a program held a file of the
/// mount for the five seconds fuser waits, and the session ends when the last one lets go.
fn take_session_off(session: fuser::BackgroundSession, folder: &std::path::Path) {
    match session.umount_and_join() {
        Ok(()) => {}
        Err(error) if error.raw_os_error() == Some(libc::EBUSY) => tracing::info!("{}: its mount is taken off and still in use; its session ends when the last program lets go of it", folder.display()),
        Err(error) => tracing::warn!("taking the mount off {}: {error}", folder.display()),
    }
    crate::folder::root::mount_gone(folder);
}

/// Says what came of taking off the mount of a connection the stop aborted
/// (`FuseConnection::take_off_dead_mount`): nothing when there was none, a line otherwise.
fn tell_dead_mount(folder: &std::path::Path, dead_mount: DeadMount) {
    match dead_mount {
        DeadMount::NotListed => {}
        DeadMount::TakenOff => tracing::info!("{}: its mount is taken off", folder.display()),
        DeadMount::StillListed { said } => tracing::error!("{}: its mount, whose connection the stop aborted, could not be taken off ({said}); `fusermount3 -u -z {}` takes it off", folder.display(), folder.display()),
    }
}

impl ItemMount {
    /// Builds the parts (`build_order::build`, which runs the check at start, off the
    /// runtime) and answers the mount, not yet over the folder and read-only, with what
    /// answers the kernel's requests. The folder on disk must carry its root id already.
    /// Called by the folder's start (`sync_tasks::start_order::start_folder_sync`);
    /// the store's error is that of the check at start. Step 0c's.
    pub async fn build(setup: ItemMountSetup) -> Result<(Arc<ItemMount>, ItemKernelRequests), ItemMountError> {
        let runtime = tokio::runtime::Handle::current();
        // Off the runtime: the check at start walks the backing directory and waits for
        // the store's thread.
        let (mount, kernel_requests) = crate::task_start::blocking(move || build_order::build(setup, runtime)).await.map_err(|error| ItemMountError::Io(to_io_error(error)))??;
        Ok((Arc::new(mount), kernel_requests))
    }

    /// Mounts over the folder and serves it: `kernel_requests` is what the build gave
    /// with this mount, taken whole, and the `fuser::Filesystem` that answers the kernel
    /// through it is made here; then starts the bridge's thread with the session's
    /// notifier as the kernel's cached pages
    /// (`ItemInotifyBridge::start(read_connections, Some(Arc::new(session.notifier())))`):
    /// without it a read through the mount is answered the old content of a file a step
    /// changed, from the kernel's cache.
    /// After this the folder's path is the mount. Called by the folder's start, right
    /// after the build (`sync_tasks::start_order::start_folder_sync`, stage 3); a
    /// failure leaves the mount for the caller to stop, which takes it off the folder if
    /// it went over it. Blocking: called off the runtime's threads, from where the
    /// runtime's handle is still reached. The `Filesystem` is `kernel_requests::KernelRequests`.
    pub(crate) fn serve(self: &Arc<Self>, kernel_requests: ItemKernelRequests) -> std::io::Result<()> {
        let folder = &self.folder_step_parts.folder;
        // What a read of a range and a download before a write are run on.
        let runtime = tokio::runtime::Handle::try_current().map_err(to_io_error)?;
        // Taken before the mount: the daemon's own way to the folder once its path is the mount.
        let own_descriptor = Arc::new(self.backing_directory.clone_descriptor()?);
        let interruptible_requests = Arc::new(InterruptibleRequests::default());
        let filesystem = KernelRequests::new(kernel_requests, Arc::clone(&self.backing_directory), Arc::clone(&self.access_mode_switch), Arc::clone(&interruptible_requests), runtime);
        let mut config = fuser::Config::default();
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|error| std::io::Error::other(error.to_string()))?;
        let session_id = u128::from_ne_bytes(bytes);
        config.mount_options = vec![fuser::MountOption::FSName(FuseConnection::source(session_id)), fuser::MountOption::Subtype("k1drive".into()), fuser::MountOption::NoSuid, fuser::MountOption::NoDev];
        config.n_threads = Some(SESSION_THREADS);
        config.clone_fd = true;
        let session = fuser::Session::new(filesystem, folder, &config)?;
        let notifier = session.notifier();
        // From here on the daemon opens the folder by this descriptor: its path is the mount.
        crate::folder::root::mounted_over(folder, own_descriptor);
        let session = match session.spawn() {
            Ok(session) => session,
            Err(error) => {
                // The session that was not spawned is dropped, and its mount with it.
                crate::folder::root::mount_gone(folder);
                return Err(error);
            }
        };
        // Kept before anything else can fail: the stop then takes the mount off.
        let fuse_connection = FuseConnection::for_session(session_id);
        *crate::panic::lock(&self.session) = Some(ServedSession { session, fuse_connection, interruptible_requests });
        match MountIdentity::of_mount_at(folder, session_id) {
            Ok(identity) => self.parts_to_stop.inotify_bridge.set_mount(identity),
            // Served all the same: announced by path, a change might be made in the folder on disk.
            Err(error) => tracing::warn!("{}: changes are not announced to the kernel, so file managers may show them late: its mount cannot be told from another folder: {error}", folder.display()),
        }
        self.parts_to_stop.inotify_bridge.start(Arc::clone(&self.parts_to_stop.read_connections), Some(Arc::new(notifier)))
    }

    /// Stops the mount, once: the write-operation thread (the job in flight is waited
    /// for, the jobs that wait are dropped), the bridge, every download aborted and its
    /// waiters failed, and none started from then on (`ItemDownloader::stop`, which is
    /// `ItemDownloadStates::stop`), the session (when served) ended — its connection
    /// aborted, its mount taken off, the session waited for —, the reading connections
    /// closed; then the write bits are taken off the folder on disk, through the backing
    /// directory's own descriptor: no mount lies over it, and nothing is put into it by
    /// mistake. After it, and once
    /// every `Arc` of the mount and of the parts it handed out is dropped — the
    /// `ItemKernelRequests` of the build among them —, the mount holds no clone of the
    /// store. Called at a Forget, at a take-down and when the mount is dropped. Step 0c's,
    /// but for what only a served mount has: the abort of its connection before the
    /// unmount and the daemon's own way to the folder (`folder::root::mount_gone`) come
    /// with `serve`.
    pub(crate) fn stop(&self) {
        if self.is_stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        let session = crate::panic::lock(&self.session).take();
        let parts = &self.parts_to_stop;
        // No write operation, landing or step towards the folder runs from here on.
        parts.write_operation_thread.stop();
        parts.inotify_bridge.stop();
        parts.downloader.stop();
        if let Some(ServedSession { session, fuse_connection, interruptible_requests }) = session {
            // Every request that waits on the runtime is given up, and none is kept from here
            // on: a wait left running would hold the mount's parts, and the store with them.
            interruptible_requests.stop();
            let folder = &self.folder_step_parts.folder;
            // Aborted first: otherwise a program that still holds a file of the mount open
            // keeps the session alive, and with it the mount's parts and the store, after the
            // stop. fuser then takes off no mount, its connection being gone: it is taken off
            // here, before the session is waited for, so that the folder is the one on disk
            // again at once. Where the abort fails, fuser's own unmount takes it off.
            match fuse_connection.abort() {
                Ok(()) => tell_dead_mount(folder, fuse_connection.take_off_dead_mount(folder)),
                Err(error) => tracing::warn!("the connection of {} could not be aborted ({error}); its mount is taken off all the same", folder.display()),
            }
            take_session_off(session, folder);
        }
        parts.inotify_bridge.wait_after_the_cut();
        parts.read_connections.close();
        remove_write_bits(&self.backing_directory.resolve_root_directory_path());
    }

    /// As [`stop`](Self::stop), and the folder left a plain directory with its write
    /// bits: a Forget.
    pub(crate) fn stop_and_restore_write_bits(&self) {
        self.stop();
        self.backing_directory.restore_write_bits();
    }

    /// The folder takes changes from now on. Whether it was read-only before. Made at
    /// once, not on the write-operation thread: a write operation that began in a
    /// read-only folder was refused at its start, so none is under way that the switch
    /// could overtake. `Err`, with the folder left read-only, for a mount that asked to
    /// be taken down (`MountTakeDown::ask`): the refusal and the switch are one step of
    /// the mount's switch, so no asking falls between them — one that comes after a
    /// switch that went through puts the folder back to read-only itself.
    pub(crate) fn switch_to_read_write(&self) -> std::io::Result<bool> {
        let changed = self.access_mode_switch.switch_to_read_write();
        // True for good once it is: read after the switch, it says of this very switch
        // that it was refused, or undone since.
        if self.access_mode_switch.is_held_for_take_down() {
            return Err(to_io_error("the mount is to be taken down for a fault: it takes no change until the folder is started again"));
        }
        Ok(changed)
    }

    /// The folder refuses every change from now on: made as a job of the write-operation
    /// thread and awaited, so that no write operation is half done across it. Whether it
    /// was read-write before. After it the mount writes only the last closes of files
    /// that were open. `Err` when the write-operation thread is gone (the mount was
    /// stopped): the switch is made all the same, here — the thread runs no write
    /// operation any more —, and the caller is told that this mount takes no job.
    pub(crate) async fn switch_to_read_only(&self) -> std::io::Result<bool> {
        self.access_mode_switch.switch_to_read_only_on_thread(&self.parts_to_stop.write_operation_thread).await
    }

    /// Goes over the flag of an ignored name of every row
    /// (`ItemStore::rewrite_ignored_names` with `UploadRules::is_name_ignored`), as one
    /// job of the write-operation thread, so under the tree lock: no write operation
    /// gives a name its flag by the old list after it. The mount takes no change for the
    /// one scan (reading 100 000 rows whole was measured at 0.02 s; only the
    /// rows whose flag changes are written). How many rows changed. A mount that is
    /// stopped answers an error: its thread runs no job.
    pub(crate) async fn rewrite_ignored_names(&self) -> Result<u64, TreeError> {
        let (store, upload_rules) = (self.store.clone(), Arc::clone(&self.upload_rules));
        let rewritten = self.parts_to_stop.write_operation_thread.run_and_wait(move || store.call_blocking(move |tree_store| tree_store.item_store().rewrite_ignored_names(&|name| upload_rules.is_name_ignored(name))));
        rewritten.await.map_err(|_| TreeError::Io(to_io_error("the mount is stopped: its write-operation thread runs no job")))?
    }

    /// The parts the runner of the steps towards the folder is made of: for the start of
    /// the folder's sync (`sync_tasks::start_order`), which makes the runner.
    pub(crate) fn folder_step_parts(&self) -> FolderStepParts {
        self.folder_step_parts.clone()
    }

    /// Whether this mount asked for its take-down (`MountTakeDown::is_asked`): what the owner of the folder's
    /// state asks of the mount it holds when a report of a take-down reaches it, so that a report of a mount
    /// that is the folder's no more takes nothing down.
    pub(crate) fn is_take_down_asked(&self) -> bool {
        self.folder_step_parts.mount_take_down.is_asked()
    }

    /// The local contents: the steps towards the cloud's and the row steps'.
    pub(crate) fn item_content_files(&self) -> &Arc<ItemContentFiles> {
        &self.item_content_files
    }

    /// The `Files` interface of the bus.
    pub(crate) fn files_interface(&self) -> &Arc<ItemFilesInterface> {
        &self.files_interface
    }

    /// The holder of the access mode: the bus's `Writable`.
    pub(crate) fn access_mode_switch(&self) -> &AccessModeSwitch {
        &self.access_mode_switch
    }

    /// What the check at start found, before this mount went over the folder.
    pub(crate) fn start_check_findings(&self) -> &StartCheckFindings {
        &self.start_check_findings
    }

    /// Measures what the filesystem the backing directory is on has free for the daemon,
    /// in bytes; `None` when it cannot be measured. What the plan's task asks before it
    /// starts the download of a pinned file (`sync_plan_task::disk_space`).
    pub(crate) fn free_space_reader(&self) -> Arc<dyn Fn() -> Option<u64> + Send + Sync> {
        let backing_directory = Arc::clone(&self.backing_directory);
        Arc::new(move || backing_directory.measure_free_space().ok())
    }

    /// The directory on disk the mount lies over: for the measure of the folder's space.
    pub(crate) fn backing_directory(&self) -> &BackingDirectory {
        &self.backing_directory
    }
}

/// A mount nobody holds any more is stopped.
impl Drop for ItemMount {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Why a mount could not be built or served.
#[derive(Debug)]
pub(crate) enum ItemMountError {
    /// The backing directory, the mount or a thread.
    Io(std::io::Error),
    /// The store, under the check at start or when its watcher of the counts below each
    /// directory is given: nothing was written.
    Store(TreeError),
}

impl From<std::io::Error> for ItemMountError {
    fn from(error: std::io::Error) -> Self {
        ItemMountError::Io(error)
    }
}


impl From<TreeError> for ItemMountError {
    fn from(error: TreeError) -> Self {
        ItemMountError::Store(error)
    }
}

#[cfg(test)]
mod tests;
