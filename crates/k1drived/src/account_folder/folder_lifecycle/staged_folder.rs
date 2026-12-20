//! Test code: an account's folder put into a state by hand, with no real start of its sync
//! and no mount over a directory — what the tests of the owner's files stage their scenes
//! with.
//!
//! A real start (`start_order::start_folder_sync`) mounts the folder, which no test does.
//! So a scene is staged in two ways: the folder's state is written as a change of the
//! folder would leave it ([`stage_folder`]) — a lifecycle made with no drive then refuses
//! every start before anything is opened, which is the refusal the tests of the retries
//! count on —, and the published folder the readers of the bus read is published with the handles of a
//! running sync over the leaves of the mount's fixture ([`publish_running_view`]).

use std::path::Path;
use std::sync::Arc;

use super::folder::{Folder, Is, Kept, Record, Sync, SyncView, Up, PublishedFolder};
use super::FolderLifecycle;
use crate::account_folder::testing::{wiring, FolderFixture, ManualClock};
use crate::account_folder::SyncService;
use crate::folder::root::SyncRoot;
use crate::mount::item_fixture::ItemFixture;
use crate::sync_tasks::start_order::KeptFolderParts;

/// The time a scene starts at, Unix seconds.
pub(in crate::account_folder) const START: i64 = 1_700_000_000;

/// The folder's lifecycle over a [`FolderFixture`], with no drive: every start of its
/// folder is refused before anything is opened.
pub(in crate::account_folder) fn make_folder_lifecycle() -> FolderFixture<Arc<FolderLifecycle>> {
    FolderFixture::new().with_folder_lifecycle(None, None)
}

/// The record of a folder at `path`, with what a stopped sync kept (`parts`).
pub(in crate::account_folder) fn make_record(path: &Path, parts: Option<KeptFolderParts>) -> Record {
    Record { root: SyncRoot { path: path.to_owned(), root_id: "root-id".into() }, baloo: false, kept: Kept { parts, ..Kept::default() } }
}

/// Puts the folder of `lifecycle` up at `path` with `sync`, keeping `parts`, and publishes
/// it: as a change of the folder would leave it.
pub(in crate::account_folder) async fn stage_folder(lifecycle: &FolderLifecycle, path: &Path, sync: Sync, parts: Option<KeptFolderParts>) {
    let mut folder = lifecycle.folder.write().await;
    folder.is = Is::Up(Up { record: make_record(path, parts), sync, take_down_try: None });
    lifecycle.publish(&folder, |_| {});
}

/// The parts a stopped sync keeps, over `fixture`: a mount that is built and not served,
/// with the fixture's store and the leaves the mount was built with.
pub(in crate::account_folder) fn make_kept_parts(fixture: &ItemFixture) -> KeptFolderParts {
    KeptFolderParts {
        store: fixture.store.clone(),
        mount: fixture.build_mount(),
        sync_plan_wake: Arc::clone(&fixture.sync_plan_wake),
        shared_folder_states: Arc::clone(&fixture.shared_folder_states),
        running_steps: Arc::clone(&fixture.running_steps),
        published_plan: Arc::clone(&fixture.published_plan),
        drive_id: fixture.drive_id(),
    }
}

/// Publishes on `published_folder` the folder at `path` up with `sync`, keeping `parts`: what
/// its owner publishes for it, made from a `Folder` value no lock holds.
pub(in crate::account_folder) fn publish_folder(published_folder: &tokio::sync::watch::Sender<PublishedFolder>, path: &Path, sync: Sync, parts: Option<KeptFolderParts>) {
    let mut folder = Folder::new();
    folder.is = Is::Up(Up { record: make_record(path, parts), sync, take_down_try: None });
    published_folder.send_replace(super::publish::publish(&folder, crate::cloud_service::CloudService::OneDrive).published_folder);
}

/// Lets go of what `published_folder` published, with `also`, where a thread may be joined:
/// the end of a scene whose folder keeps a mount.
pub(in crate::account_folder) async fn end_published_folder<T: Send + 'static>(published_folder: &tokio::sync::watch::Sender<PublishedFolder>, also: T) {
    let published = published_folder.send_replace(PublishedFolder::default());
    crate::task_start::blocking(move || drop((published, also))).await.expect("the published folder is dropped");
}

/// Publishes on `published_folder` a folder whose sync RUNS, over `fixture`'s leaves: the
/// parts, what holds sending, the space and a poll that counts what it is asked. No task runs
/// behind it. The count of the cycles the poll was asked for.
pub(in crate::account_folder) fn publish_running_view(published_folder: &tokio::sync::watch::Sender<PublishedFolder>, fixture: &ItemFixture, parts: KeptFolderParts) -> Arc<std::sync::atomic::AtomicUsize> {
    let (poll, asked_cycle_count) = fixture.poll_handle();
    let record = make_record(&fixture.folder(), None);
    published_folder.send_replace(PublishedFolder {
        record: Some(record),
        parts: Some(parts),
        poll: Some(poll),
        sending_holds: Some(Arc::clone(&fixture.sending_holds)),
        cloud_space: Some(Arc::clone(&fixture.cloud_space)),
        sync: SyncView::Running(tokio_util::sync::CancellationToken::new()),
        ..PublishedFolder::default()
    });
    asked_cycle_count
}

/// What the folder's sync is now, read under the folder's lock: `None` for a folder that
/// is not up.
pub(in crate::account_folder) async fn read_sync<T>(lifecycle: &FolderLifecycle, read: impl FnOnce(&Folder) -> T) -> T {
    read(&*lifecycle.folder.read().await)
}

