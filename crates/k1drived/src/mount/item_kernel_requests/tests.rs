//! The kernel's requests over the fixture's leaves, with no kernel and no mount: each
//! request is asked on the fixture's mount-like thread, as a thread of the mount asks, and
//! what it replies is taken from the reply moved into it.

use std::ffi::OsString;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use fuser::FileType;
use k1drive_fs::placeholder::XATTR_ITEM_ID;
use k1drive_tree::{ContentPresence, ContentVersion, ItemPlace, ItemVersions, StepCommitOutcome};

use super::*;
use crate::folder::disk::NEW_PREFIX;
use crate::mount::item_attributes::to_node_id;
use crate::mount::item_download_landing::ItemDownloadLanding;
use crate::mount::item_fixture::{cloud_id_of, ContentRefusal, ItemFixture, DOWNLOAD_AFTER, START_TIME};
use crate::mount::mount_take_down::TakeDownCause;

const ROOT: LocalItemId = LocalItemId::ROOT;
/// No thread of the kernel: a request that is nobody's own.
const A_PROGRAM: u32 = 0;
/// No row has this id.
const NO_ITEM_ID: i64 = 999;

/// The requests over the fixture's leaves.
struct Requests {
    requests: Arc<ItemKernelRequests>,
    write_operations: Arc<ItemWriteOperations>,
    fixture: ItemFixture,
}

fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

impl Requests {
    fn new() -> Self {
        let fixture = ItemFixture::new();
        let bridge = Arc::clone(&fixture.inotify_bridge);
        Self::over(fixture, bridge)
    }

    /// The requests with `inotify_bridge` as the bridge whose own requests they tell.
    fn over(fixture: ItemFixture, inotify_bridge: Arc<ItemInotifyBridge>) -> Self {
        let source = fixture.content_source();
        Self::downloading_from(fixture, inotify_bridge, source)
    }

    /// The requests whose downloads fetch through `source`; a range is fetched through
    /// the fixture's own source, as ever.
    fn downloading_from(fixture: ItemFixture, inotify_bridge: Arc<ItemInotifyBridge>, source: Arc<dyn crate::content_source::source::ContentSource>) -> Self {
        let lookup = Arc::new(ItemLookup::new(
            Arc::clone(&fixture.read_connections),
            Arc::clone(&fixture.place_changes),
            Arc::clone(&fixture.item_handles),
            Arc::clone(&fixture.download_states),
            Arc::clone(&fixture.directories_with_downloads),
            Arc::clone(&fixture.access_mode_switch),
            Arc::clone(&fixture.shared_folder_states),
            Arc::clone(&fixture.running_steps),
            Arc::clone(&fixture.published_plan),
            Arc::clone(&fixture.backing_directory),
            START_TIME,
        ));
        let write_operations = Arc::new(ItemWriteOperations::new(
            Arc::clone(&fixture.place_changes),
            Arc::clone(&fixture.recorded_place_changes),
            Arc::clone(&fixture.backing_directory),
            fixture.store.clone(),
            Arc::clone(&fixture.read_connections),
            Arc::clone(&fixture.item_handles),
            Arc::clone(&fixture.download_states),
            Arc::clone(&fixture.upload_rules),
            Arc::clone(&fixture.access_mode_switch),
            Arc::clone(&fixture.running_steps),
            Arc::clone(&fixture.sync_plan_wake),
            Arc::clone(&fixture.shared_folder_states),
            Arc::clone(&fixture.mount_take_down),
            crate::status::report::Report::nowhere(),
            fixture.folder(),
        ));
        let landing = Arc::new(ItemDownloadLanding::new(Arc::clone(&fixture.recorded_place_changes), fixture.store.clone()));
        let downloader = Arc::new(ItemDownloader::new(
            Arc::clone(&fixture.backing_directory),
            Arc::clone(&fixture.download_states),
            Arc::clone(&fixture.directories_with_downloads),
            landing,
            Arc::clone(&fixture.running_steps),
            Arc::clone(&fixture.sync_plan_wake),
            Arc::clone(&fixture.inotify_bridge),
            Arc::clone(&fixture.write_operation_thread),
            source,
            Arc::clone(&fixture.pool),
            Arc::clone(&fixture.split_download_share),
            fixture.report(),
            fixture.folder(),
            fixture.runtime(),
        ));
        let free_up = Arc::new(ItemFreeUp::new(Arc::clone(&fixture.place_changes), fixture.store.clone(), Arc::clone(&fixture.item_handles), Arc::clone(&fixture.download_states), Arc::clone(&fixture.running_steps), Arc::clone(&fixture.inotify_bridge)));
        let requests = Arc::new(ItemKernelRequests::new(
            lookup,
            Arc::clone(&fixture.read_connections),
            Arc::clone(&fixture.place_changes),
            Arc::clone(&fixture.item_handles),
            Arc::clone(&write_operations),
            Arc::clone(&fixture.write_operation_thread),
            inotify_bridge,
            downloader,
            Arc::clone(&fixture.download_states),
            Arc::clone(&fixture.range_fetcher),
            free_up,
            Arc::clone(&fixture.access_mode_switch),
            fixture.store.clone(),
            DOWNLOAD_AFTER,
        ));
        Requests { requests, write_operations, fixture }
    }

    /// Asks on the mount-like thread what is answered where it is asked.
    fn ask<T: Send + 'static>(&self, question: impl FnOnce(&ItemKernelRequests) -> T + Send + 'static) -> T {
        let requests = Arc::clone(&self.requests);
        self.fixture.run_on_mount_like_thread(move || question(&requests))
    }

    /// Asks on the mount-like thread what is answered through a reply moved into a job,
    /// and waits for the reply.
    fn queue<T: Send + 'static>(&self, question: impl FnOnce(&ItemKernelRequests, ReplyTo<T>) + Send + 'static) -> Result<T, Errno> {
        let (tell, told) = mpsc::channel();
        self.ask(move |requests| question(requests, Box::new(move |answer| drop(tell.send(answer)))));
        told.recv_timeout(Duration::from_secs(20)).expect("the request is answered")
    }

    /// Runs what a request does on the runtime, with its reply, and waits for the reply.
    fn fill<T: Send + 'static, F: std::future::Future<Output = ()>>(&self, question: impl FnOnce(Arc<ItemKernelRequests>, ReplyTo<T>) -> F) -> Result<T, Errno> {
        let (tell, told) = mpsc::channel();
        self.fixture.runtime().block_on(question(Arc::clone(&self.requests), Box::new(move |answer| drop(tell.send(answer)))));
        told.recv_timeout(Duration::from_secs(20)).expect("the request is answered")
    }

    /// Every job queued on the write-operation thread so far has run: a release's among
    /// them.
    fn wait_for_queued_jobs(&self) {
        self.fixture.run_on_write_operation_thread(|| ());
    }

    fn id(&self, path: &str) -> LocalItemId {
        self.fixture.find_item_at(path).unwrap_or_else(|| panic!("the folder shows nothing at {path:?}")).local_item_id
    }

    fn row(&self, item: LocalItemId) -> Item {
        self.fixture.find_item(item).unwrap_or_else(|| panic!("item {item} has no row"))
    }

    fn make_as(&self, path: &str, kind: MadeKind, thread_id: u32) -> Result<MadeEntry, Errno> {
        let (directory, name) = split(path);
        let (directory, name) = (self.id(directory), OsString::from(name));
        self.queue(move |requests, reply| requests.queue_make(directory, &name, kind, false, thread_id, reply))
    }

    fn make(&self, path: &str, kind: MadeKind) -> Result<MadeEntry, Errno> {
        self.make_as(path, kind, A_PROGRAM)
    }

    fn remove_as(&self, path: &str, asked_kind: ItemKind, thread_id: u32) -> Result<(), Errno> {
        let (directory, name) = split(path);
        let (directory, name) = (self.id(directory), OsString::from(name));
        self.queue(move |requests, reply| requests.queue_remove(directory, &name, asked_kind, thread_id, reply))
    }

    fn remove(&self, path: &str, asked_kind: ItemKind) -> Result<(), Errno> {
        self.remove_as(path, asked_kind, A_PROGRAM)
    }

    fn rename_as(&self, from: &str, to: &str, mode: RenameMode) -> Result<(), Errno> {
        let ((directory, name), (new_directory, new_name)) = (split(from), split(to));
        let (directory, name, new_directory, new_name) = (self.id(directory), OsString::from(name), self.id(new_directory), OsString::from(new_name));
        self.queue(move |requests, reply| requests.queue_rename(directory, &name, new_directory, &new_name, mode, reply))
    }

    fn rename(&self, from: &str, to: &str) -> Result<(), Errno> {
        self.rename_as(from, to, RenameMode::Replace)
    }

    fn lookup(&self, directory: LocalItemId, name: &str) -> Result<LookupAnswer, Errno> {
        let name = OsString::from(name);
        self.ask(move |requests| requests.answer_lookup(directory, &name, A_PROGRAM))
    }

    fn getattr(&self, node: LocalItemId, fh: Option<Fh>) -> Result<FileAttr, Errno> {
        self.ask(move |requests| requests.answer_getattr(node, fh))
    }

    fn open_to_read(&self, node: LocalItemId) -> Result<OpenedFile, Errno> {
        self.ask(move |requests| requests.answer_open_to_read(node))
    }

    /// An open for writing as `kernel_requests` makes it: decided on the mount's thread, then
    /// queued at once or after the download.
    fn open_to_write(&self, node: LocalItemId) -> Result<OpenedFile, Errno> {
        match self.ask(move |requests| requests.decide_open_to_write(node))? {
            FileToFill::Nothing => self.queue(move |requests, reply| requests.queue_open_to_write(node, reply)),
            FileToFill::Download(file) => self.fill(|requests, reply| async move {
                let filled = requests.download_to_write(file).await;
                requests.open_to_write_once_filled(node, filled, reply)
            }),
        }
    }

    /// A truncation as `kernel_requests` makes it.
    fn truncate(&self, node: LocalItemId, fh: Option<Fh>, size: u64) -> Result<FileAttr, Errno> {
        match self.ask(move |requests| requests.decide_truncate(node, size))? {
            FileToFill::Nothing => self.queue(move |requests, reply| requests.queue_truncate(node, fh, size, reply)),
            FileToFill::Download(file) => self.fill(|requests, reply| async move {
                let filled = requests.download_to_write(file).await;
                requests.truncate_once_filled(node, fh, size, filled, reply)
            }),
        }
    }

    fn set_time_as(&self, node: LocalItemId, fh: Option<Fh>, mtime: i64, thread_id: u32) -> Result<FileAttr, Errno> {
        self.queue(move |requests, reply| requests.queue_set_modified_time(node, fh, mtime, 7, thread_id, reply))
    }

    fn set_executable_bit(&self, node: LocalItemId, is_executable: bool) -> Result<FileAttr, Errno> {
        self.queue(move |requests, reply| requests.queue_set_executable_bit(node, None, is_executable, A_PROGRAM, reply))
    }

    fn write(&self, fh: Fh, offset: u64, bytes: &'static [u8]) -> Result<u32, Errno> {
        self.ask(move |requests| requests.answer_write(fh, offset, bytes))
    }

    /// A release, and the job it queued run.
    fn release(&self, fh: Fh) {
        self.ask(move |requests| requests.answer_release(fh));
        self.wait_for_queued_jobs();
    }

    /// A part of a directory reading as `kernel_requests` makes it: the items of the listing
    /// from `offset` on.
    fn readdir(&self, node: LocalItemId, fh: Fh, offset: usize) -> Result<Vec<Item>, Errno> {
        let listed = self.ask(move |requests| requests.answer_readdir(node, fh, offset))?;
        Ok(listed.iter().skip(offset).cloned().collect())
    }

    /// Waits until no download of `item` runs, for no longer than twenty seconds.
    fn wait_until_not_downloading(&self, item: LocalItemId) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while self.fixture.download_states.is_downloading(item) {
            assert!(Instant::now() < deadline, "the download of item {item} did not end");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn decide_read(&self, fh: Fh, offset: u64, size: u32) -> Result<ReadAnswer, Errno> {
        self.ask(move |requests| requests.decide_read(fh, offset, size))
    }

    fn fetch(&self, range: RangeToFetch) -> Result<Vec<u8>, Errno> {
        let requests = Arc::clone(&self.requests);
        self.fixture.runtime().block_on(async move { requests.fetch_read_range(range).await })
    }

    /// A read as `kernel_requests` makes it: decided on the mount's thread, the range fetched
    /// on the runtime.
    fn read(&self, fh: Fh, offset: u64, size: u32) -> Result<Vec<u8>, Errno> {
        match self.decide_read(fh, offset, size)? {
            ReadAnswer::Bytes(bytes) => Ok(bytes),
            ReadAnswer::Range(range) => self.fetch(range),
            ReadAnswer::WholeDownload(range) => {
                let requests = Arc::clone(&self.requests);
                self.fixture.runtime().block_on(async move { requests.fetch_range_after_download(range).await })
            }
        }
    }

    fn list_fetched_ranges(&self) -> Vec<(u64, Option<u64>)> {
        self.fixture.fixture_content_source().list_fetches().into_iter().map(|fetch| (fetch.from, fetch.end)).collect()
    }

    /// Waits until the content of `item` is on disk, for no longer than twenty seconds.
    fn wait_until_on_disk(&self, item: LocalItemId) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while self.row(item).content_presence != ContentPresence::OnDisk || self.fixture.download_states.is_downloading(item) {
            assert!(Instant::now() < deadline, "the download of item {item} did not land");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn local_content(row: &Item) -> ContentVersion {
    row.local.as_ref().and_then(|local| local.content.clone()).expect("a file the folder shows")
}

fn local_name(row: &Item) -> OsString {
    row.local.as_ref().and_then(|local| local.place.as_ref()).expect("an item at a place").name.clone()
}

fn seconds_of(time: std::time::SystemTime) -> i64 {
    time.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

#[test]
fn a_range_of_a_file_not_on_disk_per_case() {
    // At or past the end: nothing, whatever a download wrote.
    assert_eq!(decide_range_origin(10, ContentDownload::None, 10, 4), RangeOrigin::Nothing);
    assert_eq!(decide_range_origin(10, ContentDownload::WrittenUpTo(10), 12, 4), RangeOrigin::Nothing);
    assert_eq!(decide_range_origin(0, ContentDownload::None, 0, 4), RangeOrigin::Nothing);
    assert_eq!(decide_range_origin(10, ContentDownload::AnotherContent, 10, 4), RangeOrigin::Nothing, "and nothing is asked of OneDrive for it");
    // The read ends at the content's end.
    assert_eq!(decide_range_origin(10, ContentDownload::None, 4, 100), RangeOrigin::Cloud { from: 4, end: 10 });
    assert_eq!(decide_range_origin(10, ContentDownload::None, 0, 4), RangeOrigin::Cloud { from: 0, end: 4 });
    // A running download: only what it has surely written.
    let size = 8 * WRITTEN_BEHIND;
    assert_eq!(decide_range_origin(size, ContentDownload::WrittenUpTo(4096 + WRITTEN_BEHIND), 0, 4096), RangeOrigin::RunningDownload { from: 0, end: 4096 });
    assert_eq!(decide_range_origin(size, ContentDownload::WrittenUpTo(4095 + WRITTEN_BEHIND), 0, 4096), RangeOrigin::Cloud { from: 0, end: 4096 });
    assert_eq!(decide_range_origin(size, ContentDownload::WrittenUpTo(0), 0, 4096), RangeOrigin::Cloud { from: 0, end: 4096 }, "a download in parts says nothing of its file, and neither does one whose bytes failed the hash");
    // A content the cloud stated another one for: no range before the whole download was asked for anew.
    assert_eq!(decide_range_origin(10, ContentDownload::AnotherContent, 4, 100), RangeOrigin::WholeDownload { from: 4, end: 10 });
}

#[test]
fn what_a_read_does_once_its_whole_download_ended_per_case() {
    assert_eq!(decide_read_after_download(Ok(())), Ok(()), "landed: the range is fetched");
    assert_eq!(decide_read_after_download(Err(libc::EEXIST)), Ok(()), "whole and checked, its place held: the range is fetched");
    assert_eq!(decide_read_after_download(Err(libc::ESTALE)), Err(Errno::ESTALE), "another content again, an item that is gone, a row that changed");
    assert_eq!(decide_read_after_download(Err(libc::EIO)), Err(Errno::EIO), "the asking failed");
    assert_eq!(decide_read_after_download(Err(libc::ENOSPC)), Err(Errno::ENOSPC));
}

#[test]
fn a_removal_the_bridge_announces_per_case() {
    assert_eq!(decide_announced_removal(Err(Errno::ENOENT)), Ok(()), "the name is gone: done");
    assert_eq!(decide_announced_removal(Err(Errno::ESTALE)), Ok(()), "its directory is gone: done");
    assert_eq!(decide_announced_removal(Ok(())), Err(Errno::EROFS), "the folder shows the name: nothing is removed for the bridge");
    assert_eq!(decide_announced_removal(Err(Errno::EIO)), Err(Errno::EIO));
}

#[test]
fn the_reading_requests_answer_what_the_rows_show() {
    let mount = Requests::new();
    let docs = mount.fixture.show_cloud_directory("docs").local_item_id;
    let file = mount.fixture.show_cloud_file("docs/a.txt", b"hello").local_item_id;
    mount.fixture.land_copy(file, b"hello");

    let found = mount.lookup(ROOT, "docs").unwrap();
    assert_eq!((found.attributes().ino, found.attributes().kind, found.lifetime()), (to_node_id(docs), FileType::Directory, Duration::from_secs(1)));
    let found = mount.lookup(docs, "a.txt").unwrap();
    assert_eq!((found.attributes().ino, found.attributes().size), (to_node_id(file), 5));
    assert_eq!(mount.lookup(docs, "none.txt").err(), Some(Errno::ENOENT));
    assert_eq!(mount.lookup(file, "a.txt").err(), Some(Errno::ENOTDIR));
    assert_eq!(mount.getattr(file, None).unwrap().size, 5);

    assert_eq!(mount.ask(move |requests| requests.answer_opendir(file)).err(), Some(Errno::ENOTDIR));
    let fh = mount.ask(move |requests| requests.answer_opendir(docs)).unwrap();
    let listed = mount.readdir(docs, fh, 0).unwrap();
    assert_eq!(listed.iter().map(local_name).collect::<Vec<_>>(), ["a.txt"]);
    let described = mount.ask(move |requests| requests.describe_listed_item(listed[0].clone())).unwrap();
    assert_eq!((described.attributes.ino, described.attributes.size), (to_node_id(file), 5));

    // A reading in parts reads the listing of its start; a reading from the start lists anew.
    mount.make("docs/b.txt", MadeKind::File).unwrap();
    assert_eq!(mount.readdir(docs, fh, 1).unwrap().len(), 0);
    let listed = mount.readdir(docs, fh, 0).unwrap();
    assert_eq!(listed.iter().map(local_name).collect::<Vec<_>>(), ["a.txt", "b.txt"]);
    assert_eq!(mount.readdir(docs, fh, 1).unwrap().iter().map(local_name).collect::<Vec<_>>(), ["b.txt"]);
    mount.ask(move |requests| requests.answer_releasedir(fh));
    assert!(mount.fixture.item_handles.find_listed_items(fh).is_none(), "the directory is closed");

    let item_id = mount.ask(move |requests| requests.answer_getxattr(file, OsStr::new(XATTR_ITEM_ID))).unwrap();
    assert_eq!(String::from_utf8(item_id).unwrap(), cloud_id_of("docs/a.txt"));
    assert!(mount.ask(move |requests| requests.answer_listxattr(file)).unwrap().is_empty(), "read by its name, and named in no list");
    assert_eq!(mount.ask(move |requests| requests.answer_getxattr(file, OsStr::new("user.other"))).err(), Some(Errno::ENODATA));
}

#[test]
fn a_request_by_a_node_whose_row_is_gone_is_stale() {
    let mount = Requests::new();
    let stale = Some(Errno::ESTALE);
    assert_eq!(mount.lookup(LocalItemId::new(NO_ITEM_ID), "a.txt").err(), stale);
    assert_eq!(mount.getattr(LocalItemId::new(NO_ITEM_ID), None).err(), stale);
    assert_eq!(mount.ask(|requests| requests.answer_opendir(LocalItemId::new(NO_ITEM_ID))).err(), stale);
    let fh = mount.ask(|requests| requests.answer_opendir(ROOT)).unwrap();
    assert_eq!(mount.readdir(LocalItemId::new(NO_ITEM_ID), fh, 0).err(), stale);
    assert_eq!(mount.ask(|requests| requests.answer_getxattr(LocalItemId::new(NO_ITEM_ID), OsStr::new(XATTR_ITEM_ID))).err(), stale);
    assert_eq!(mount.ask(|requests| requests.answer_listxattr(LocalItemId::new(NO_ITEM_ID))).err(), stale);
    assert_eq!(mount.open_to_read(LocalItemId::new(NO_ITEM_ID)).err(), stale);
    assert_eq!(mount.open_to_write(LocalItemId::new(NO_ITEM_ID)).err(), stale);
    assert_eq!(mount.queue(|requests, reply| requests.queue_open_to_write(LocalItemId::new(NO_ITEM_ID), reply)).err(), stale);
    assert_eq!(mount.queue(|requests, reply| requests.queue_open_to_overwrite(LocalItemId::new(NO_ITEM_ID), reply)).err(), stale);
    assert_eq!(mount.truncate(LocalItemId::new(NO_ITEM_ID), None, 0).err(), stale);
    assert_eq!(mount.queue(|requests, reply| requests.queue_truncate(LocalItemId::new(NO_ITEM_ID), None, 0, reply)).err(), stale);
    assert_eq!(mount.set_time_as(LocalItemId::new(NO_ITEM_ID), None, 5, A_PROGRAM).err(), stale);

    // An item of the cloud that was removed here keeps its row, which shows nothing.
    let removed = mount.fixture.show_cloud_file("gone.txt", b"gone").local_item_id;
    mount.remove("gone.txt", ItemKind::File).unwrap();
    assert!(mount.fixture.find_item(removed).is_some(), "the removal is still to be sent");
    assert_eq!(mount.getattr(removed, None).err(), stale);
    assert_eq!(mount.open_to_read(removed).err(), stale);
}

#[test]
fn a_request_with_a_handle_whose_row_is_gone_is_answered_from_the_handles_file() {
    let mount = Requests::new();
    let made = mount.make("n.txt", MadeKind::FileOpenedForWriting).unwrap();
    let (node, fh) = (made.entry.local_item_id(), made.fh);
    assert_eq!(mount.write(fh, 0, b"abcdef"), Ok(6));
    mount.remove("n.txt", ItemKind::File).unwrap();
    assert!(mount.fixture.find_item(node).is_none());

    assert_eq!(mount.getattr(node, None).err(), Some(Errno::ESTALE));
    assert_eq!(mount.getattr(node, Some(fh)).unwrap().size, 6);
    assert_eq!(mount.write(fh, 6, b"gh"), Ok(2), "the handle keeps working");
    assert_eq!(mount.read(fh, 0, 100).unwrap(), b"abcdefgh");
    assert_eq!(mount.truncate(node, Some(fh), 3).unwrap().size, 3);
    let touched = mount.set_time_as(node, Some(fh), 1_650_000_000, A_PROGRAM).unwrap();
    assert_eq!((touched.size, seconds_of(touched.mtime)), (3, 1_650_000_000));

    mount.release(fh);
    assert!(mount.fixture.item_handles.find_file(fh).is_none(), "the writer is closed");
    assert!(mount.fixture.find_item(node).is_none(), "the last close writes no row for an item that is gone");
    assert!(mount.fixture.find_item_at("n.txt").is_none());
    mount.fixture.assert_rows_and_disk_agree();
}

/// Each changing request is refused `EROFS`; none of them is queued or downloads.
fn assert_every_change_is_refused(mount: &Requests, file: LocalItemId, not_on_disk: LocalItemId) {
    let read_only = Some(Errno::EROFS);
    assert_eq!(mount.make("new", MadeKind::Directory).err(), read_only);
    assert_eq!(mount.make("new.txt", MadeKind::File).err(), read_only);
    assert_eq!(mount.make("new.txt", MadeKind::FileOpenedForWriting).err(), read_only);
    assert_eq!(mount.remove("a.txt", ItemKind::File).err(), read_only);
    assert_eq!(mount.rename("a.txt", "b.txt").err(), read_only);
    assert_eq!(mount.rename_as("a.txt", "b.txt", RenameMode::Exchange).err(), read_only, "read-only before the mode is looked at");
    assert_eq!(mount.ask(move |requests| requests.decide_open_to_write(not_on_disk)).err(), read_only);
    assert_eq!(mount.queue(move |requests, reply| requests.queue_open_to_write(file, reply)).err(), read_only);
    assert_eq!(mount.queue(move |requests, reply| requests.queue_open_to_overwrite(file, reply)).err(), read_only);
    assert_eq!(mount.ask(move |requests| requests.decide_truncate(not_on_disk, 3)).err(), read_only);
    assert_eq!(mount.queue(move |requests, reply| requests.queue_truncate(file, None, 0, reply)).err(), read_only);
    assert_eq!(mount.set_time_as(file, None, 5, A_PROGRAM).err(), read_only);
    assert_eq!(mount.fixture.write_operation_thread.count_queued_jobs(), 0, "nothing was queued");
    assert!(mount.list_fetched_ranges().is_empty(), "nothing was downloaded for a write the folder will not take");
}

#[test]
fn a_changing_request_in_a_read_only_folder_is_refused_before_it_is_queued() {
    let mount = Requests::new();
    let file = mount.fixture.make_own_file("a.txt", b"a").local_item_id;
    let not_on_disk = mount.fixture.show_cloud_file("far.txt", b"far away").local_item_id;
    mount.fixture.access_mode_switch.switch_to_read_only();
    // A cycle holds the tree lock: a job of the write-operation thread would wait for it,
    // and its request with it.
    let held = mount.fixture.tree_lock.try_lock().unwrap();
    assert_every_change_is_refused(&mount, file, not_on_disk);
    drop(held);
    assert_eq!(mount.fixture.read_disk_file("a.txt").as_deref(), Some(&b"a"[..]));
}

#[test]
fn after_the_take_down_was_asked_every_change_is_refused_and_reading_goes_on() {
    let mount = Requests::new();
    let file = mount.fixture.make_own_file("a.txt", b"a").local_item_id;
    let not_on_disk = mount.fixture.show_cloud_file("far.txt", b"far away").local_item_id;
    let open = mount.fixture.make_own_file("open.txt", b"open").local_item_id;
    let writer = mount.open_to_write(open).unwrap().fh;

    mount.fixture.mount_take_down.ask(TakeDownCause::UndoFailed { path: "somewhere".into() });
    assert_every_change_is_refused(&mount, file, not_on_disk);

    // Reading goes on, from the disk and from the cloud.
    assert_eq!(mount.lookup(ROOT, "a.txt").unwrap().attributes().size, 1);
    let reader = mount.open_to_read(file).unwrap().fh;
    assert_eq!(mount.read(reader, 0, 10).unwrap(), b"a");
    let far = mount.open_to_read(not_on_disk).unwrap().fh;
    assert_eq!(mount.read(far, 0, 3).unwrap(), b"far");

    // A file that was open goes on being written, and its last close is written.
    assert_eq!(mount.write(writer, 4, b"ed"), Ok(2));
    mount.release(writer);
    assert_eq!(local_content(&mount.row(open)).size(), 6);
    assert!(mount.row(open).content_before_write.is_none());
}

#[test]
fn a_read_of_a_backing_file_is_answered_on_the_mounts_thread() {
    let mount = Requests::new();
    let file = mount.fixture.show_cloud_file("a.txt", b"hello world").local_item_id;
    mount.fixture.land_copy(file, b"hello world");
    let opened = mount.open_to_read(file).unwrap();
    assert!(opened.keeps_cache);
    assert!(matches!(mount.decide_read(opened.fh, 6, 100), Ok(ReadAnswer::Bytes(bytes)) if bytes == b"world"), "the bytes, and fewer at the end");
    assert!(matches!(mount.decide_read(opened.fh, 11, 100), Ok(ReadAnswer::Bytes(bytes)) if bytes.is_empty()));
    assert!(mount.list_fetched_ranges().is_empty(), "nothing is asked of OneDrive");
    mount.release(opened.fh);
    assert!(mount.fixture.item_handles.find_file(opened.fh).is_none(), "the reader is closed");
    assert_eq!(mount.decide_read(opened.fh, 0, 1).err(), Some(Errno::EBADF));
}

#[test]
fn a_read_of_a_file_not_on_disk_reads_its_rows_on_the_mounts_thread_and_fetches_on_the_runtime() {
    let mount = Requests::new();
    let content: Vec<u8> = (0..DOWNLOAD_AFTER as usize + (DOWNLOAD_AFTER as usize / 2)).map(|at| (at % 251) as u8).collect();
    let row = mount.fixture.show_cloud_file("big.bin", &content);
    let file = row.local_item_id;
    let opened = mount.open_to_read(file).unwrap();
    assert!(matches!(mount.fixture.item_handles.find_file(opened.fh), Some(OpenItemFile::ReadingNotOnDisk { item, .. }) if item == file));
    assert!(mount.list_fetched_ranges().is_empty(), "opening downloads nothing");

    // Decided on the mount's thread: the range, as values.
    let Ok(ReadAnswer::Range(range)) = mount.decide_read(opened.fh, 0, 4096) else { panic!("a range to fetch") };
    assert_eq!((range.item, range.from, range.end), (file, 0, 4096));
    assert_eq!(Some(&range.source.cloud_item), row.cloud_item.as_ref());
    assert_eq!(range.source.content, local_content(&row));
    assert_eq!(range.download_when_due, ItemToDownload { item: file, cloud_item: row.cloud_item.clone().unwrap(), content: local_content(&row) });
    assert!(mount.list_fetched_ranges().is_empty(), "the mount's thread fetches nothing");

    // Fetched on the runtime. Below `download_after` no download is due.
    assert_eq!(mount.fetch(range).unwrap(), &content[..4096]);
    assert_eq!(mount.list_fetched_ranges(), [(0, Some(4096))]);
    assert!(!mount.fixture.download_states.is_downloading(file));
    assert_eq!(mount.row(file).content_presence, ContentPresence::NotOnDisk);

    // `download_after` reached: the whole file is downloaded, and no read waits for it.
    assert_eq!(mount.read(opened.fh, 4096, DOWNLOAD_AFTER as u32).unwrap(), &content[4096..4096 + DOWNLOAD_AFTER as usize]);
    mount.wait_until_on_disk(file);
    assert_eq!(mount.fixture.read_disk_file("big.bin").as_deref(), Some(&content[..]));

    // The handle goes on from the backing file.
    let fetched = mount.list_fetched_ranges().len();
    assert!(matches!(mount.decide_read(opened.fh, content.len() as u64 - 3, 100), Ok(ReadAnswer::Bytes(bytes)) if bytes == content[content.len() - 3..]));
    assert!(matches!(mount.fixture.item_handles.find_file(opened.fh), Some(OpenItemFile::ReadingBackingFile { item, .. }) if item == file));
    assert_eq!(mount.list_fetched_ranges().len(), fetched);
    mount.fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_read_of_a_small_file_not_on_disk_downloads_it_once_all_of_it_was_read() {
    let mount = Requests::new();
    let file = mount.fixture.show_cloud_file("small.txt", b"0123456789").local_item_id;
    let fh = mount.open_to_read(file).unwrap().fh;
    assert_eq!(mount.read(fh, 0, 4).unwrap(), b"0123");
    assert!(matches!(mount.decide_read(fh, 10, 4), Ok(ReadAnswer::Bytes(bytes)) if bytes.is_empty()), "nothing past the end, and nothing fetched for it");
    assert!(!mount.fixture.download_states.is_downloading(file));
    assert_eq!(mount.row(file).content_presence, ContentPresence::NotOnDisk);
    assert_eq!(mount.read(fh, 4, 100).unwrap(), b"456789", "the read ends at the content's end");
    mount.wait_until_on_disk(file);
    assert_eq!(mount.fixture.read_disk_file("small.txt").as_deref(), Some(&b"0123456789"[..]));
}

/// No read of an empty file asks for a byte: its open is all a program does with it, and
/// 0 bytes of 0 is the whole file (#358).
#[test]
fn an_open_of_an_empty_file_not_on_disk_downloads_it() {
    let mount = Requests::new();
    let file = mount.fixture.show_cloud_file("empty.txt", b"").local_item_id;
    assert_eq!(mount.row(file).content_presence, ContentPresence::NotOnDisk);
    let fh = mount.open_to_read(file).unwrap().fh;
    mount.wait_until_on_disk(file);
    assert_eq!(mount.fixture.read_disk_file("empty.txt").as_deref(), Some(&b""[..]));
    mount.release(fh);
    mount.fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_read_through_a_handle_whose_content_cloud_changed_is_stale() {
    let mount = Requests::new();
    let file = mount.fixture.show_cloud_file("a.txt", b"the first content").local_item_id;
    let fh = mount.open_to_read(file).unwrap().fh;
    assert_eq!(mount.read(fh, 0, 3).unwrap(), b"the");

    // The cloud has another content, and the rows do not say so yet: the range's answer does.
    mount.fixture.serve_content(file, b"another content, longer");
    assert_eq!(mount.read(fh, 0, 3).err(), Some(Errno::ESTALE));
    assert!(!mount.fixture.download_states.is_downloading(file), "nothing of the other content is counted or downloaded");

    // The row shows nothing any more: the handle has no file to be answered from.
    let other = mount.fixture.show_cloud_file("b.txt", b"second").local_item_id;
    let fh = mount.open_to_read(other).unwrap().fh;
    mount.remove("b.txt", ItemKind::File).unwrap();
    assert_eq!(mount.decide_read(fh, 0, 3).err(), Some(Errno::ESTALE));
}

#[test]
fn an_open_of_a_row_that_says_on_disk_over_no_file_mends_a_clean_row_and_reads_from_cloud() {
    let mount = Requests::new();
    let clean = mount.fixture.show_cloud_file("clean.txt", b"a clean copy").local_item_id;
    mount.fixture.land_copy(clean, b"a clean copy");
    std::fs::remove_file(mount.fixture.disk_path("clean.txt")).unwrap();
    let opened = mount.open_to_read(clean).unwrap();
    assert!(matches!(mount.fixture.item_handles.find_file(opened.fh), Some(OpenItemFile::ReadingNotOnDisk { item, .. }) if item == clean));
    assert_eq!(mount.row(clean).content_presence, ContentPresence::NotOnDisk, "the row is mended");
    assert_eq!(mount.read(opened.fh, 2, 5).unwrap(), b"clean");

    // A file changed here has nothing to be read from: the row is left for the check at start.
    let own = mount.fixture.make_own_file("own.txt", b"the user's").local_item_id;
    std::fs::remove_file(mount.fixture.disk_path("own.txt")).unwrap();
    assert_eq!(mount.open_to_read(own).err(), Some(Errno::ENOENT));
    assert_eq!(mount.row(own).content_presence, ContentPresence::OnDisk);
}

#[test]
fn a_file_not_on_disk_is_downloaded_before_it_is_opened_for_writing() {
    let mount = Requests::new();
    let row = mount.fixture.show_cloud_file("w.txt", b"0123456789");
    let file = row.local_item_id;
    assert_eq!(mount.ask(move |requests| requests.decide_open_to_write(file)), Ok(FileToFill::Download(ItemToDownload { item: file, cloud_item: row.cloud_item.clone().unwrap(), content: local_content(&row) })));

    let opened = mount.open_to_write(file).unwrap();
    assert!(!opened.keeps_cache);
    assert_eq!(mount.fixture.read_disk_file("w.txt").as_deref(), Some(&b"0123456789"[..]), "downloaded first");
    let open_row = mount.row(file);
    assert_eq!((open_row.content_presence, open_row.content_before_write.as_ref()), (ContentPresence::OnDisk, Some(&local_content(&row))), "the first writer's open is in the row");
    assert_eq!(mount.ask(move |requests| requests.decide_open_to_write(file)), Ok(FileToFill::Nothing), "on disk now");

    mount.release(opened.fh);
    let closed = mount.row(file);
    assert_eq!((local_content(&closed), closed.content_before_write, closed.unsent_since), (local_content(&row), None, None), "closed with nothing written: the content of before");
    mount.fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_download_that_fails_refuses_the_open_for_writing_and_the_truncation_with_its_errno() {
    let mount = Requests::new();
    let file = mount.fixture.show_cloud_file("w.txt", b"0123456789").local_item_id;
    // The cloud does not have the content any more: stale, as the waiters of a download hear it.
    mount.fixture.refuse_content(file, Some(ContentRefusal::NotFound));
    assert_eq!(mount.open_to_write(file).err(), Some(Errno::ESTALE));
    assert_eq!(mount.truncate(file, None, 3).err(), Some(Errno::ESTALE));
    // The network: the request failed.
    mount.fixture.refuse_content(file, Some(ContentRefusal::Transient));
    assert_eq!(mount.open_to_write(file).err(), Some(Errno::EIO));
    let row = mount.row(file);
    assert!(row.content_presence == ContentPresence::NotOnDisk && row.content_before_write.is_none() && row.unsent_since.is_none(), "no row was written: {row:?}");
    assert!(!mount.fixture.item_handles.is_open_for_writing(file) && mount.fixture.read_disk_file("w.txt").is_none());
    // Cut to nothing, it needs no download.
    assert_eq!(mount.truncate(file, None, 0).unwrap().size, 0);
}

#[test]
fn an_append_is_put_at_the_size_the_writers_file_has() {
    let mount = Requests::new();
    let file = mount.fixture.show_cloud_file("log.txt", b"line one\n").local_item_id;
    mount.fixture.land_copy(file, b"line one\n");
    let fh = mount.open_to_write(file).unwrap().fh;
    // The kernel puts an append at the size getattr answered: the writer's file's, while
    // the row keeps the size of before the open.
    for line in [&b"line two\n"[..], &b"line three\n"[..]] {
        let end = mount.getattr(file, None).unwrap().size;
        assert_eq!(mount.write(fh, end, line), Ok(line.len() as u32));
        assert_eq!(mount.getattr(file, None).unwrap().size, end + line.len() as u64, "the backing file's size after each write");
        assert_eq!(local_content(&mount.row(file)).size(), 9, "no row is touched per write");
    }
    assert_eq!(mount.lookup(ROOT, "log.txt").unwrap().attributes().size, 29);
    assert_eq!(mount.ask(move |requests| requests.answer_fsync(fh)), Ok(()));
    mount.release(fh);
    assert_eq!(mount.fixture.read_disk_file("log.txt").as_deref(), Some(&b"line one\nline two\nline three\n"[..]));
    let closed = mount.row(file);
    assert!(matches!(local_content(&closed), ContentVersion::ChangedHere { size: 29, .. }) && closed.unsent_since.is_some() && closed.content_before_write.is_none(), "the last close writes the size: {closed:?}");
}

#[test]
fn a_truncation_to_nothing_of_a_file_not_on_disk_downloads_nothing() {
    let mount = Requests::new();
    let file = mount.fixture.show_cloud_file("t.txt", b"content").local_item_id;
    assert_eq!(mount.ask(move |requests| requests.decide_truncate(file, 0)), Ok(FileToFill::Nothing));
    assert_eq!(mount.truncate(file, None, 0).unwrap().size, 0);
    assert!(mount.list_fetched_ranges().is_empty());
    let row = mount.row(file);
    assert!(matches!(local_content(&row), ContentVersion::ChangedHere { size: 0, .. }) && row.content_presence == ContentPresence::OnDisk && row.unsent_since.is_some(), "{row:?}");
    assert_eq!(mount.fixture.read_disk_file("t.txt").as_deref(), Some(&b""[..]));
    assert_eq!(mount.getattr(file, None).unwrap().size, 0);
    mount.fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_truncation_of_a_file_not_on_disk_downloads_it_first() {
    let mount = Requests::new();
    let file = mount.fixture.show_cloud_file("t.txt", b"content").local_item_id;
    assert!(matches!(mount.ask(move |requests| requests.decide_truncate(file, 3)), Ok(FileToFill::Download(to_download)) if to_download.item == file));
    assert_eq!(mount.truncate(file, None, 3).unwrap().size, 3);
    assert_eq!(mount.fixture.read_disk_file("t.txt").as_deref(), Some(&b"con"[..]));
    assert_eq!(local_content(&mount.row(file)).size(), 3);
    mount.fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_file_opened_to_be_overwritten_is_cut_and_nothing_is_downloaded() {
    let mount = Requests::new();
    let file = mount.fixture.show_cloud_file("o.txt", b"the old content").local_item_id;
    let opened = mount.queue(move |requests, reply| requests.queue_open_to_overwrite(file, reply)).unwrap();
    assert!(!opened.keeps_cache);
    assert!(mount.list_fetched_ranges().is_empty());
    assert_eq!(mount.getattr(file, None).unwrap().size, 0);
    assert_eq!(mount.write(opened.fh, 0, b"new"), Ok(3));
    mount.release(opened.fh);
    assert_eq!(mount.fixture.read_disk_file("o.txt").as_deref(), Some(&b"new"[..]));
    let row = mount.row(file);
    assert!(matches!(local_content(&row), ContentVersion::ChangedHere { size: 3, .. }) && row.content_presence == ContentPresence::OnDisk, "{row:?}");
    mount.fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_created_file_written_and_closed_is_one_unsent_item_with_its_bytes() {
    let mount = Requests::new();
    let made = mount.make("new.txt", MadeKind::FileOpenedForWriting).unwrap();
    let (node, fh) = (made.entry.local_item_id(), made.fh);
    assert_ne!(fh, Fh::NOT_OPENED);
    assert_eq!((made.entry.attributes.ino, made.entry.attributes.size, made.entry.attributes.kind), (to_node_id(node), 0, FileType::RegularFile));
    assert_eq!(mount.lookup(ROOT, "new.txt").unwrap().attributes().ino, to_node_id(node));

    assert_eq!(mount.write(fh, 0, b"hello"), Ok(5));
    assert_eq!(mount.getattr(node, Some(fh)).unwrap().size, 5);
    assert_eq!(mount.read(fh, 1, 3).unwrap(), b"ell", "a writer's handle reads its file");
    assert_eq!(mount.ask(move |requests| requests.answer_fsync(fh)), Ok(()));
    mount.release(fh);

    let unsent: Vec<Item> = mount.fixture.list_items().into_iter().filter(|row| row.unsent_since.is_some()).collect();
    assert_eq!(unsent.iter().map(|row| row.local_item_id).collect::<Vec<_>>(), [node], "one unsent item");
    assert!(matches!(local_content(&unsent[0]), ContentVersion::ChangedHere { size: 5, .. }) && unsent[0].cloud_item.is_none() && unsent[0].content_before_write.is_none(), "{:?}", unsent[0]);
    assert_eq!(mount.fixture.read_disk_file("new.txt").as_deref(), Some(&b"hello"[..]));
    assert_eq!(mount.getattr(node, None).unwrap().size, 5);
    mount.fixture.assert_rows_and_disk_agree();
}

#[test]
fn each_request_writes_the_change_its_line_of_the_table_names() {
    let mount = Requests::new();
    // mkdir, mknod: `Made`.
    let directory = mount.make("d", MadeKind::Directory).unwrap();
    assert_eq!((directory.entry.attributes.kind, directory.fh), (FileType::Directory, Fh::NOT_OPENED));
    let file = mount.make("d/f.txt", MadeKind::File).unwrap();
    let (node, place) = (file.entry.local_item_id(), ItemPlace { parent_local_item_id: directory.entry.local_item_id(), name: "f.txt".into() });
    assert_eq!((file.entry.attributes.ino, file.entry.attributes.size, file.fh), (to_node_id(node), 0, Fh::NOT_OPENED));
    let made = mount.row(node);
    assert!(made.local.as_ref().unwrap().place.as_ref() == Some(&place) && made.unsent_since.is_some() && made.content_presence == ContentPresence::OnDisk, "{made:?}");
    assert!(mount.fixture.disk_path("d/f.txt").is_file());

    // open (write): `OpenedForWriting`; release with nothing written: `ClosedUnchanged`.
    let fh = mount.open_to_write(node).unwrap().fh;
    assert_eq!(mount.row(node).content_before_write, Some(local_content(&made)));
    mount.release(fh);
    assert_eq!((local_content(&mount.row(node)), mount.row(node).content_before_write), (local_content(&made), None));

    // release after a write: `ClosedChanged`.
    let fh = mount.open_to_write(node).unwrap().fh;
    mount.write(fh, 0, b"four").unwrap();
    mount.release(fh);
    assert_eq!(local_content(&mount.row(node)).size(), 4);

    // setattr (size) with no writer: `Truncated`.
    assert_eq!(mount.truncate(node, None, 2).unwrap().size, 2);
    assert_eq!(local_content(&mount.row(node)).size(), 2);

    // rename: `Moved`; over a file: `SavedOver`.
    mount.rename("d/f.txt", "g.txt").unwrap();
    assert_eq!(mount.id("g.txt"), node);
    assert!(mount.fixture.find_item_at("d/f.txt").is_none() && mount.fixture.disk_path("g.txt").is_file());
    let replaced = mount.make("h.txt", MadeKind::File).unwrap().entry.local_item_id();
    mount.rename("g.txt", "h.txt").unwrap();
    assert_eq!(mount.id("h.txt"), node);
    assert!(mount.fixture.find_item(replaced).is_none() && mount.fixture.find_item_at("g.txt").is_none());

    // unlink, rmdir: `Removed`.
    mount.remove("h.txt", ItemKind::File).unwrap();
    mount.remove("d", ItemKind::Directory).unwrap();
    assert!(mount.fixture.find_item(node).is_none() && mount.fixture.find_item_at("d").is_none());
    assert!(!mount.fixture.disk_path("h.txt").exists() && !mount.fixture.disk_path("d").exists());
    mount.fixture.assert_rows_and_disk_agree();
}

#[test]
fn each_refusal_of_a_write_operation_reaches_the_reply_with_its_errno() {
    let mount = Requests::new();
    mount.make("d", MadeKind::Directory).unwrap();
    mount.make("d/f.txt", MadeKind::File).unwrap();
    mount.make("g.txt", MadeKind::File).unwrap();
    let errno_of = |answer: Result<MadeEntry, Errno>| answer.err();

    assert_eq!(errno_of(mount.make("d/f.txt", MadeKind::File)), Some(Errno::EEXIST));
    assert_eq!(errno_of(mount.make("d", MadeKind::Directory)), Some(Errno::EEXIST));
    assert_eq!(errno_of(mount.make("d/f.txt", MadeKind::FileOpenedForWriting)), Some(Errno::EEXIST));
    assert_eq!(errno_of(mount.make(&format!("{NEW_PREFIX}7"), MadeKind::Directory)), Some(Errno::EPERM), "a name the mount hides");
    assert_eq!(mount.queue(|requests, reply| requests.queue_make(LocalItemId::new(NO_ITEM_ID), OsStr::new("x"), MadeKind::File, false, A_PROGRAM, reply)).err(), Some(Errno::ENOENT));

    assert_eq!(mount.remove("none.txt", ItemKind::File).err(), Some(Errno::ENOENT));
    assert_eq!(mount.remove("d", ItemKind::File).err(), Some(Errno::EISDIR));
    assert_eq!(mount.remove("g.txt", ItemKind::Directory).err(), Some(Errno::ENOTDIR));
    assert_eq!(mount.remove("d", ItemKind::Directory).err(), Some(Errno::ENOTEMPTY));

    assert_eq!(mount.rename_as("g.txt", "d/f.txt", RenameMode::Exchange).err(), Some(Errno::EINVAL));
    assert_eq!(mount.rename_as("g.txt", "d/f.txt", RenameMode::NoReplace).err(), Some(Errno::EEXIST));
    assert_eq!(mount.rename("none.txt", "other.txt").err(), Some(Errno::ENOENT));
    assert_eq!(mount.rename("g.txt", "d").err(), Some(Errno::EISDIR));
    assert_eq!(mount.rename("d", "g.txt").err(), Some(Errno::ENOTDIR));
    assert_eq!(mount.rename("g.txt", &format!("{NEW_PREFIX}7")).err(), Some(Errno::EPERM));

    let directory = mount.id("d");
    assert_eq!(mount.open_to_read(directory).err(), Some(Errno::EISDIR));
    assert_eq!(mount.open_to_write(directory).err(), Some(Errno::EISDIR));
    assert_eq!(mount.truncate(directory, None, 0).err(), Some(Errno::EISDIR));
    mount.fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_file_renamed_while_it_is_open_is_closed_into_the_row_at_its_new_place() {
    let mount = Requests::new();
    let made = mount.make("a.txt", MadeKind::FileOpenedForWriting).unwrap();
    let (node, fh) = (made.entry.local_item_id(), made.fh);
    mount.write(fh, 0, b"one").unwrap();
    let reader = mount.open_to_read(node).unwrap().fh;

    mount.rename("a.txt", "b.txt").unwrap();
    assert_eq!(mount.write(fh, 3, b"two"), Ok(3), "the writer keeps working");
    assert_eq!(mount.read(reader, 0, 100).unwrap(), b"onetwo", "and the reader");
    assert_eq!(mount.getattr(node, None).unwrap().size, 6);
    let found = mount.lookup(ROOT, "b.txt").unwrap();
    assert_eq!((found.attributes().ino, found.attributes().size), (to_node_id(node), 6));
    assert_eq!(mount.lookup(ROOT, "a.txt").err(), Some(Errno::ENOENT));

    // A truncation of a file open for writing cuts the writer's file; its reply says that
    // file's size, while the row keeps the size of before the open until the last close.
    assert_eq!(mount.truncate(node, None, 4).unwrap().size, 4);
    assert_eq!(local_content(&mount.row(node)).size(), 0);

    mount.release(reader);
    mount.release(fh);
    assert_eq!(mount.id("b.txt"), node);
    assert_eq!(local_content(&mount.row(node)).size(), 4);
    assert_eq!(mount.fixture.read_disk_file("b.txt").as_deref(), Some(&b"onet"[..]));
    assert!(mount.fixture.read_disk_file("a.txt").is_none());
    mount.fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_directory_read_during_renames_describes_each_listed_item_as_itself() {
    let mount = Requests::new();
    let large = mount.fixture.make_own_file("a", &vec![7u8; 1 << 16]).local_item_id;
    let empty = mount.fixture.make_own_file("b", b"").local_item_id;
    let fh = mount.ask(|requests| requests.answer_opendir(ROOT)).unwrap();
    let listed = mount.readdir(ROOT, fh, 0).unwrap();
    assert_eq!(listed.iter().map(local_name).collect::<Vec<_>>(), ["a", "b"]);

    // Between the listing and its attributes the names change hands: `a` is the empty file's now.
    mount.rename("a", "c").unwrap();
    mount.rename("b", "a").unwrap();

    let described: Vec<ShownEntry> = listed.into_iter().map(|item| mount.ask(move |requests| requests.describe_listed_item(item)).unwrap()).collect();
    let facts: Vec<_> = described.iter().map(|entry| (entry.attributes.ino, entry.attributes.size, entry.attributes.blocks > 0)).collect();
    assert_eq!(facts, [(to_node_id(large), 1 << 16, true), (to_node_id(empty), 0, false)], "each entry has its own item's attributes, the blocks of its own file among them");
    // The next part of the reading is of the same listing.
    assert_eq!(mount.readdir(ROOT, fh, 1).unwrap().iter().map(|item| item.local_item_id).collect::<Vec<_>>(), [empty]);
}

#[test]
fn the_time_set_on_a_file_is_what_its_reply_and_the_next_getattr_say() {
    let mount = Requests::new();
    let file = mount.fixture.make_own_file("a.txt", b"abc").local_item_id;
    let touched = mount.set_time_as(file, None, 1_650_000_000, A_PROGRAM).unwrap();
    assert_eq!((touched.ino, touched.size, seconds_of(touched.mtime)), (to_node_id(file), 3, 1_650_000_000));
    assert_eq!(seconds_of(mount.getattr(file, None).unwrap().mtime), 1_650_000_000);
    assert_eq!(local_content(&mount.row(file)).mtime(), (1_650_000_000, 7));
}

#[test]
fn the_executable_bit_set_on_a_file_is_what_its_reply_and_the_next_getattr_say_through_a_rename() {
    let mount = Requests::new();
    let file = mount.fixture.make_own_file("run.sh", b"abc").local_item_id;
    assert_eq!(mount.getattr(file, None).unwrap().perm, 0o644);

    assert_eq!(mount.set_executable_bit(file, true).unwrap().perm, 0o755);
    assert_eq!(mount.getattr(file, None).unwrap().perm, 0o755);
    assert!(mount.row(file).is_executable);
    mount.rename("run.sh", "moved.sh").unwrap();
    assert_eq!(mount.getattr(file, None).unwrap().perm, 0o755, "the bit is the item's, not the name's");

    assert_eq!(mount.set_executable_bit(file, false).unwrap().perm, 0o644);
    assert!(!mount.row(file).is_executable);
}

#[test]
fn a_file_made_with_an_executable_mode_is_executable_and_a_directory_never() {
    let mount = Requests::new();
    let make = |name: &'static str, kind, is_executable| mount.queue(move |requests, reply| requests.queue_make(ROOT, OsStr::new(name), kind, is_executable, A_PROGRAM, reply)).unwrap().entry;
    let (script, plain) = (make("run.sh", MadeKind::File, true), make("notes.txt", MadeKind::FileOpenedForWriting, false));
    assert_eq!((script.attributes.perm, plain.attributes.perm), (0o755, 0o644));
    assert!(mount.row(script.local_item_id()).is_executable);
    let directory = make("d", MadeKind::Directory, true);
    assert_eq!(directory.attributes.perm, 0o755);
    assert!(!mount.row(directory.local_item_id()).is_executable);
    assert_eq!(mount.set_executable_bit(directory.local_item_id(), true).unwrap().perm, 0o755, "a chmod of a directory is answered and keeps nothing");
    assert!(!mount.row(directory.local_item_id()).is_executable);
}

#[test]
fn a_directory_is_synced_and_one_the_folder_does_not_show_has_nothing_to_sync() {
    let mount = Requests::new();
    let directory = mount.make("d", MadeKind::Directory).unwrap().entry.local_item_id();
    assert_eq!(mount.ask(move |requests| requests.answer_fsyncdir(directory)), Ok(()));
    assert_eq!(mount.ask(|requests| requests.answer_fsyncdir(ROOT)), Ok(()), "the folder itself");
    let not_on_disk = mount.fixture.show_cloud_directory("in-onedrive").local_item_id;
    assert_eq!(mount.ask(move |requests| requests.answer_fsyncdir(not_on_disk)), Ok(()), "a directory of OneDrive none of whose content is on disk");
    mount.remove("d", ItemKind::Directory).unwrap();
    assert_eq!(mount.ask(move |requests| requests.answer_fsyncdir(directory)), Ok(()), "a directory that is gone");
}

#[test]
fn a_request_by_a_handle_that_is_not_open_is_ebadf() {
    let mount = Requests::new();
    let file = mount.fixture.make_own_file("a.txt", b"abc").local_item_id;
    let reader = mount.open_to_read(file).unwrap().fh;
    assert_eq!(mount.write(reader, 0, b"x").err(), Some(Errno::EBADF), "a reader's handle may not write");
    assert_eq!(mount.write(Fh(999), 0, b"x").err(), Some(Errno::EBADF));
    assert_eq!(mount.decide_read(Fh(999), 0, 1).err(), Some(Errno::EBADF));
    let directory = mount.ask(|requests| requests.answer_opendir(ROOT)).unwrap();
    assert_eq!(mount.decide_read(directory, 0, 1).err(), Some(Errno::EBADF));
    assert_eq!(mount.ask(move |requests| requests.answer_fsync(reader)), Ok(()), "a handle that wrote nothing has nothing to sync");
    assert_eq!(mount.fixture.read_disk_file("a.txt").as_deref(), Some(&b"abc"[..]));
}

#[test]
fn the_bridges_own_lookup_is_answered_from_the_announcement_in_progress() {
    let mount = Requests::new();
    let kept = mount.fixture.make_own_file("kept.txt", b"kept").local_item_id;
    let gone = mount.fixture.make_own_file("gone.txt", b"gone").local_item_id;
    mount.remove("gone.txt", ItemKind::File).unwrap();
    let place_of = |name: &str| ItemPlace { parent_local_item_id: ROOT, name: name.into() };
    let find = |in_progress: Option<ItemAnnouncement>, name: &'static str| mount.ask(move |requests| requests.find_lookup_answer(in_progress.as_ref(), ROOT, OsStr::new(name)));

    // The name being announced as gone: the item that had it, of its kind, not to be kept —
    // though no row shows it there.
    let vanishing = ItemAnnouncement::Vanished { item: gone, former_place: place_of("gone.txt"), kind: ItemKind::File };
    let answer = find(Some(vanishing.clone()), "gone.txt").unwrap();
    assert!(matches!(answer, LookupAnswer::Vanishing(_)));
    assert_eq!((answer.attributes().ino, answer.attributes().kind, answer.lifetime()), (to_node_id(gone), FileType::RegularFile, Duration::ZERO));
    assert_eq!((answer.attributes().size, answer.attributes().blocks), (0, 0), "of its kind and nothing else");
    assert_eq!(find(None, "gone.txt").err(), Some(Errno::ENOENT), "anyone else is answered from the rows");
    let gone_directory = mount.fixture.make_own_directory("gone-dir").local_item_id;
    mount.remove("gone-dir", ItemKind::Directory).unwrap();
    let vanishing_directory = ItemAnnouncement::Vanished { item: gone_directory, former_place: place_of("gone-dir"), kind: ItemKind::Directory };
    let answer = find(Some(vanishing_directory), "gone-dir").unwrap();
    assert_eq!((answer.attributes().ino, answer.attributes().kind), (to_node_id(gone_directory), FileType::Directory));

    // The name being announced as new is not there yet, though its row is.
    let appearing = ItemAnnouncement::Appeared { item: kept, place: place_of("kept.txt") };
    assert_eq!(find(Some(appearing), "kept.txt").err(), Some(Errno::ENOENT));

    // Any other name, and a file whose content changed: from the rows, as for everyone.
    assert!(matches!(find(Some(vanishing), "kept.txt"), Ok(LookupAnswer::Shown(entry)) if entry.local_item_id() == kept));
    let changed = ItemAnnouncement::ContentChanged { item: kept, place: place_of("kept.txt") };
    assert!(matches!(find(Some(changed), "kept.txt"), Ok(LookupAnswer::Shown(entry)) if entry.attributes.size == 4));
}

/// The kernel's id of the thread of the helper of `bridge`, a child of this process.
fn find_thread_id(bridge: &ItemInotifyBridge) -> u32 {
    let processes = std::fs::read_dir("/proc").unwrap().filter_map(|process| process.unwrap().file_name().to_str()?.parse::<u32>().ok());
    // A process of another test may end meanwhile.
    let mut threads = processes.filter_map(|process| std::fs::read_dir(format!("/proc/{process}/task")).ok()).flatten().filter_map(|thread| thread.ok()?.file_name().to_str()?.parse::<u32>().ok());
    threads.find(|thread_id| bridge.is_own_thread(*thread_id)).expect("the bridge's helper runs")
}

#[test]
fn the_bridges_own_requests_are_answered_from_the_rows_and_make_nothing() {
    let fixture = ItemFixture::new();
    // Over a directory of its own: what it would announce is not made in the folder.
    let announced_in = tempfile::tempdir().unwrap();
    let bridge = Arc::new(ItemInotifyBridge::new(announced_in.path().to_owned()));
    bridge.set_unchecked_directory();
    bridge.start(Arc::clone(&fixture.read_connections), None).unwrap();
    let mount = Requests::over(fixture, Arc::clone(&bridge));
    let its_thread = find_thread_id(&bridge);
    let kept = mount.fixture.make_own_file("kept.txt", b"kept").local_item_id;
    let kept_directory = mount.fixture.make_own_directory("kept").local_item_id;
    let rows_before = mount.fixture.list_items();
    // In a read-only folder too: the bridge announces there as well.
    mount.fixture.access_mode_switch.switch_to_read_only();
    let held = mount.fixture.tree_lock.try_lock().unwrap();

    // mkdir, mknod: the entry the rows have, nothing made.
    let answered = mount.make_as("kept.txt", MadeKind::File, its_thread).unwrap();
    assert_eq!((answered.entry.local_item_id(), answered.fh), (kept, Fh::NOT_OPENED));
    assert_eq!(mount.make_as("none", MadeKind::Directory, its_thread).err(), Some(Errno::ENOENT));
    // unlink, rmdir: done for a name the folder does not show, and nothing removed of one it shows.
    assert_eq!(mount.remove_as("none.txt", ItemKind::File, its_thread), Ok(()));
    assert_eq!(mount.remove_as("kept.txt", ItemKind::File, its_thread), Err(Errno::EROFS));
    // setattr: as getattr.
    let touched = mount.set_time_as(kept, None, 5, its_thread).unwrap();
    assert_eq!((touched.ino, touched.size), (to_node_id(kept), 4));
    assert_ne!(seconds_of(touched.mtime), 5);
    // Of a directory too: the touch a change of its marks is announced by.
    let touched = mount.set_time_as(kept_directory, None, 5, its_thread).unwrap();
    assert_eq!(touched.ino, to_node_id(kept_directory));
    assert_ne!(seconds_of(touched.mtime), 5);
    // lookup, with nothing being announced: from the rows.
    let name = OsString::from("kept.txt");
    assert!(matches!(mount.ask(move |requests| requests.answer_lookup(ROOT, &name, its_thread)), Ok(LookupAnswer::Shown(entry)) if entry.local_item_id() == kept));

    assert_eq!(mount.fixture.write_operation_thread.count_queued_jobs(), 0, "none of it is a job of the write-operation thread");
    drop(held);
    assert_eq!(mount.fixture.list_items(), rows_before);
    assert_eq!(mount.fixture.read_disk_file("kept.txt").as_deref(), Some(&b"kept"[..]));
    assert!(!mount.fixture.disk_path("none").exists());

    // The same requests of a program are refused: the folder is read-only.
    assert_eq!(mount.make("none", MadeKind::Directory).err(), Some(Errno::EROFS));
    bridge.stop();
}

/// What `mkdir -p`, `rm -r`, `mv` and a save by rename go on by: a row the store refuses
/// because the rows changed between the operation's read and its row reaches the program
/// as the errno of the rule, and the disk is as it was.
#[test]
fn a_row_the_store_refuses_reaches_the_reply_with_the_errno_of_its_rule() {
    use k1drive_tree::LocalVersionChange;
    // Once: the operation after the refused one is the program's own.
    let apply = |mount: &Requests, change: LocalVersionChange| {
        let store = mount.fixture.store.clone();
        let change = std::sync::Mutex::new(Some(change));
        mount.write_operations.run_before_row(move || {
            if let Some(change) = crate::panic::lock(&change).take() {
                store.call_blocking(move |store| store.item_store().apply(&change).map(drop)).unwrap();
            }
        });
    };
    let made_at = |directory: LocalItemId, name: &str| LocalVersionChange::Made { kind: ItemKind::Directory, place: ItemPlace { parent_local_item_id: directory, name: name.into() }, content: None, is_name_ignored: false, replaced: None };

    // mkdir of a name another program made meanwhile.
    let mount = Requests::new();
    apply(&mount, made_at(ROOT, "made"));
    assert_eq!(mount.make("made", MadeKind::Directory).err(), Some(Errno::EEXIST));
    assert!(!mount.fixture.disk_path("made").exists(), "what was made on disk is removed again");
    assert!(mount.fixture.access_mode_switch.is_read_write() && crate::panic::lock(&mount.fixture.take_downs).is_empty(), "a refused row asks for no take-down");
    assert!(mount.make("other", MadeKind::Directory).is_ok(), "the next operation is taken: no place change was left open");

    // rmdir of a directory something was made in meanwhile.
    let mount = Requests::new();
    let held = mount.fixture.make_own_directory("held").local_item_id;
    apply(&mount, made_at(held, "inside"));
    assert_eq!(mount.remove("held", ItemKind::Directory).err(), Some(Errno::ENOTEMPTY));
    assert!(mount.fixture.disk_path("held").is_dir(), "the directory is put back");

    // rename of a file that was removed meanwhile.
    let mount = Requests::new();
    let gone = mount.fixture.make_own_file("gone.txt", b"gone").local_item_id;
    apply(&mount, LocalVersionChange::Removed { item: gone });
    assert_eq!(mount.rename("gone.txt", "renamed.txt").err(), Some(Errno::ESTALE));
    assert!(!mount.fixture.disk_path("renamed.txt").exists(), "the entry is moved back");

    // mkdir in a directory that was removed meanwhile.
    let mount = Requests::new();
    let removed = mount.fixture.make_own_directory("removed").local_item_id;
    apply(&mount, LocalVersionChange::Removed { item: removed });
    assert_eq!(mount.make("removed/new", MadeKind::Directory).err(), Some(Errno::ENOENT));
    assert!(!mount.fixture.disk_path("removed/new").exists());

    assert_eq!(mount.fixture.write_rows(|store| store.item_store().list_place_change_records()), [], "the record went with the undo");
}

/// A content source for a download whose item the cloud has another content of by now:
/// a whole fetch is answered with `size` bytes of `b'b'` under a version of their own,
/// `served` of which come before the stream waits for ever.
struct AnotherContentSource {
    size: u64,
    served: usize,
    /// How often it was asked.
    fetches: std::sync::atomic::AtomicUsize,
}

impl AnotherContentSource {
    fn new(size: usize, served: usize) -> Arc<Self> {
        Arc::new(AnotherContentSource { size: size as u64, served, fetches: Default::default() })
    }

    fn count_fetches(&self) -> usize {
        self.fetches.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// A stream that gives `left` bytes of `b'b'` and then waits for ever.
struct HeldStream {
    left: usize,
}

impl tokio::io::AsyncRead for HeldStream {
    fn poll_read(mut self: std::pin::Pin<&mut Self>, _cx: &mut std::task::Context<'_>, buf: &mut tokio::io::ReadBuf<'_>) -> std::task::Poll<std::io::Result<()>> {
        let given = self.left.min(buf.remaining());
        if given == 0 {
            return std::task::Poll::Pending;
        }
        buf.put_slice(&vec![b'b'; given]);
        self.left -= given;
        std::task::Poll::Ready(Ok(()))
    }
}

#[async_trait::async_trait]
impl crate::content_source::source::ContentSource for AnotherContentSource {
    async fn fetch(&self, _item: &k1drive_cloud::CloudItemReference, from: u64, _end: Option<u64>) -> Result<crate::content_source::source::Fetched, crate::content_source::source::SourceError> {
        self.fetches.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let version = crate::content_source::source::Version { content_tag: "c-new".into(), hash: Some("h-new".into()) };
        Ok(crate::content_source::source::Fetched { served_from: from, size: Some(self.size), mtime: std::time::UNIX_EPOCH, version: Some(version), stream: Box::new(HeldStream { left: self.served }) })
    }

    fn content_hasher(&self) -> Box<dyn k1drive_cloud::ContentHasher> {
        Box::new(k1drive_onedrive::quickxor::QuickXor::new())
    }

    fn content_hasher_at(&self, offset: u64) -> Option<Box<dyn k1drive_cloud::ContentHasher>> {
        Some(Box::new(k1drive_onedrive::quickxor::QuickXor::at(offset)))
    }
}

/// A handle opened as one content, the cloud with another content
/// of the same size by now, which no listing said, and the download a read started.
#[test]
fn a_read_through_a_handle_is_never_answered_from_a_download_of_another_content() {
    const SIZE: usize = 3 << 20;
    const SERVED: usize = SIZE - (1 << 19);
    let fixture = ItemFixture::new();
    let bridge = Arc::clone(&fixture.inotify_bridge);
    let mount = Requests::downloading_from(fixture, bridge, AnotherContentSource::new(SIZE, SERVED));
    let row = mount.fixture.show_cloud_file("big.bin", &vec![b'a'; SIZE]);
    let file = row.local_item_id;
    let fh = mount.open_to_read(file).unwrap().fh;

    // The program reads the first MiB as ranges, which makes the whole download due: the
    // whole file is downloaded, and what the cloud answers that download is the other content.
    assert!(mount.read(fh, 0, DOWNLOAD_AFTER as u32).unwrap().iter().all(|byte| *byte == b'a'));
    let key = DownloadKey { item: file, content: local_content(&row) };
    let deadline = Instant::now() + Duration::from_secs(20);
    // Until the download ended, or wrote all the other content it is given.
    while mount.fixture.download_states.is_downloading(file) && mount.fixture.download_states.find_running_download(&key).is_none_or(|running| running.written_up_to < SERVED as u64) {
        assert!(Instant::now() < deadline, "the download neither ended nor wrote what it was given");
        std::thread::sleep(Duration::from_millis(2));
    }

    // A read as `kernel_requests` makes it; what it would fetch as a range is only named.
    let read = |offset: u64| match mount.decide_read(fh, offset, 16) {
        Ok(ReadAnswer::Bytes(bytes)) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Ok(ReadAnswer::Range(range)) => Ok(format!("a range from {}", range.from)),
        Ok(ReadAnswer::WholeDownload(range)) => {
            let requests = Arc::clone(&mount.requests);
            mount.fixture.runtime().block_on(async move { requests.fetch_range_after_download(range).await }).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        }
        Err(errno) => Err(errno),
    };
    assert_eq!(read(0), Err(Errno::ESTALE), "no byte of the other content is answered through the handle");
    assert_eq!(read(1 << 20), Err(Errno::ESTALE));
    assert!(!mount.fixture.download_states.is_downloading(file), "the download ended at its first answer");
    assert_eq!(mount.fixture.read_disk_file("big.bin"), None, "nothing is written under the item's name");
    assert_eq!(mount.row(file).content_presence, ContentPresence::NotOnDisk);
    assert_eq!(mount.row(file).local, row.local, "the row is as it was");
}

#[test]
fn a_due_whole_download_is_not_started_again_while_downloads_end_without_landing() {
    let mount = Requests::new();
    let content = vec![b'a'; 2 << 20];
    let file = mount.fixture.show_cloud_file("big.bin", &content).local_item_id;
    let fh = mount.open_to_read(file).unwrap().fh;
    // Its place is held on disk by what no row says: every download ends at its landing.
    mount.fixture.write_disk_file("big.bin", b"nobody's");
    let count_whole_fetches = || mount.list_fetched_ranges().into_iter().filter(|fetch| fetch.1.is_none()).count();

    assert_eq!(mount.read(fh, 0, DOWNLOAD_AFTER as u32).unwrap().len(), DOWNLOAD_AFTER as usize);
    mount.wait_until_not_downloading(file);
    assert_eq!(count_whole_fetches(), 1, "the due whole download starts");
    for read in 0..5u64 {
        assert_eq!(mount.read(fh, DOWNLOAD_AFTER + read * 4096, 4096).unwrap().len(), 4096);
        mount.wait_until_not_downloading(file);
    }
    assert_eq!(count_whole_fetches(), 1, "the reads that follow start none");
    assert_eq!(mount.fixture.read_disk_file("big.bin").as_deref(), Some(&b"nobody's"[..]));
}

/// Each open counts the bytes read through it, and the reads of separate opens never add
/// up, whether one comes after the other or both are open at once: the count lives as long
/// as its open.
#[test]
fn the_reads_of_separate_opens_of_a_file_do_not_add_up() {
    let mount = Requests::new();
    let file = mount.fixture.show_cloud_file("big.bin", &vec![b'a'; 2 << 20]).local_item_id;
    let count_whole_fetches = || mount.list_fetched_ranges().into_iter().filter(|fetch| fetch.1.is_none()).count();
    // More than half of `download_after` through each: two of them would reach it.
    let more_than_half = DOWNLOAD_AFTER as u32 / 2 + 1;
    let (one, other) = (mount.open_to_read(file).unwrap().fh, mount.open_to_read(file).unwrap().fh);
    assert_eq!(mount.read(one, 0, more_than_half).unwrap().len(), more_than_half as usize);
    assert_eq!(mount.read(other, 0, more_than_half).unwrap().len(), more_than_half as usize);
    mount.release(one);
    let after = mount.open_to_read(file).unwrap().fh;
    assert_eq!(mount.read(after, 0, more_than_half).unwrap().len(), more_than_half as usize);
    mount.wait_until_not_downloading(file);
    assert_eq!((count_whole_fetches(), mount.row(file).content_presence), (0, ContentPresence::NotOnDisk), "no open reached `download_after` by itself");

    // One of them reads on, and reaches it.
    assert_eq!(mount.read(other, more_than_half as u64, more_than_half).unwrap().len(), more_than_half as usize);
    mount.wait_until_on_disk(file);
    assert_eq!(count_whole_fetches(), 1);
}

/// An open reads the content it was opened as, and counts toward that content's whole
/// download alone: once the folder shows a new content, a read through it is refused and
/// counts nothing, and an open of the new content counts from nothing.
#[test]
fn an_open_counts_toward_the_content_it_was_opened_as_alone() {
    let mount = Requests::new();
    let file = mount.fixture.show_cloud_file("big.bin", &vec![b'a'; 2 << 20]).local_item_id;
    let count_whole_fetches = || mount.list_fetched_ranges().into_iter().filter(|fetch| fetch.1.is_none()).count();
    let old = mount.open_to_read(file).unwrap().fh;
    let Ok(ReadAnswer::Range(range)) = mount.decide_read(old, 0, 4096) else { panic!("a range to fetch") };
    assert_eq!(range.download_when_due.content, local_content(&mount.row(file)), "its whole download is of the content opened");
    assert_eq!(mount.read(old, 0, DOWNLOAD_AFTER as u32 - 1).unwrap().len(), DOWNLOAD_AFTER as usize - 1);

    // A listing's step takes the cloud's new content.
    let versions = ItemVersions::of(&mount.fixture.list_cloud_file("big.bin", &vec![b'b'; 2 << 20]));
    assert_eq!(mount.fixture.write_rows(move |store| store.item_store().commit_take_cloud_content(&versions, None)), StepCommitOutcome::Written);
    assert_eq!(mount.read(old, DOWNLOAD_AFTER - 1, 4096).err(), Some(Errno::ESTALE));
    let new = mount.open_to_read(file).unwrap().fh;
    assert_eq!(mount.read(new, 0, 4096).unwrap(), vec![b'b'; 4096]);
    mount.wait_until_not_downloading(file);
    assert_eq!(count_whole_fetches(), 0, "nothing read of the old content counts toward the new one");
}

#[test]
fn a_reader_whose_content_landed_reads_the_backing_file_beside_a_writer_that_opened_since() {
    let mount = Requests::new();
    let file = mount.fixture.show_cloud_file("a.txt", b"0123456789").local_item_id;
    let reader = mount.open_to_read(file).unwrap().fh;
    assert!(matches!(mount.fixture.item_handles.find_file(reader), Some(OpenItemFile::ReadingNotOnDisk { .. })));

    // A program opens the file for writing: it is downloaded, and its row's content is
    // the writer's from here on, with the content the reader opened kept from before.
    let writer = mount.open_to_write(file).unwrap().fh;
    assert!(mount.row(file).content_before_write.is_some());

    assert!(matches!(mount.decide_read(reader, 2, 4), Ok(ReadAnswer::Bytes(bytes)) if bytes == b"2345"), "{:?}", mount.decide_read(reader, 2, 4));
    assert!(matches!(mount.fixture.item_handles.find_file(reader), Some(OpenItemFile::ReadingBackingFile { item, .. }) if item == file), "the handle goes on from the backing file");
    mount.release(writer);
}

/// What a [`ScriptedDownloadSource`] answers a fetch with, where the test says so.
#[derive(Clone, Copy)]
enum ScriptedAnswer {
    /// `SourceError::NotFound`: the cloud says it has no such item.
    NoSuchItem,
    /// The true bytes, said to be of another version.
    AnotherVersion,
    /// As many bytes of `b'b'`, said to be of the version the true bytes are of.
    OtherBytesOfSameVersion,
}

/// A content source for downloads that answers its first fetch as the test says and every
/// later one as the fixture's source does — or, when the test holds them, not before the
/// test lets them go, and then as it says.
struct ScriptedDownloadSource {
    inner: Arc<dyn crate::content_source::source::ContentSource>,
    first: std::sync::Mutex<Option<ScriptedAnswer>>,
    /// A later fetch takes one permit and gives none back: the test hands them out.
    later_fetches: tokio::sync::Semaphore,
    /// What a later fetch is answered with; `None`: as the fixture's source does.
    later: std::sync::Mutex<Option<ScriptedAnswer>>,
    fetches: std::sync::atomic::AtomicUsize,
}

impl ScriptedDownloadSource {
    fn new(fixture: &ItemFixture, first: ScriptedAnswer, holds_later_fetches: bool) -> Arc<Self> {
        let source = ScriptedDownloadSource { inner: fixture.content_source(), first: std::sync::Mutex::new(Some(first)), later_fetches: tokio::sync::Semaphore::new(0), later: Default::default(), fetches: Default::default() };
        if !holds_later_fetches {
            source.let_later_fetches_go(None);
        }
        Arc::new(source)
    }

    /// Every later fetch is answered from now on, with `answer`.
    fn let_later_fetches_go(&self, answer: Option<ScriptedAnswer>) {
        *self.later.lock().unwrap() = answer;
        self.later_fetches.add_permits(1 << 20);
    }

    fn count_fetches(&self) -> usize {
        self.fetches.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl crate::content_source::source::ContentSource for ScriptedDownloadSource {
    async fn fetch(&self, item: &k1drive_cloud::CloudItemReference, from: u64, end: Option<u64>) -> Result<crate::content_source::source::Fetched, crate::content_source::source::SourceError> {
        let item_id = item.item_id.as_str();
        use crate::content_source::source::{Fetched, SourceError, Version};
        let first = self.first.lock().unwrap().take();
        self.fetches.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let scripted = match first {
            Some(first) => Some(first),
            None => {
                self.later_fetches.acquire().await.expect("the gate is never closed").forget();
                *self.later.lock().unwrap()
            }
        };
        match scripted {
            Some(ScriptedAnswer::NoSuchItem) => Err(SourceError::NotFound(format!("the test said {item_id} is gone, once"))),
            Some(ScriptedAnswer::AnotherVersion) => {
                let fetched = self.inner.fetch(item, from, end).await?;
                Ok(Fetched { version: Some(Version { content_tag: "c-new".into(), hash: Some("h-new".into()) }), ..fetched })
            }
            Some(ScriptedAnswer::OtherBytesOfSameVersion) => {
                let fetched = self.inner.fetch(item, from, end).await?;
                let other = vec![b'b'; (fetched.size.expect("the fixture's source tells a size") - fetched.served_from) as usize];
                Ok(Fetched { stream: Box::new(std::io::Cursor::new(other)), ..fetched })
            }
            None => self.inner.fetch(item, from, end).await,
        }
    }

    fn content_hasher(&self) -> Box<dyn k1drive_cloud::ContentHasher> {
        Box::new(k1drive_onedrive::quickxor::QuickXor::new())
    }

    fn content_hasher_at(&self, offset: u64) -> Option<Box<dyn k1drive_cloud::ContentHasher>> {
        Some(Box::new(k1drive_onedrive::quickxor::QuickXor::at(offset)))
    }
}

/// With an answer that states another version: one answer
/// of the cloud disagrees with the row, every later one agrees, and no listing changes
/// the row.
#[test]
fn a_read_of_a_content_cloud_answered_with_another_once_asks_anew_and_succeeds() {
    const SIZE: usize = 2 << 20;
    let fixture = ItemFixture::new();
    let source = ScriptedDownloadSource::new(&fixture, ScriptedAnswer::AnotherVersion, false);
    let bridge = Arc::clone(&fixture.inotify_bridge);
    let mount = Requests::downloading_from(fixture, bridge, Arc::clone(&source) as Arc<dyn crate::content_source::source::ContentSource>);
    let row = mount.fixture.show_cloud_file("big.bin", &vec![b'a'; SIZE]);
    let file = row.local_item_id;
    let key = DownloadKey { item: file, content: local_content(&row) };
    let fh = mount.open_to_read(file).unwrap().fh;

    // The first MiB as ranges make the whole download due; it starts, and its one answer
    // states another content.
    assert!(mount.read(fh, 0, DOWNLOAD_AFTER as u32).unwrap().iter().all(|byte| *byte == b'a'));
    mount.wait_until_not_downloading(file);
    assert!(mount.fixture.download_states.is_another_content(&key), "what that one answer stated is remembered");
    assert_eq!(source.count_fetches(), 1);

    // Through the same handle: the read asks the cloud anew, which states the asked
    // content now.
    let all_a = |read: Result<Vec<u8>, Errno>| read.map(|bytes| bytes.len() == 16 && bytes.iter().all(|byte| *byte == b'a'));
    let ranges = mount.list_fetched_ranges().len();
    assert_eq!(all_a(mount.read(fh, 0, 16)), Ok(true));
    assert_eq!(source.count_fetches(), 2, "one asking");
    assert!(!mount.fixture.download_states.is_another_content(&key), "nothing is remembered of an answer OneDrive took back");
    // What that read cost beside the download: its own range, asked once the content landed.
    assert_eq!(mount.list_fetched_ranges().len(), ranges + 2, "the whole fetch of the download, and the read's range");
    assert_eq!(mount.list_fetched_ranges().last(), Some(&(0, Some(16))));
    assert_eq!(all_a(mount.read(fh, 1 << 20, 16)), Ok(true));
    assert_eq!(all_a(mount.read(fh, (SIZE - 16) as u64, 16)), Ok(true));
    assert!(matches!(mount.fixture.item_handles.find_file(fh), Some(OpenItemFile::ReadingBackingFile { .. })), "the handle goes on from the backing file");
    assert_eq!(mount.list_fetched_ranges().len(), ranges + 2, "and asks OneDrive nothing more");
    // And through a new open.
    let new_fh = mount.open_to_read(file).unwrap().fh;
    for offset in [0, 1 << 20, (SIZE - 16) as u64] {
        assert_eq!(all_a(mount.read(new_fh, offset, 16)), Ok(true), "a new open, at {offset}");
    }
    assert_eq!(source.count_fetches(), 2, "the content landed: nothing more is asked");
    assert_eq!(mount.row(file).content_presence, ContentPresence::OnDisk);
    assert_eq!(mount.fixture.read_disk_file("big.bin").map(|bytes| bytes.len()), Some(SIZE));
}

/// The opposite: the cloud keeps stating another content, and no listing says so.
#[test]
fn every_read_is_stale_and_costs_one_asking_while_cloud_states_another_content() {
    const SIZE: usize = 2 << 20;
    let fixture = ItemFixture::new();
    let bridge = Arc::clone(&fixture.inotify_bridge);
    let source = AnotherContentSource::new(SIZE, SIZE);
    let mount = Requests::downloading_from(fixture, bridge, Arc::clone(&source) as Arc<dyn crate::content_source::source::ContentSource>);
    let row = mount.fixture.show_cloud_file("big.bin", &vec![b'a'; SIZE]);
    let file = row.local_item_id;
    let key = DownloadKey { item: file, content: local_content(&row) };
    let fh = mount.open_to_read(file).unwrap().fh;
    assert_eq!(mount.read(fh, 0, DOWNLOAD_AFTER as u32).map(|bytes| bytes.len()), Ok(DOWNLOAD_AFTER as usize));
    mount.wait_until_not_downloading(file);
    assert_eq!(source.count_fetches(), 1, "the whole download that was due");
    let ranges = mount.list_fetched_ranges().len();

    for (read, offset) in [0u64, 1 << 20, (SIZE - 16) as u64].into_iter().enumerate() {
        assert_eq!(mount.read(fh, offset, 16).err(), Some(Errno::ESTALE), "the same handle, at {offset}");
        assert_eq!(source.count_fetches(), 2 + read, "each read asks OneDrive once");
        assert!(mount.fixture.download_states.is_another_content(&key), "and what it stated is remembered again");
    }
    let new_fh = mount.open_to_read(file).expect("an open asks nothing").fh;
    assert_eq!(mount.read(new_fh, 0, 16).err(), Some(Errno::ESTALE), "a new open");
    assert_eq!(source.count_fetches(), 5);
    // A read at the end asks nothing of anybody.
    assert_eq!(mount.read(fh, SIZE as u64, 16), Ok(Vec::new()));
    assert_eq!(source.count_fetches(), 5);
    assert_eq!(mount.list_fetched_ranges().len(), ranges, "no range is asked of OneDrive for such a content");
    assert!(!mount.fixture.download_states.is_downloading(file));
    assert_eq!(mount.row(file).local, row.local, "the row is as it was");
    assert_eq!(mount.fixture.read_disk_file("big.bin"), None);
}

/// One "no such item" to the download a read started,
/// everything after it answered truly.
#[test]
fn a_read_of_an_item_cloud_did_not_have_once_goes_on_as_ranges() {
    const SIZE: usize = 2 << 20;
    let fixture = ItemFixture::new();
    let source = ScriptedDownloadSource::new(&fixture, ScriptedAnswer::NoSuchItem, false);
    let bridge = Arc::clone(&fixture.inotify_bridge);
    let mount = Requests::downloading_from(fixture, bridge, Arc::clone(&source) as Arc<dyn crate::content_source::source::ContentSource>);
    let row = mount.fixture.show_cloud_file("big.bin", &vec![b'a'; SIZE]);
    let file = row.local_item_id;
    let fh = mount.open_to_read(file).unwrap().fh;
    assert_eq!(mount.read(fh, 0, DOWNLOAD_AFTER as u32).map(|bytes| bytes.len()), Ok(DOWNLOAD_AFTER as usize));
    mount.wait_until_not_downloading(file);
    assert_eq!(source.count_fetches(), 1);

    assert!(!mount.fixture.download_states.is_another_content(&DownloadKey { item: file, content: local_content(&row) }), "\"no such item\" states no other content");
    for offset in [0u64, 4096, 8192] {
        assert!(matches!(mount.decide_read(fh, offset, 4096), Ok(ReadAnswer::Range(_))), "the same handle reads on as ranges, at {offset}");
        assert_eq!(mount.read(fh, offset, 4096).map(|bytes| bytes.len()), Ok(4096));
    }
    let new_fh = mount.open_to_read(file).unwrap().fh;
    assert_eq!(mount.read(new_fh, 0, 4096).map(|bytes| bytes.len()), Ok(4096), "a new open");
}

/// The answer states the asked version and its bytes are
/// another content's; the download finds that by the hash and starts over, and its
/// second fetch is not answered.
#[test]
fn a_read_is_not_answered_from_a_downloads_file_once_its_bytes_failed_the_hash() {
    const SIZE: usize = 3 << 20;
    let fixture = ItemFixture::new();
    let source = ScriptedDownloadSource::new(&fixture, ScriptedAnswer::OtherBytesOfSameVersion, true);
    let bridge = Arc::clone(&fixture.inotify_bridge);
    let mount = Requests::downloading_from(fixture, bridge, Arc::clone(&source) as Arc<dyn crate::content_source::source::ContentSource>);
    let row = mount.fixture.show_cloud_file("big.bin", &vec![b'a'; SIZE]);
    let file = row.local_item_id;
    let key = DownloadKey { item: file, content: local_content(&row) };
    let fh = mount.open_to_read(file).unwrap().fh;
    assert!(mount.read(fh, 0, DOWNLOAD_AFTER as u32).unwrap().iter().all(|byte| *byte == b'a'));
    // The download wrote the whole answer, found its hash wrong and asked once more.
    let deadline = Instant::now() + Duration::from_secs(20);
    while source.count_fetches() < 2 {
        assert!(Instant::now() < deadline, "the download did not start over");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(mount.fixture.download_states.is_downloading(file), "it runs: its second fetch is held");

    let read = |offset: u64| match mount.decide_read(fh, offset, 16) {
        Ok(ReadAnswer::Bytes(bytes)) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Ok(ReadAnswer::Range(range)) => Ok(format!("a range from {}", range.from)),
        Ok(ReadAnswer::WholeDownload(range)) => Ok(format!("a whole download, then a range from {}", range.from)),
        Err(errno) => Err(errno),
    };
    assert_eq!(read(0), Ok("a range from 0".into()), "nothing below the old mark is answered from the file");
    assert_eq!(read(1 << 20), Ok("a range from 1048576".into()));
    assert_eq!(mount.fixture.download_states.find_running_download(&key).map(|running| running.written_up_to), Some(0), "the mark is 0 from the moment the mismatch was found");
}

/// A content is remembered as another one, read A asks for
/// the whole download, and the cloud has not answered it when reads B and C come.
fn read_a_remembered_content_while_its_download_has_no_answer(agrees: bool) {
    const SIZE: usize = 2 << 20;
    let fixture = ItemFixture::new();
    let source = ScriptedDownloadSource::new(&fixture, ScriptedAnswer::AnotherVersion, true);
    let bridge = Arc::clone(&fixture.inotify_bridge);
    let mount = Requests::downloading_from(fixture, bridge, Arc::clone(&source) as Arc<dyn crate::content_source::source::ContentSource>);
    let row = mount.fixture.show_cloud_file("big.bin", &vec![b'a'; SIZE]);
    let file = row.local_item_id;
    let key = DownloadKey { item: file, content: local_content(&row) };
    let fh = mount.open_to_read(file).unwrap().fh;
    assert!(mount.read(fh, 0, DOWNLOAD_AFTER as u32).unwrap().iter().all(|byte| *byte == b'a'));
    mount.wait_until_not_downloading(file);
    assert!(mount.fixture.download_states.is_another_content(&key), "remembered after the first download");
    let fetched_before = mount.list_fetched_ranges();

    // What a read is decided as, and the rest of it running on the runtime.
    let read = |fh: Fh, offset: u64| match mount.decide_read(fh, offset, 16) {
        Ok(ReadAnswer::WholeDownload(range)) => {
            let requests = Arc::clone(&mount.requests);
            ("a whole download", Some(mount.fixture.runtime().spawn(async move { requests.fetch_range_after_download(range).await })))
        }
        Ok(ReadAnswer::Range(_)) => ("a range", None),
        Ok(ReadAnswer::Bytes(_)) => ("bytes", None),
        Err(_) => ("an error", None),
    };
    let wait_until = |what: &str, is_so: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !is_so() {
            assert!(Instant::now() < deadline, "waited too long for: {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    };

    let (decided, read_a) = read(fh, 0);
    assert_eq!(decided, "a whole download", "read A");
    wait_until("the fetch of read A's download", &|| source.count_fetches() == 2);
    let (decided, read_b) = read(fh, 4096);
    assert_eq!(decided, "a whole download", "read B, through the same handle, while OneDrive has not answered");
    let new_fh = mount.open_to_read(file).expect("an open asks nothing").fh;
    let (decided, read_c) = read(new_fh, 1 << 20);
    assert_eq!(decided, "a whole download", "read C, through a new open");
    wait_until("reads B and C joining the download", &|| mount.fixture.download_states.count_waiters(&key) == 3);
    assert!(mount.fixture.download_states.is_another_content(&key), "remembered until OneDrive has answered");
    assert_eq!(source.count_fetches(), 2, "one download for the three");
    assert_eq!(mount.list_fetched_ranges(), fetched_before, "nothing is asked of OneDrive meanwhile but that download");

    source.let_later_fetches_go((!agrees).then_some(ScriptedAnswer::AnotherVersion));
    let answers: Vec<Result<Vec<u8>, Errno>> = [read_a, read_b, read_c]
        .into_iter()
        .map(|read| mount.fixture.runtime().block_on(async { tokio::time::timeout(Duration::from_secs(20), read.expect("a read that runs")).await }).expect("the read is answered").expect("the read ran"))
        .collect();
    assert_eq!(source.count_fetches(), 2);
    assert_eq!(mount.fixture.download_states.is_another_content(&key), !agrees);
    if agrees {
        assert_eq!(answers, vec![Ok(vec![b'a'; 16]); 3], "OneDrive stated the asked content: all three are answered");
    } else {
        assert_eq!(answers, vec![Err(Errno::ESTALE); 3], "OneDrive stated another content again: all three are stale");
        let count_ranges = |fetched: &[(u64, Option<u64>)]| fetched.iter().filter(|(_, end)| end.is_some()).count();
        assert_eq!(count_ranges(&mount.list_fetched_ranges()), count_ranges(&fetched_before), "and no range was asked of OneDrive for them");
    }
}

#[test]
fn reads_of_a_remembered_content_join_its_download_until_cloud_has_answered() {
    read_a_remembered_content_while_its_download_has_no_answer(true);
    read_a_remembered_content_while_its_download_has_no_answer(false);
}

#[test]
fn without_a_network_a_file_not_on_disk_is_refused_at_its_open_and_the_rest_is_answered() {
    let mount = Requests::new();
    let on_disk = mount.fixture.show_cloud_file("here.txt", b"0123456789").local_item_id;
    let fh = mount.open_to_read(on_disk).unwrap().fh;
    assert_eq!(mount.read(fh, 0, 100).unwrap(), b"0123456789");
    mount.wait_until_on_disk(on_disk);
    let file = mount.fixture.show_cloud_file("away.pdf", b"abcdefghij").local_item_id;
    let fetched = mount.list_fetched_ranges().len();

    // No connection can be made: the cloud is asked one short question, and its answer kept.
    mount.fixture.refuse_content(file, Some(ContentRefusal::Transient));
    mount.fixture.network.set_said_gone(true);
    let no_network = Errno::from_i32(libc::ENETUNREACH);
    assert_eq!(mount.open_to_read(file).err(), Some(no_network));
    assert_eq!(mount.open_to_write(file).err(), Some(no_network));
    assert_eq!(mount.truncate(file, None, 3).err(), Some(no_network));
    assert_eq!(mount.list_fetched_ranges()[fetched..], [(0, Some(1))], "one byte was asked for, once");
    // What is here goes on.
    assert_eq!(mount.getattr(file, None).unwrap().size, 10);
    assert!(mount.open_to_write(on_disk).is_ok());
    let fh = mount.open_to_read(on_disk).unwrap().fh;
    assert_eq!(mount.read(fh, 2, 4).unwrap(), b"2345", "a file whose content is on this computer");

    // A server reached by a route NetworkManager does not manage: asked again once it says
    // something new, it answers, and the file is opened.
    mount.fixture.refuse_content(file, None);
    mount.fixture.network.set_said_gone(false);
    mount.fixture.network.set_said_gone(true);
    let fh = mount.open_to_read(file).unwrap().fh;
    assert_eq!(mount.read(fh, 0, 4).unwrap(), b"abcd", "the server answers");
    mount.fixture.network.set_said_gone(false);
    let fh = mount.open_to_read(file).unwrap().fh;
    assert_eq!(mount.read(fh, 0, 4).unwrap(), b"abcd", "the network is back");
    mount.fixture.network.set_said_gone(true);
    assert_eq!(mount.truncate(file, None, 0).unwrap().size, 0, "cut to nothing, it needs no content");
}

#[test]
fn while_cloud_asks_to_wait_what_needs_its_content_fails_at_once_and_the_rest_is_answered() {
    let mount = Requests::new();
    let on_disk = mount.fixture.show_cloud_file("here.txt", b"0123456789").local_item_id;
    let fh_on_disk = mount.open_to_read(on_disk).unwrap().fh;
    assert_eq!(mount.read(fh_on_disk, 0, 100).unwrap(), b"0123456789");
    mount.wait_until_on_disk(on_disk);
    let file = mount.fixture.show_cloud_file("away.xlsx", b"abcdefghij").local_item_id;
    let fetched = mount.list_fetched_ranges().len();

    let fh = mount.open_to_read(file).unwrap().fh;
    mount.fixture.start_throttle_wait(300);
    let again = Errno::from_i32(THROTTLE_WAIT_ERRNO);
    // An open for reading is refused: its errno reaches the program as it is. A handle
    // opened before the wait is refused at its read.
    assert_eq!(mount.open_to_read(file).err(), Some(again));
    assert_eq!(mount.read(fh, 0, 4).err(), Some(again));
    assert_eq!(mount.open_to_write(file).err(), Some(again));
    assert_eq!(mount.truncate(file, None, 3).err(), Some(again));
    assert_eq!(mount.list_fetched_ranges().len(), fetched, "OneDrive was asked nothing");
    assert_eq!(mount.fixture.sync_state.get().transfers.retry_after_refusal, mount.fixture.folder().join("away.xlsx").display().to_string(), "the first file refused is the wait's");
    // What the store and the disk answer is answered as always.
    assert_eq!(mount.getattr(file, None).unwrap().size, 10);
    assert!(mount.lookup(ROOT, "away.xlsx").is_ok());
    assert_eq!(mount.read(fh_on_disk, 2, 4).unwrap(), b"2345", "a file whose content is on this computer");
    assert_eq!(mount.truncate(file, None, 0).unwrap().size, 0, "cut to nothing, it needs no content");

    // After the wait the same read is answered.
    mount.fixture.start_throttle_wait(0);
    let other = mount.fixture.show_cloud_file("later.txt", b"klmnopqrst").local_item_id;
    let fh = mount.open_to_read(other).unwrap().fh;
    assert_eq!(mount.read(fh, 0, 4).unwrap(), b"klmn");
}