/// Waits until the folder's state is as `is_reached` says, looking again at every publish
/// of the published folder: by events, not by time.
pub(in crate::account_folder) async fn wait_for_folder(lifecycle: &FolderLifecycle, mut is_reached: impl FnMut(&Folder) -> bool) {
    let mut published = lifecycle.published_folder.subscribe();
    loop {
        published.borrow_and_update();
        if is_reached(&*lifecycle.folder.read().await) {
            return;
        }
        published.changed().await.expect("the lifecycle lives");
    }
}

/// The folder's lifecycle over a [`FolderFixture`], whose drive is `drive` and whose store is
/// `fixture`'s: a start of its folder over the parts a stopped sync kept is a real one —
/// stages 5 to 7, over the fixture's mount, built and not served — and mounts nothing.
pub(in crate::account_folder) fn make_folder_lifecycle_with_drive(fixture: &ItemFixture, drive: k1drive_onedrive::drive::DriveClient) -> FolderFixture<Arc<FolderLifecycle>> {
    let paths = crate::account_folder::SyncPaths { tree_db: fixture.store_path.clone(), thumbnails: None };
    let cloud = crate::account_folder::Cloud { connection: crate::cloud_service::DriveConnection::new(drive), paths };
    let lifecycle = FolderFixture::new().with_folder_lifecycle(Some(cloud), None);
    // The list the kept mount was built with, by its content: the settings' own is another value.
    *crate::panic::write(lifecycle.part.sync_settings.ignore_list()) = crate::panic::read(&fixture.ignore).clone();
    lifecycle
}

/// The whole service, whose drive is `drive` and whose store is `fixture`'s, on a clock the
/// test moves, for the tests of the parts working together: as
/// [`make_folder_lifecycle_with_drive`], with every part.
pub(in crate::account_folder) fn make_service_with_drive(fixture: &ItemFixture, drive: k1drive_onedrive::drive::DriveClient) -> (Arc<SyncService>, Arc<ManualClock>) {
    let clock = ManualClock::at(START);
    let paths = crate::account_folder::SyncPaths { tree_db: fixture.store_path.clone(), thumbnails: None };
    let service = wiring().clock(&clock).cloud(crate::cloud_service::DriveConnection::new(drive), paths).build();
    // The list the kept mount was built with, by its content: the service's own is another value.
    *crate::panic::write(service.sync_settings().ignore_list()) = crate::panic::read(&fixture.ignore).clone();
    (service, clock)
}

/// Puts the folder of `lifecycle` up over `fixture` with its sync RUNNING, read-write: a
/// real start over the fixture's parts (`sync_tasks::tests::start_over_kept_parts`), with the
/// lifecycle's own lease, state and take-down report, put into the folder's state and
/// published as a start of the lifecycle's leaves it. The test ends it with
/// [`end_running_sync`] before the fixture goes.
pub(in crate::account_folder) async fn stage_running_sync(lifecycle: &Arc<FolderLifecycle>, fixture: &ItemFixture, drive: k1drive_onedrive::drive::DriveClient) {
    let mut input = crate::sync_tasks::tests::make_start_input(fixture, drive);
    input.lease = crate::sync_parts::lease::Lease::on(&lifecycle.folder);
    input.state = lifecycle.state.clone();
    input.take_down_report = lifecycle.take_down_report();
    let started = crate::sync_tasks::tests::start_over_kept_parts(fixture, input).await;
    let mut folder = lifecycle.folder.write().await;
    let kept = Kept { source: Some(fixture.content_source()), tree_lock: Arc::clone(&fixture.tree_lock), parts: None };
    let record = Record { root: SyncRoot { path: fixture.folder(), root_id: "root-id".into() }, baloo: false, kept };
    folder.wanted = crate::config::Mode::ReadWrite;
    folder.is = Is::Up(Up { record, sync: Sync::Running(Box::new(started)), take_down_try: None });
    lifecycle.publish(&folder, |_| {});
}

/// Waits until the mount of the folder `lifecycle` has up answers that a download of the
/// file at `path` runs, or that none does, as `is_downloading` says; ten seconds at most.
pub(in crate::account_folder) async fn wait_for_download(lifecycle: &FolderLifecycle, path: &Path, is_downloading: bool) {
    let mount = lifecycle.published_folder().mount().expect("the folder is mounted");
    let waited = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while mount.files_interface().find_path_status(path).await.expect("the path's status").is_downloading != is_downloading {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    });
    waited.await.unwrap_or_else(|_| panic!("a download of {} never {}", path.display(), if is_downloading { "began" } else { "ended" }));
}

/// The end of a scene with a folder staged by [`stage_running_sync`]: its sync is stopped
/// through the lifecycle's own door, and what the folder keeps is let go of where a thread
/// may be joined.
pub(in crate::account_folder) async fn end_running_sync(lifecycle: &FolderLifecycle) {
    let kept = {
        let mut stopped = lifecycle.change().await;
        stopped.folder_mut().record_mut().and_then(|record| record.kept.parts.take())
    };
    lifecycle.published_folder.send_replace(PublishedFolder::default());
    crate::task_start::blocking(move || drop(kept)).await.expect("the parts are dropped");
}

/// What the folders of the tests ran into, where any trouble does: a store that failed,
/// "/home/u/OneDrive is not synced: the cause".
pub(crate) fn the_cause() -> crate::status::folder_trouble::FolderTrouble {
    crate::status::folder_trouble::FolderTrouble::StoreFailed { path: "/home/u/OneDrive".into(), detail: "the cause".into() }
}
