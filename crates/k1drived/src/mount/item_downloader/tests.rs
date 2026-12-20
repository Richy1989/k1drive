use std::collections::{BTreeSet, VecDeque};
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use k1drive_tree::{ContentHash, ContentPresence, Item, ItemPlace, LocalVersionChange};

use super::download_source::{decide_answer_use, decide_refusal, find_gravest_refusal, AnswerUse};
use super::*;
use crate::sync_parts::running_steps::{RunningStep, StepClass, WithdrawalCause};
use crate::mount::item_fixture::ItemFixture;
use crate::content_source::source::{Fetched, SourceError};
use crate::status::transfer_ends::{Direction, TransferEnd};
use crate::status::transfers::Transfer;

/// The wait of an account the cloud asked nothing of.
fn no_throttle_wait() -> crate::status::throttle_wait::ThrottleWait {
    crate::status::throttle_wait::ThrottleWait::new(crate::status::snapshot::SyncStateHandle::new(Default::default()))
}

/// A content source the test holds: it answers through the fixture's, when the test lets
/// it, or what the test says it refuses.
struct HeldSource {
    inner: Arc<dyn ContentSource>,
    /// A fetch takes one permit and gives none back: the test hands them out.
    gate: tokio::sync::Semaphore,
    refusal: Mutex<Option<fn() -> SourceError>>,
}

impl HeldSource {
    fn held(fixture: &ItemFixture) -> Arc<Self> {
        Arc::new(HeldSource { inner: fixture.content_source(), gate: tokio::sync::Semaphore::new(0), refusal: Mutex::new(None) })
    }

    fn open(fixture: &ItemFixture) -> Arc<Self> {
        let source = Self::held(fixture);
        source.let_go();
        source
    }

    /// Every fetch is answered from now on.
    fn let_go(&self) {
        self.gate.add_permits(1 << 20);
    }

    fn refuse(&self, refusal: Option<fn() -> SourceError>) {
        *self.refusal.lock().unwrap() = refusal;
    }
}

#[async_trait::async_trait]
impl ContentSource for HeldSource {
    async fn fetch(&self, item: &k1drive_cloud::CloudItemReference, from: u64, end: Option<u64>) -> Result<Fetched, SourceError> {
        self.gate.acquire().await.expect("the gate is never closed").forget();
        let refusal = *self.refusal.lock().unwrap();
        match refusal {
            Some(refusal) => Err(refusal()),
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

fn make_downloader(fixture: &ItemFixture, source: &Arc<HeldSource>) -> Arc<ItemDownloader> {
    make_downloader_and_landing(fixture, source).0
}

fn make_downloader_and_landing(fixture: &ItemFixture, source: &Arc<HeldSource>) -> (Arc<ItemDownloader>, Arc<ItemDownloadLanding>) {
    make_downloader_from(fixture, Arc::clone(source) as Arc<dyn ContentSource>)
}

fn make_downloader_from(fixture: &ItemFixture, source: Arc<dyn ContentSource>) -> (Arc<ItemDownloader>, Arc<ItemDownloadLanding>) {
    make_downloader_reporting_to(fixture, source, Report::nowhere())
}

/// A report whose activity keeps the events of the fixture's folder.
fn make_report(fixture: &ItemFixture) -> Report {
    let mut snapshot = crate::status::snapshot::SyncSnapshot::default();
    snapshot.folder.root_path = fixture.folder().display().to_string();
    Report { activity: Arc::new(activity::Activity::new(crate::status::snapshot::SyncStateHandle::new(snapshot))), ..Report::nowhere() }
}

fn make_downloader_reporting_to(fixture: &ItemFixture, source: Arc<dyn ContentSource>, report: Report) -> (Arc<ItemDownloader>, Arc<ItemDownloadLanding>) {
    let landing = Arc::new(ItemDownloadLanding::new(Arc::clone(&fixture.recorded_place_changes), fixture.store.clone()));
    let downloader = Arc::new(ItemDownloader::new(
        Arc::clone(&fixture.backing_directory),
        Arc::clone(&fixture.download_states),
        Arc::clone(&fixture.directories_with_downloads),
        Arc::clone(&landing),
        Arc::clone(&fixture.running_steps),
        Arc::clone(&fixture.sync_plan_wake),
        Arc::clone(&fixture.inotify_bridge),
        Arc::clone(&fixture.write_operation_thread),
        source,
        Arc::clone(&fixture.pool),
        Arc::clone(&fixture.split_download_share),
        report,
        fixture.folder(),
        fixture.runtime(),
    ));
    (downloader, landing)
}

fn to_download(row: &Item) -> ItemToDownload {
    ItemToDownload { item: row.local_item_id, cloud_item: row.cloud_item.clone().expect("an item of OneDrive"), content: row.local.as_ref().and_then(|local| local.content.clone()).expect("a file the folder shows") }
}

fn key_of(row: &Item) -> DownloadKey {
    let file = to_download(row);
    DownloadKey { item: file.item, content: file.content }
}

/// Asks for a download of `row` and gives what its waiter will hear.
fn ask(downloader: &Arc<ItemDownloader>, row: &Item, asker: DownloadAsker) -> oneshot::Receiver<Result<(), i32>> {
    let (waiter, heard) = oneshot::channel();
    downloader.download(to_download(row), asker, Some(waiter));
    heard
}

fn hear(heard: oneshot::Receiver<Result<(), i32>>) -> Result<(), i32> {
    heard.blocking_recv().expect("the waiter is answered")
}

/// What the waiter hears within five seconds; `None` when nothing answers it by then.
fn hear_soon(fixture: &ItemFixture, heard: oneshot::Receiver<Result<(), i32>>) -> Option<Result<(), i32>> {
    fixture.runtime().block_on(async { tokio::time::timeout(Duration::from_secs(5), heard).await.ok().map(|heard| heard.expect("the waiter is answered")) })
}

/// A content source that answers what the test queued, an answer per fetch, and keeps
/// what it was asked.
#[derive(Default)]
struct QueuedSource {
    answers: Mutex<VecDeque<Result<QueuedAnswer, SourceError>>>,
    fetches: Mutex<Vec<(u64, Option<u64>)>>,
}

/// One answer: the item's size and version, where the stream starts, and its bytes.
struct QueuedAnswer {
    /// `None`: the answer tells no size.
    size: Option<u64>,
    version: Option<Version>,
    served_from: u64,
    bytes: Vec<u8>,
}

impl QueuedSource {
    fn queue(&self, answer: Result<QueuedAnswer, SourceError>) {
        self.answers.lock().unwrap().push_back(answer);
    }

    /// The whole of `content` from `served_from` on, as the content the cloud would tell
    /// for these bytes.
    fn queue_content(&self, content: &[u8], served_from: u64) {
        self.queue(Ok(QueuedAnswer { size: Some(content.len() as u64), version: Some(version_of(content)), served_from, bytes: content[served_from as usize..].to_vec() }));
    }
}

#[async_trait::async_trait]
impl ContentSource for QueuedSource {
    async fn fetch(&self, _item: &k1drive_cloud::CloudItemReference, from: u64, end: Option<u64>) -> Result<Fetched, SourceError> {
        self.fetches.lock().unwrap().push((from, end));
        let answer = self.answers.lock().unwrap().pop_front().expect("an answer the test queued")?;
        Ok(Fetched { served_from: answer.served_from, size: answer.size, mtime: SystemTime::UNIX_EPOCH, version: answer.version, stream: Box::new(std::io::Cursor::new(answer.bytes)) })
    }

    fn content_hasher(&self) -> Box<dyn k1drive_cloud::ContentHasher> {
        Box::new(k1drive_onedrive::quickxor::QuickXor::new())
    }

    fn content_hasher_at(&self, offset: u64) -> Option<Box<dyn k1drive_cloud::ContentHasher>> {
        Some(Box::new(k1drive_onedrive::quickxor::QuickXor::at(offset)))
    }
}

/// Download states of its own with one download of `asked` that runs, for a source that
/// is tested without a downloader.
fn start_download_alone(asked: &ContentVersion) -> (ItemDownloadStates, DownloadRun) {
    let download_states = ItemDownloadStates::new();
    match download_states.start_or_join(&DownloadKey { item: LocalItemId::new(5), content: asked.clone() }, &DownloadAsker::Read, None) {
        ItemDownloadStart::Started { run, .. } => (download_states, run),
        ItemDownloadStart::Joined | ItemDownloadStart::Stopped => panic!("no download of it runs"),
    }
}

/// The version the cloud tells for `content`, as the fixture's source says it.
fn version_of(content: &[u8]) -> Version {
    Version { content_tag: format!("c-{}", crate::fake_onedrive::qx(content)).into(), hash: Some(crate::fake_onedrive::qx(content).into()) }
}

/// Runs a future that waits for nothing but its own lines.
fn run<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread().build().expect("a runtime").block_on(future)
}

async fn read_whole(fetched: Fetched) -> Vec<u8> {
    use tokio::io::AsyncReadExt;
    let (mut stream, mut bytes) = (fetched.stream, Vec::new());
    stream.read_to_end(&mut bytes).await.expect("the stream is read");
    bytes
}

/// Waits until `is_so` answers yes: for what a task of the runtime does by itself.
fn wait_until(what: &str, is_so: impl Fn() -> bool) {
    let began = Instant::now();
    while !is_so() {
        assert!(began.elapsed() < Duration::from_secs(20), "waited too long for: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Waits until the download of `row` holds its file: it waits for the source from then on.
fn wait_until_it_writes(fixture: &ItemFixture, row: &Item) -> u64 {
    let key = key_of(row);
    wait_until("the download has its file", || fixture.download_states.find_running_download(&key).is_some());
    fixture.download_states.find_running_download(&key).expect("the running download").file.metadata().expect("its file").ino()
}

/// The plan's step of the download of `row`, which a pin holds for: the plan downloads
/// no other file.
fn begin_download_step(fixture: &ItemFixture, row: &Item) {
    let item = row.local_item_id;
    fixture.write_rows(move |store| store.item_store().set_item_pin(item, true));
    assert!(fixture.running_steps.begin(RunningStep { id: 0, class: StepClass::Download, item, other_items: Vec::new(), destination: None, sent: 0, total: 0 }));
}

fn presence_of(fixture: &ItemFixture, row: &Item) -> ContentPresence {
    fixture.find_item(row.local_item_id).expect("the row").content_presence
}

fn plan_pin(row: &Item) -> DownloadAsker {
    DownloadAsker::PlanPin { planned_from: ItemVersions::of(row) }
}

#[test]
fn the_pools_class_is_open_for_every_asker_but_the_plans_pin() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("a.txt", b"a");
    assert_eq!(decide_pool_class(&DownloadAsker::Read), Class::Open);
    assert_eq!(decide_pool_class(&DownloadAsker::OpenForWriting), Class::Open);
    assert_eq!(decide_pool_class(&DownloadAsker::FilesInterface), Class::Open);
    assert_eq!(decide_pool_class(&plan_pin(&shown)), Class::Download);
}

#[test]
fn a_refusal_of_the_source_is_typed_by_what_the_plans_task_does_about_it() {
    let wait = Duration::from_secs(30);
    assert_eq!(decide_refusal(&SourceError::SignedOut("401".into())), DownloadRefusal::SignedOut);
    assert_eq!(decide_refusal(&SourceError::Throttled { detail: "429".into(), retry_after: Some(wait) }), DownloadRefusal::Throttled { retry_after: Some(wait) });
    assert_eq!(decide_refusal(&SourceError::NotFound("404".into())), DownloadRefusal::ItemGone, "\"no such item\" states no other content");
    assert_eq!(decide_refusal(&SourceError::AnotherContent("another content".into())), DownloadRefusal::AnotherContent);
    assert_eq!(decide_refusal(&SourceError::Transient("no network".into())), DownloadRefusal::Transient { detail: "no network".into() });

    // A download that failed is answered by what the source last refused, and else by its errno.
    assert_eq!(decide_fetch_end(libc::EIO, Some(DownloadRefusal::SignedOut)), Err(DownloadRefusal::SignedOut));
    assert_eq!(decide_fetch_end(libc::ENOSPC, None), Ok(ItemLandingOutcome::Failed { errno: libc::ENOSPC }));

    // What a waiter hears.
    let landed = ItemLandingOutcome::Landed { place: k1drive_tree::ItemPlace { parent_local_item_id: LocalItemId::ROOT, name: "a".into() }, path: "a".into() };
    assert_eq!(decide_waiters_answer(&Ok(landed)), Ok(()));
    assert_eq!(decide_waiters_answer(&Ok(ItemLandingOutcome::RowsChanged)), Err(libc::ESTALE));
    assert_eq!(decide_waiters_answer(&Err(DownloadRefusal::ItemGone)), Err(libc::ESTALE));
    assert_eq!(decide_waiters_answer(&Err(DownloadRefusal::AnotherContent)), Err(libc::ESTALE));
    assert_eq!(decide_waiters_answer(&Ok(ItemLandingOutcome::PlaceHeld { path: "a".into() })), Err(libc::EEXIST));
    assert_eq!(decide_waiters_answer(&Ok(ItemLandingOutcome::Failed { errno: libc::ENOSPC })), Err(libc::ENOSPC));
    assert_eq!(decide_waiters_answer(&Err(DownloadRefusal::Throttled { retry_after: None })), Err(THROTTLE_WAIT_ERRNO));
    assert_eq!(THROTTLE_WAIT_ERRNO, libc::EAGAIN);
    for end in [Ok(ItemLandingOutcome::StepStopped), Err(DownloadRefusal::SignedOut), Err(DownloadRefusal::Transient { detail: String::new() })] {
        assert_eq!(decide_waiters_answer(&end), Err(libc::EIO), "{end:?}");
    }

    // What the plan's step is answered when it joined somebody else's download.
    assert_eq!(decide_joined_end(Ok(())), Ok(ItemLandingOutcome::RowsChanged));
    assert_eq!(decide_joined_end(Err(libc::ESTALE)), Ok(ItemLandingOutcome::RowsChanged));
    assert_eq!(decide_joined_end(Err(libc::EEXIST)), Ok(ItemLandingOutcome::PlaceHeld { path: PathBuf::new() }));
    assert!(matches!(decide_joined_end(Err(libc::EIO)), Err(DownloadRefusal::Transient { .. })));
}

/// How a download ended, for `Transfers.DownloadEnded` and the `failed` event: why, by the
/// end alone; the outcome by the end and by whether a program waits for it.
#[test]
fn a_download_ends_by_what_came_of_it_and_who_asked_case_by_case() {
    use k1drive_dbus::{DownloadFailure, TransferOutcome};
    let landed: DownloadEnd = Ok(ItemLandingOutcome::Landed { place: ItemPlace { parent_local_item_id: LocalItemId::ROOT, name: "a".into() }, path: "a".into() });
    assert_eq!(decide_download_failure(&landed), None);
    assert_eq!((decide_download_outcome(&landed, true), decide_download_outcome(&landed, false)), (TransferOutcome::Done, TransferOutcome::Done));

    let local_error = DownloadFailure::LocalError(Some(std::io::Error::from_raw_os_error(libc::EACCES).to_string()));
    let cases: [(DownloadEnd, DownloadFailure, TransferOutcome); 12] = [
        (Ok(ItemLandingOutcome::Failed { errno: libc::ENOSPC }), DownloadFailure::NoDiskSpace, TransferOutcome::Failed),
        (Ok(ItemLandingOutcome::Failed { errno: libc::EDQUOT }), DownloadFailure::NoDiskSpace, TransferOutcome::Failed),
        (Ok(ItemLandingOutcome::Failed { errno: libc::EACCES }), local_error, TransferOutcome::Retry),
        (Ok(ItemLandingOutcome::Failed { errno: libc::EIO }), DownloadFailure::Io, TransferOutcome::Retry),
        (Ok(ItemLandingOutcome::PlaceHeld { path: "a".into() }), DownloadFailure::PlaceHeld, TransferOutcome::Retry),
        (Err(DownloadRefusal::Throttled { retry_after: None }), DownloadFailure::Throttled, TransferOutcome::Retry),
        (Err(DownloadRefusal::Transient { detail: "no network".into() }), DownloadFailure::Network, TransferOutcome::Retry),
        (Ok(ItemLandingOutcome::RowsChanged), DownloadFailure::ChangedInOneDrive, TransferOutcome::Stopped),
        (Err(DownloadRefusal::ItemGone), DownloadFailure::ChangedInOneDrive, TransferOutcome::Stopped),
        (Err(DownloadRefusal::AnotherContent), DownloadFailure::ChangedInOneDrive, TransferOutcome::Stopped),
        (Err(DownloadRefusal::SignedOut), DownloadFailure::SignedOut, TransferOutcome::Stopped),
        (Ok(ItemLandingOutcome::StepStopped), DownloadFailure::Stopped, TransferOutcome::Stopped),
    ];
    for (end, failure, of_the_plan) in cases {
        assert_eq!(decide_download_failure(&end), Some(failure), "{end:?}");
        assert_eq!(decide_download_outcome(&end, false), of_the_plan, "{end:?}, the plan's pin alone");
        assert_eq!(decide_download_outcome(&end, true), TransferOutcome::Failed, "{end:?}, a program waits for it");
    }
}

#[test]
fn content_of_another_size_or_version_than_was_asked_for_is_not_the_asked_content() {
    let asked = ItemFixture::cloud_content_of(b"the content");
    let (hash, other_hash) = (ContentHash::new(crate::fake_onedrive::qx(b"the content")), ContentHash::new(crate::fake_onedrive::qx(b"THE CONTENT")));
    let content_tag = format!("c-{}", crate::fake_onedrive::qx(b"the content"));
    let version = |content_tag: &str, hash: Option<&ContentHash>| Version { content_tag: content_tag.into(), hash: hash.cloned() };

    assert!(decide_is_asked_content(&asked, Some(11), Some(&version(&content_tag, Some(&hash)))));
    assert!(decide_is_asked_content(&asked, Some(11), Some(&version("another content tag", Some(&hash)))), "the hash says it where both have one");
    assert!(!decide_is_asked_content(&asked, Some(11), Some(&version(&content_tag, Some(&other_hash)))), "another hash");
    assert!(!decide_is_asked_content(&asked, Some(12), Some(&version(&content_tag, Some(&hash)))), "another size");
    assert!(decide_is_asked_content(&asked, Some(11), Some(&version(&content_tag, None))), "no hash of the source's: the content tag");
    assert!(!decide_is_asked_content(&asked, Some(11), Some(&version("another content tag", None))));
    assert!(decide_is_asked_content(&asked, Some(11), None), "a source that says no version: the size alone");
    let without_marks = ContentVersion::Hashed { size: 11, mtime: 0, mtime_nsec: 0, hash: None, content_tag: None };
    assert!(decide_is_asked_content(&without_marks, Some(11), Some(&version("any", Some(&hash)))), "a content told by neither is any content of its size");
    // A size that was not told disagrees with nothing: the version tells, where one was told.
    assert!(decide_is_asked_content(&asked, None, Some(&version(&content_tag, Some(&hash)))));
    assert!(!decide_is_asked_content(&asked, None, Some(&version(&content_tag, Some(&other_hash)))));
    assert!(!decide_is_asked_content(&asked, None, Some(&version("another content tag", None))));
    assert!(decide_is_asked_content(&asked, None, None), "nothing was told: nothing disagrees");
    // A size of 0 that was told is a size like any other.
    assert!(!decide_is_asked_content(&asked, Some(0), None), "emptied in OneDrive, and no version said");
    assert!(!decide_is_asked_content(&asked, Some(0), Some(&version(&content_tag, Some(&hash)))));
    let empty = ItemFixture::cloud_content_of(b"");
    assert!(decide_is_asked_content(&empty, Some(0), None), "an empty file is 0 bytes long");
    assert!(!decide_is_asked_content(&empty, Some(5), None));
}

#[test]
fn a_download_lands_at_the_place_the_row_has_when_it_ends() {
    let fixture = ItemFixture::new();
    fixture.show_cloud_directory("docs");
    let shown = fixture.show_cloud_file("report.txt", b"the report");
    let source = HeldSource::held(&fixture);
    let downloader = make_downloader(&fixture, &source);

    let heard = ask(&downloader, &shown, DownloadAsker::FilesInterface);
    wait_until_it_writes(&fixture, &shown);
    assert!(fixture.download_states.is_downloading(shown.local_item_id));
    fixture.move_here(shown.local_item_id, "docs/moved.txt");
    source.let_go();

    assert_eq!(hear(heard), Ok(()));
    assert_eq!(fixture.read_disk_file("docs/moved.txt").as_deref(), Some(&b"the report"[..]));
    assert_eq!(fixture.read_disk_file("report.txt"), None);
    assert_eq!(presence_of(&fixture, &shown), ContentPresence::OnDisk);
    assert!(!fixture.download_states.is_downloading(shown.local_item_id));
    fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_download_whose_content_the_row_no_longer_has_lands_nothing_and_answers_stale() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("report.txt", b"the report");
    let source = HeldSource::held(&fixture);
    let downloader = make_downloader(&fixture, &source);

    let heard = ask(&downloader, &shown, DownloadAsker::Read);
    wait_until_it_writes(&fixture, &shown);
    // A program opens the file for writing meanwhile: its content is another from here on.
    let id = shown.local_item_id;
    fixture.write_rows(move |store| store.item_store().apply(&LocalVersionChange::OpenedForWriting { item: id }));
    source.let_go();

    assert_eq!(hear(heard), Err(libc::ESTALE));
    assert_eq!(fixture.read_disk_file("report.txt"), None);
    assert_eq!(presence_of(&fixture, &shown), ContentPresence::NotOnDisk);
}

#[test]
fn a_download_of_content_cloud_no_longer_has_lands_nothing() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("report.txt", b"the report");
    // The cloud has another content by now, which no listing has told the rows yet.
    fixture.serve_content(shown.local_item_id, b"THE REPORT");
    let source = HeldSource::open(&fixture);
    let downloader = make_downloader(&fixture, &source);

    assert_eq!(hear(ask(&downloader, &shown, DownloadAsker::Read)), Err(libc::ESTALE));
    assert_eq!(fixture.read_disk_file("report.txt"), None, "the new content does not land as the old");
    assert!(fixture.download_states.is_another_content(&key_of(&shown)), "and whoever reads through a handle of the old content is told");

    begin_download_step(&fixture, &shown);
    let planned = fixture.runtime().block_on(downloader.download_and_land(to_download(&shown), ItemVersions::of(&shown)));
    assert_eq!(planned, Err(DownloadRefusal::AnotherContent));
    assert_eq!(presence_of(&fixture, &shown), ContentPresence::NotOnDisk);
}

#[test]
fn a_download_asked_twice_runs_once_and_answers_both() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("report.txt", b"the report");
    let source = HeldSource::held(&fixture);
    let downloader = make_downloader(&fixture, &source);

    let first = ask(&downloader, &shown, DownloadAsker::Read);
    let second = ask(&downloader, &shown, DownloadAsker::FilesInterface);
    source.let_go();

    assert_eq!((hear(first), hear(second)), (Ok(()), Ok(())));
    assert_eq!(fixture.fixture_content_source().list_fetches().len(), 1, "one download fetched the content");
    assert_eq!(fixture.read_disk_file("report.txt").as_deref(), Some(&b"the report"[..]));
}

#[test]
fn a_download_that_fails_keeps_its_unfinished_file_and_goes_on_from_it() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("report.txt", b"the report");
    let source = HeldSource::held(&fixture);
    let downloader = make_downloader(&fixture, &source);

    let heard = ask(&downloader, &shown, DownloadAsker::Read);
    let file_of_first = wait_until_it_writes(&fixture, &shown);
    // The network fails, at the fetch and at each time it is tried again.
    source.refuse(Some(|| SourceError::Transient("the test says so".into())));
    source.gate.add_permits(3);
    assert_eq!(hear(heard), Err(libc::EIO));

    source.refuse(None);
    let heard = ask(&downloader, &shown, DownloadAsker::Read);
    let file_of_second = wait_until_it_writes(&fixture, &shown);
    assert_eq!(file_of_second, file_of_first, "the next download of the content writes into the file the failed one left");
    source.let_go();
    assert_eq!(hear(heard), Ok(()));
    assert_eq!(fixture.read_disk_file("report.txt").as_deref(), Some(&b"the report"[..]));
}

#[test]
fn the_file_is_synced_before_the_landing_job_is_queued() {
    // What can be seen of it: while the write-operation thread is taken, the download
    // gets as far as its landing's job — the whole content is in its file, nothing of it
    // waited for the thread — and the row says nothing yet.
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("report.txt", b"the report");
    let source = HeldSource::open(&fixture);
    let downloader = make_downloader(&fixture, &source);
    let (let_thread_go, thread_held) = mpsc::channel::<()>();
    let (tell_taken, thread_taken) = mpsc::channel::<()>();
    fixture.write_operation_thread.run(move || {
        let _ = tell_taken.send(());
        let _ = thread_held.recv();
    });
    // The thread runs the job that holds it: nothing is queued, and the one job that
    // is queued from here on is the landing's. (Counted before the thread took the
    // holding job, that job itself is "one job queued", with no download begun.)
    thread_taken.recv().expect("the thread took the job that holds it");
    assert_eq!(fixture.write_operation_thread.count_queued_jobs(), 0);

    let heard = ask(&downloader, &shown, DownloadAsker::Read);
    wait_until("the landing's job is queued", || fixture.write_operation_thread.count_queued_jobs() == 1);
    let running = fixture.download_states.find_running_download(&key_of(&shown)).expect("the download runs until its landing answered");
    assert_eq!(running.file.metadata().expect("its file").len(), 10, "the whole content is in the file");
    // The time and the marks are on it before its sync, which covers them: a copy that has
    // its name after a power loss has them too.
    let mark_of = |mark: &str| xattr::FileExt::get_xattr(&*running.file, mark).expect("the marks are read").map(|value| String::from_utf8_lossy(&value).into_owned());
    assert_eq!(mark_of(k1drive_fs::placeholder::XATTR_ITEM_ID).as_deref(), Some("report.txt"), "marked before the landing's job runs");
    assert_eq!(mark_of(k1drive_fs::placeholder::XATTR_CONTENT_TAG), Some(format!("c-{}", crate::fake_onedrive::qx(b"the report"))));
    assert!(mark_of(k1drive_fs::placeholder::XATTR_STATE).is_some(), "the whole-copy state");
    assert_eq!(running.file.metadata().expect("its file").mtime(), crate::mount::item_fixture::CLOUD_MTIME, "the content's time");
    assert_eq!(fixture.read_disk_file("report.txt"), None, "the file has no name yet");
    assert_eq!(presence_of(&fixture, &shown), ContentPresence::NotOnDisk);

    let_thread_go.send(()).expect("the thread is let go");
    assert_eq!(hear(heard), Ok(()));
    assert_eq!(presence_of(&fixture, &shown), ContentPresence::OnDisk);
}

#[test]
fn a_download_for_the_plan_commits_as_the_plans_step() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("pinned.txt", b"pinned");
    let source = HeldSource::open(&fixture);
    let downloader = make_downloader(&fixture, &source);
    begin_download_step(&fixture, &shown);

    let landed = fixture.runtime().block_on(downloader.download_and_land(to_download(&shown), ItemVersions::of(&shown)));

    assert_eq!(landed, Ok(ItemLandingOutcome::Landed { place: shown.local.clone().unwrap().place.unwrap(), path: "pinned.txt".into() }));
    assert_eq!(presence_of(&fixture, &shown), ContentPresence::OnDisk);

    // Planned from versions the row has not any more: the step's commit refuses.
    let other = fixture.show_cloud_file("other.txt", b"other");
    let planned_from = ItemVersions::of(&other);
    begin_download_step(&fixture, &other);
    fixture.list_cloud_file("other.txt", b"another content");
    // The source still gives the content that was asked for: the row is what changed.
    fixture.serve_content(other.local_item_id, b"other");
    let landed = fixture.runtime().block_on(downloader.download_and_land(to_download(&other), planned_from));
    assert_eq!(landed, Ok(ItemLandingOutcome::RowsChanged));
    assert_eq!(fixture.read_disk_file("other.txt"), None);
}

#[test]
fn a_sign_out_a_throttle_and_a_missing_item_of_the_source_are_answered_as_such() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("pinned.txt", b"pinned");
    let source = HeldSource::open(&fixture);
    let downloader = make_downloader(&fixture, &source);
    let download = |refusal: fn() -> SourceError| {
        source.refuse(Some(refusal));
        fixture.runtime().block_on(downloader.download_and_land(to_download(&shown), ItemVersions::of(&shown)))
    };

    assert_eq!(download(|| SourceError::SignedOut("401".into())), Err(DownloadRefusal::SignedOut));
    assert_eq!(download(|| SourceError::Throttled { detail: "429".into(), retry_after: Some(Duration::from_secs(30)) }), Err(DownloadRefusal::Throttled { retry_after: Some(Duration::from_secs(30)) }));
    assert_eq!(download(|| SourceError::NotFound("404".into())), Err(DownloadRefusal::ItemGone));
    assert_eq!(fixture.read_disk_file("pinned.txt"), None);

    // Whoever waits for such a download is answered an errno.
    source.refuse(Some(|| SourceError::SignedOut("401".into())));
    assert_eq!(hear(ask(&downloader, &shown, DownloadAsker::Read)), Err(libc::EIO));
}

/// The plan's step for `row`, which a pin holds for, spawned: its download, awaited.
fn spawn_download_step(fixture: &ItemFixture, downloader: &Arc<ItemDownloader>, row: &Item) -> tokio::task::JoinHandle<DownloadEnd> {
    begin_download_step(fixture, row);
    let (plans, file, planned_from) = (Arc::clone(downloader), to_download(row), ItemVersions::of(row));
    fixture.runtime().spawn(async move { plans.download_and_land(file, planned_from).await })
}

/// The plan withdraws the download of the step of `row`, for `cause`.
fn withdraw(fixture: &ItemFixture, row: &Item, cause: WithdrawalCause) {
    assert_eq!(fixture.running_steps.withdraw_downloads(&BTreeSet::from([row.local_item_id]), cause), [row.local_item_id]);
}

#[test]
fn the_plans_download_is_aborted_when_the_plan_alone_asked_for_it_and_withdraws() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("pinned.txt", b"pinned");
    let (source, report) = (HeldSource::held(&fixture), make_report(&fixture));
    let (downloader, _) = make_downloader_reporting_to(&fixture, Arc::clone(&source) as Arc<dyn ContentSource>, report.clone());
    let mut ends = report.transfer_ends.subscribe();
    let step = spawn_download_step(&fixture, &downloader, &shown);
    wait_until_it_writes(&fixture, &shown);

    withdraw(&fixture, &shown, WithdrawalCause::PinTakenOff);

    assert_eq!(fixture.runtime().block_on(step).expect("the step's task"), Ok(ItemLandingOutcome::StepStopped), "the step ends at once");
    assert!(!fixture.download_states.is_downloading(shown.local_item_id), "the download is aborted");
    // The bound is the test's own guard against an end that is never told, not a wait.
    let end = fixture.runtime().block_on(async { tokio::time::timeout(Duration::from_secs(30), ends.recv()).await }).expect("the end is told").expect("the channel is open");
    assert_eq!((end.outcome, end.reason.as_str()), (k1drive_dbus::TransferOutcome::Stopped, "stopped"), "its task was aborted: stopped, failing nothing");
    source.let_go();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(fixture.read_disk_file("pinned.txt"), None);
    assert_eq!(presence_of(&fixture, &shown), ContentPresence::NotOnDisk);
    assert!(fixture.running_steps.has_running_step(shown.local_item_id), "the step runs until the plan's loop settles it");
}

/// Its landing is the read's, and so is its event in the activity: the plan's step,
/// given up, records none.
#[test]
fn a_download_a_read_joined_goes_on_when_the_plan_withdraws_and_lands_for_the_read() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("pinned.txt", b"pinned");
    let (source, report) = (HeldSource::held(&fixture), make_report(&fixture));
    let (downloader, _) = make_downloader_reporting_to(&fixture, Arc::clone(&source) as Arc<dyn ContentSource>, report.clone());
    let step = spawn_download_step(&fixture, &downloader, &shown);
    wait_until_it_writes(&fixture, &shown);
    let read = ask(&downloader, &shown, DownloadAsker::Read);

    // The stop of the sync: the download is withdrawn, and the step's task not aborted.
    assert!(fixture.running_steps.abort_requests().is_empty());

    assert_eq!(fixture.runtime().block_on(step).expect("the step's task"), Ok(ItemLandingOutcome::StepStopped));
    assert!(fixture.download_states.is_downloading(shown.local_item_id), "a read asked for it too: it goes on");
    source.let_go();
    assert_eq!(hear(read), Ok(()), "the read's file lands, by the content alone");
    assert_eq!(fixture.read_disk_file("pinned.txt").as_deref(), Some(&b"pinned"[..]));
    assert_eq!(presence_of(&fixture, &shown), ContentPresence::OnDisk);
    fixture.assert_rows_and_disk_agree();
    let downloaded = report.activity.recent(100).expect("the activity kept in memory").iter().filter(|event| event.kind == EventKind::Downloaded).count();
    assert_eq!(downloaded, 1, "recorded for the read");
}

/// No pin holds for the files any more, and the plan's loop has not withdrawn their
/// downloads yet: the landing for the plan finds it, and lands for the program that asked
/// too, by the content alone, and for nobody else.
#[test]
fn a_landing_for_the_plan_that_finds_no_pin_lands_for_a_program_that_asked_too_and_nothing_otherwise() {
    let fixture = ItemFixture::new();
    let (alone, asked) = (fixture.show_cloud_file("alone.bin", b"alone"), fixture.show_cloud_file("asked.bin", b"asked"));
    let source = HeldSource::held(&fixture);
    let downloader = make_downloader(&fixture, &source);
    let alone_step = spawn_download_step(&fixture, &downloader, &alone);
    wait_until_it_writes(&fixture, &alone);
    let asked_step = spawn_download_step(&fixture, &downloader, &asked);
    // The plan started it, and the read joins it.
    wait_until("the plan's download of it runs", || fixture.download_states.is_downloading(asked.local_item_id));
    let read = ask(&downloader, &asked, DownloadAsker::Read);
    wait_until_it_writes(&fixture, &asked);
    for item in [alone.local_item_id, asked.local_item_id] {
        fixture.write_rows(move |store| store.item_store().set_item_pin(item, false));
    }
    source.let_go();

    assert_eq!(fixture.runtime().block_on(alone_step).expect("the step's task"), Ok(ItemLandingOutcome::StepStopped), "nobody else asked: nothing lands");
    assert!(matches!(fixture.runtime().block_on(asked_step).expect("the step's task"), Ok(ItemLandingOutcome::Landed { .. })), "it landed for the read");
    assert_eq!(hear(read), Ok(()));
    assert_eq!((fixture.read_disk_file("alone.bin"), fixture.read_disk_file("asked.bin").as_deref()), (None, Some(&b"asked"[..])));
    assert_eq!((presence_of(&fixture, &alone), presence_of(&fixture, &asked)), (ContentPresence::NotOnDisk, ContentPresence::OnDisk));
    assert!(!fixture.download_states.is_downloading(alone.local_item_id));
    assert!(fixture.download_states.list_unfinished_files().is_empty(), "a whole file is not kept");
    fixture.assert_rows_and_disk_agree();
}

/// As a stop leaves a step whose commit has begun: once its landing began, the plan's
/// download lands as the step, and the withdrawal waits for it.
#[test]
fn a_withdrawal_waits_for_a_landing_that_has_begun() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("pinned.txt", b"pinned");
    let source = HeldSource::open(&fixture);
    let (downloader, landing) = make_downloader_and_landing(&fixture, &source);
    let (running_steps, item) = (Arc::clone(&fixture.running_steps), shown.local_item_id);
    landing.run_before_commit(move || {
        running_steps.withdraw_downloads(&BTreeSet::from([item]), WithdrawalCause::SyncStopped);
    });

    let step = spawn_download_step(&fixture, &downloader, &shown);

    assert!(matches!(fixture.runtime().block_on(step).expect("the step's task"), Ok(ItemLandingOutcome::Landed { .. })));
    assert_eq!(presence_of(&fixture, &shown), ContentPresence::OnDisk);
    fixture.assert_rows_and_disk_agree();
}

#[test]
fn a_plan_that_joins_a_reads_download_is_answered_that_the_rows_changed() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("pinned.txt", b"pinned");
    let source = HeldSource::held(&fixture);
    let downloader = make_downloader(&fixture, &source);
    let read = ask(&downloader, &shown, DownloadAsker::Read);
    wait_until_it_writes(&fixture, &shown);
    begin_download_step(&fixture, &shown);
    let (plans, file) = (Arc::clone(&downloader), to_download(&shown));
    let planned_from = ItemVersions::of(&shown);
    let step = fixture.runtime().spawn(async move { plans.download_and_land(file, planned_from).await });
    // The plan's asking joined — the read's waiter and the plan's wait for the one
    // download — before the source is let go: one download, and no second fetch.
    wait_until("the plan's asking joined the read's download", || fixture.download_states.count_waiters(&key_of(&shown)) == 2);
    source.let_go();

    assert_eq!(hear(read), Ok(()));
    assert_eq!(fixture.runtime().block_on(step).expect("the step's task"), Ok(ItemLandingOutcome::RowsChanged), "the landing committed as the read's, not as the step");
    assert_eq!(presence_of(&fixture, &shown), ContentPresence::OnDisk);
    assert_eq!(fixture.fixture_content_source().list_fetches().len(), 1);
}

#[test]
fn a_download_aborted_and_asked_again_is_not_ended_by_the_aborted_tasks_guard() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("pinned.txt", b"pinned");
    let source = HeldSource::held(&fixture);
    let downloader = make_downloader(&fixture, &source);
    let plans = ask(&downloader, &shown, plan_pin(&shown));
    wait_until_it_writes(&fixture, &shown);

    assert!(fixture.download_states.withdraw_plan(&key_of(&shown), true));
    assert_eq!(hear(plans), Err(libc::EIO), "the plan's waiter is told");
    let read = ask(&downloader, &shown, DownloadAsker::Read);
    // The aborted task is dropped by the runtime in its own time, and its guard with it.
    std::thread::sleep(Duration::from_millis(50));
    assert!(fixture.download_states.is_downloading(shown.local_item_id), "the newer download of the key still runs");
    source.let_go();

    assert_eq!(hear(read), Ok(()));
    assert_eq!(fixture.read_disk_file("pinned.txt").as_deref(), Some(&b"pinned"[..]));
}

/// The plan withdraws a download it alone asked for: the file it was written into is
/// kept, to be gone on from, for a stop (a pause), and given back for a pin taken off;
/// either way the file's change is announced, as nothing downloads it.
#[test]
fn a_download_the_plan_withdraws_keeps_its_unfinished_file_for_a_stop_and_not_for_a_pin_taken_off_and_is_announced() {
    let fixture = ItemFixture::new();
    let (paused, unpinned) = (fixture.show_cloud_file("paused.bin", b"paused"), fixture.show_cloud_file("unpinned.bin", b"unpinned"));
    let source = HeldSource::held(&fixture);
    let downloader = make_downloader(&fixture, &source);
    let count_announcements = |row: &Item| fixture.inotify_bridge.list_queued().iter().flatten().filter(|announcement| matches!(announcement, ItemAnnouncement::ContentChanged { item, .. } if *item == row.local_item_id)).count();
    let kept = || fixture.download_states.list_unfinished_files().into_iter().map(|(item, _)| item).collect::<Vec<_>>();
    let give_up = |row: &Item, cause: WithdrawalCause| {
        let step = spawn_download_step(&fixture, &downloader, row);
        wait_until_it_writes(&fixture, row);
        let announced_before = count_announcements(row);
        withdraw(&fixture, row, cause);
        assert_eq!(fixture.runtime().block_on(step).expect("the step's task"), Ok(ItemLandingOutcome::StepStopped));
        wait_until("the file's change is announced", || count_announcements(row) == announced_before + 1);
    };

    give_up(&paused, WithdrawalCause::SyncStopped);
    assert_eq!(kept(), [paused.local_item_id], "a stop: what was written is kept");
    assert_eq!(fixture.download_states.list_plan_unfinished_items(), BTreeSet::from([paused.local_item_id]), "as the plan's");
    give_up(&unpinned, WithdrawalCause::PinTakenOff);
    assert_eq!(kept(), [paused.local_item_id], "a pin taken off: nothing is kept of it");

    source.let_go();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(fixture.read_disk_file("unpinned.bin"), None);
    assert_eq!(presence_of(&fixture, &unpinned), ContentPresence::NotOnDisk);
}

#[test]
fn a_stop_aborts_every_download() {
    let fixture = ItemFixture::new();
    let (first, second) = (fixture.show_cloud_file("a.txt", b"a"), fixture.show_cloud_file("b.txt", b"b"));
    let source = HeldSource::held(&fixture);
    let downloader = make_downloader(&fixture, &source);
    let (heard_first, heard_second) = (ask(&downloader, &first, DownloadAsker::Read), ask(&downloader, &second, plan_pin(&second)));
    wait_until_it_writes(&fixture, &first);

    downloader.stop();

    assert_eq!((hear(heard_first), hear(heard_second)), (Err(libc::EIO), Err(libc::EIO)));
    assert!(!fixture.download_states.is_downloading(first.local_item_id) && !fixture.download_states.is_downloading(second.local_item_id));
    source.let_go();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!((fixture.read_disk_file("a.txt"), fixture.read_disk_file("b.txt")), (None, None), "nothing lands after the stop");
}

#[test]
fn an_answer_of_the_source_is_used_by_its_content_and_its_place_case_by_case() {
    let asked = ItemFixture::cloud_content_of(b"the content");
    let (same, other) = (version_of(b"the content"), version_of(b"THE CONTENT"));
    // The one stream of the file: what is on disk counts from where it starts.
    assert_eq!(decide_answer_use(&asked, Some(11), Some(&same), 0, 0, None), AnswerUse::WrittenInOrder { from: 0 });
    assert_eq!(decide_answer_use(&asked, Some(11), Some(&same), 4, 4, None), AnswerUse::WrittenInOrder { from: 4 }, "gone on from a checkpoint, or after a break");
    // A stream that starts elsewhere than asked is refused by the download: nothing is counted.
    assert_eq!(decide_answer_use(&asked, Some(11), Some(&same), 0, 4, None), AnswerUse::NotCounted);
    assert_eq!(decide_answer_use(&asked, Some(11), Some(&same), 8, 4, None), AnswerUse::NotCounted);
    // A part of a download in parts tells nothing of how far the file is written.
    assert_eq!(decide_answer_use(&asked, Some(11), Some(&same), 4, 4, Some(8)), AnswerUse::NotCounted);
    // Another content, of the same size: whole, gone on, or a part.
    assert_eq!(decide_answer_use(&asked, Some(11), Some(&other), 0, 0, None), AnswerUse::AnotherContent);
    assert_eq!(decide_answer_use(&asked, Some(11), Some(&other), 4, 4, None), AnswerUse::AnotherContent);
    assert_eq!(decide_answer_use(&asked, Some(11), Some(&other), 4, 4, Some(8)), AnswerUse::AnotherContent);
    // Another size, whatever the version says.
    assert_eq!(decide_answer_use(&asked, Some(12), Some(&same), 0, 0, None), AnswerUse::AnotherContent);
    assert_eq!(decide_answer_use(&asked, Some(12), None, 0, 0, None), AnswerUse::AnotherContent);
    // A source that says no version: the size alone tells.
    assert_eq!(decide_answer_use(&asked, Some(11), None, 0, 0, None), AnswerUse::WrittenInOrder { from: 0 });
    // No size told: the version alone tells, and with neither nothing disagrees.
    assert_eq!(decide_answer_use(&asked, None, Some(&same), 0, 0, None), AnswerUse::WrittenInOrder { from: 0 });
    assert_eq!(decide_answer_use(&asked, None, Some(&other), 0, 0, None), AnswerUse::AnotherContent);
    assert_eq!(decide_answer_use(&asked, None, None, 0, 0, None), AnswerUse::WrittenInOrder { from: 0 });
}

#[test]
fn an_answer_of_another_content_ends_the_download_before_the_mark_is_raised_or_a_byte_read() {
    let asked = ItemFixture::cloud_content_of(b"the content");
    let alone = start_download_alone(&asked);
    // The first answer is of another content of the same size.
    let (inner, written_up_to) = (QueuedSource::default(), Arc::new(AtomicU64::new(0)));
    inner.queue_content(b"THE CONTENT", 0);
    let source = DownloadSource::new(&inner, asked.clone(), Arc::clone(&written_up_to), &alone.0, &alone.1, no_throttle_wait());
    let fetched = run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, None));
    assert!(matches!(fetched, Err(SourceError::AnotherContent(_))), "refused as another content: the download ends at once");
    assert_eq!(written_up_to.load(Ordering::SeqCst), 0, "nothing is said to be written");
    assert_eq!(source.find_refusal(), Some(DownloadRefusal::AnotherContent));
    assert_eq!(*inner.fetches.lock().unwrap(), [(0, None)]);

    // The asked content first, and another content after a break: the mark stays where
    // the bytes of the asked content got to, and nothing of the other is read.
    let (inner, written_up_to) = (QueuedSource::default(), Arc::new(AtomicU64::new(0)));
    inner.queue(Ok(QueuedAnswer { size: Some(11), version: Some(version_of(b"the content")), served_from: 0, bytes: b"the c".to_vec() }));
    inner.queue_content(b"THE CONTENT", 5);
    let source = DownloadSource::new(&inner, asked.clone(), Arc::clone(&written_up_to), &alone.0, &alone.1, no_throttle_wait());
    let read = run(async { read_whole(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, None).await.ok().expect("the asked content")).await });
    assert_eq!((read.as_slice(), written_up_to.load(Ordering::SeqCst)), (&b"the c"[..], 5), "counted as it is read");
    assert!(matches!(run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 5, None)), Err(SourceError::AnotherContent(_))));
    assert_eq!(written_up_to.load(Ordering::SeqCst), 5);
    assert_eq!(source.find_refusal(), Some(DownloadRefusal::AnotherContent));

    // A part of another content is refused as the one stream is; a part of the asked
    // content is handed on and tells nothing of how far the file is written.
    let (inner, written_up_to) = (QueuedSource::default(), Arc::new(AtomicU64::new(0)));
    inner.queue(Ok(QueuedAnswer { size: Some(11), version: Some(version_of(b"the content")), served_from: 4, bytes: b"cont".to_vec() }));
    inner.queue(Ok(QueuedAnswer { size: Some(11), version: Some(version_of(b"THE CONTENT")), served_from: 0, bytes: b"THE ".to_vec() }));
    let source = DownloadSource::new(&inner, asked, Arc::clone(&written_up_to), &alone.0, &alone.1, no_throttle_wait());
    assert_eq!(run(async { read_whole(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 4, Some(8)).await.ok().expect("a part of the asked content")).await }), b"cont");
    assert!(matches!(run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, Some(4))), Err(SourceError::AnotherContent(_))));
    assert_eq!(written_up_to.load(Ordering::SeqCst), 0);
    assert_eq!(source.find_refusal(), Some(DownloadRefusal::AnotherContent));
}

#[test]
fn a_refusal_is_kept_until_the_same_range_is_answered_and_the_gravest_is_told() {
    let (transient, throttled) = (DownloadRefusal::Transient { detail: "no network".into() }, DownloadRefusal::Throttled { retry_after: None });
    assert_eq!(find_gravest_refusal([]), None);
    assert_eq!(find_gravest_refusal([transient.clone(), throttled.clone()]), Some(throttled.clone()));
    assert_eq!(find_gravest_refusal([throttled.clone(), DownloadRefusal::SignedOut, transient.clone()]), Some(DownloadRefusal::SignedOut));
    assert_eq!(find_gravest_refusal([DownloadRefusal::SignedOut, DownloadRefusal::ItemGone]), Some(DownloadRefusal::ItemGone));
    assert_eq!(find_gravest_refusal([DownloadRefusal::ItemGone, DownloadRefusal::AnotherContent, DownloadRefusal::SignedOut]), Some(DownloadRefusal::AnotherContent), "what was stated of the content before a part that was not found");

    let asked = ItemFixture::cloud_content_of(b"the content");
    let part = |served_from: u64, bytes: &[u8]| Ok(QueuedAnswer { size: Some(11), version: Some(version_of(b"the content")), served_from, bytes: bytes.to_vec() });
    let inner = QueuedSource::default();
    let alone = start_download_alone(&asked);
    let source = DownloadSource::new(&inner, asked, Arc::default(), &alone.0, &alone.1, no_throttle_wait());
    assert_eq!(source.find_refusal(), None, "nothing was fetched");
    // One part is throttled; another part, answered after it, takes nothing back.
    inner.queue(Err(SourceError::Throttled { detail: "429".into(), retry_after: None }));
    inner.queue(part(4, b"cont"));
    assert!(run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, Some(4))).is_err());
    assert!(run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 4, Some(8))).is_ok());
    assert_eq!(source.find_refusal(), Some(throttled));
    // The same part answered: its refusal is taken back.
    inner.queue(part(0, b"the "));
    assert!(run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, Some(4))).is_ok());
    assert_eq!(source.find_refusal(), None);
    // The one stream: its last answer counts.
    inner.queue(Err(SourceError::Transient("no network".into())));
    assert!(run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, None)).is_err());
    assert_eq!(source.find_refusal(), Some(transient));
    inner.queue(part(0, b"the content"));
    assert!(run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, None)).is_ok());
    assert_eq!(source.find_refusal(), None);
}

#[test]
fn a_download_asked_for_after_the_stop_answers_eio_and_fetches_nothing() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("a.txt", b"a");
    let source = HeldSource::open(&fixture);
    let downloader = make_downloader(&fixture, &source);

    downloader.stop();

    assert_eq!(hear_soon(&fixture, ask(&downloader, &shown, DownloadAsker::FilesInterface)), Some(Err(libc::EIO)));
    downloader.download(to_download(&shown), DownloadAsker::Read, None);
    begin_download_step(&fixture, &shown);
    let planned = fixture.runtime().block_on(downloader.download_and_land(to_download(&shown), ItemVersions::of(&shown)));
    assert!(matches!(planned, Err(DownloadRefusal::Transient { .. })), "{planned:?}");
    assert!(!fixture.download_states.is_downloading(shown.local_item_id));
    assert_eq!(fixture.fixture_content_source().list_fetches().len(), 0, "nothing is fetched after the stop");
    assert_eq!(fixture.read_disk_file("a.txt"), None);
}

#[test]
fn an_open_for_writing_that_joins_the_plans_download_does_not_wait_for_the_pause() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("a.txt", b"the content");
    let source = HeldSource::open(&fixture);
    let downloader = make_downloader(&fixture, &source);
    // "Pause syncing": the pool hands out no slot of the plan's class.
    fixture.pool.set_paused(true);
    begin_download_step(&fixture, &shown);
    let (plans, file) = (Arc::clone(&downloader), to_download(&shown));
    let planned_from = ItemVersions::of(&shown);
    let step = fixture.runtime().spawn(async move { plans.download_and_land(file, planned_from).await });
    wait_until("the plan's download is asked for", || fixture.download_states.count_waiters(&key_of(&shown)) == 1);
    assert_eq!(fixture.fixture_content_source().list_fetches().len(), 0, "held by the pause");

    // A program opens the file for writing: its open joins the plan's download.
    let writer = ask(&downloader, &shown, DownloadAsker::OpenForWriting);

    assert_eq!(hear_soon(&fixture, writer), Some(Ok(())), "the open is answered while syncing is paused");
    assert_eq!(fixture.read_disk_file("a.txt").as_deref(), Some(&b"the content"[..]));
    assert!(matches!(fixture.runtime().block_on(step).expect("the step's task"), Ok(ItemLandingOutcome::Landed { .. })), "the landing committed as the plan's step");
    assert!(fixture.pool.set_paused(false), "it was paused all along");
}

#[test]
fn a_download_whose_landing_removed_what_it_named_starts_the_next_with_a_new_file() {
    let fixture = Arc::new(ItemFixture::new());
    let shown = fixture.show_cloud_file("report.txt", b"the report");
    let source = HeldSource::open(&fixture);
    let (downloader, landing) = make_downloader_and_landing(&fixture, &source);
    // A listing's page comes between the link and the commit of the plan's landing:
    // another item tag, the same content. The step's versions are the row's no more.
    let listing = Arc::clone(&fixture);
    landing.run_before_commit(move || {
        listing.list_cloud_file("report.txt", b"the report");
    });
    begin_download_step(&fixture, &shown);
    let planned = fixture.runtime().block_on(downloader.download_and_land(to_download(&shown), ItemVersions::of(&shown)));
    assert_eq!(planned, Ok(ItemLandingOutcome::RowsChanged));
    assert_eq!(fixture.read_disk_file("report.txt"), None, "what was named is removed again");

    // The file that had a name can never be named again: the next download of the same
    // item and content must not go on from it.
    let row = fixture.find_item(shown.local_item_id).expect("the row");
    assert_eq!(key_of(&row), key_of(&shown), "the same item and content");
    assert_eq!(hear(ask(&downloader, &row, DownloadAsker::Read)), Ok(()));
    assert_eq!(fixture.read_disk_file("report.txt").as_deref(), Some(&b"the report"[..]));
    assert_eq!(presence_of(&fixture, &shown), ContentPresence::OnDisk);
    fixture.assert_rows_and_disk_agree();
}

/// A "no such item" after a part of the file is down
/// throws nothing away, and is not remembered as another content.
#[test]
fn a_download_of_an_item_cloud_does_not_have_fails_and_keeps_its_unfinished_file() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("report.txt", b"the report");
    let source = HeldSource::held(&fixture);
    let downloader = make_downloader(&fixture, &source);

    let heard = ask(&downloader, &shown, DownloadAsker::Read);
    let file_of_first = wait_until_it_writes(&fixture, &shown);
    source.refuse(Some(|| SourceError::NotFound("404".into())));
    source.gate.add_permits(1);
    assert_eq!(hear(heard), Err(libc::ESTALE), "the errno of an item that is gone");
    assert!(!fixture.download_states.is_another_content(&key_of(&shown)), "no other content was stated");

    // The cloud has the item again: the next download goes on from the file that was kept.
    source.refuse(None);
    let heard = ask(&downloader, &shown, DownloadAsker::Read);
    assert_eq!(wait_until_it_writes(&fixture, &shown), file_of_first, "the unfinished file is kept, as after any failure");
    source.let_go();
    assert_eq!(hear(heard), Ok(()));
    assert_eq!(fixture.read_disk_file("report.txt").as_deref(), Some(&b"the report"[..]));
}

#[test]
fn a_size_the_source_does_not_tell_is_no_other_content() {
    let asked = ItemFixture::cloud_content_of(b"the content");
    let empty = ItemFixture::cloud_content_of(b"");

    // Through the download's source: no size and the asked version is let through, and
    // nothing is kept as a refusal; no size and another version is another content.
    let inner = QueuedSource::default();
    inner.queue(Ok(QueuedAnswer { size: None, version: Some(version_of(b"the content")), served_from: 0, bytes: b"the content".to_vec() }));
    inner.queue(Ok(QueuedAnswer { size: None, version: None, served_from: 0, bytes: b"the content".to_vec() }));
    inner.queue(Ok(QueuedAnswer { size: None, version: Some(version_of(b"")), served_from: 0, bytes: Vec::new() }));
    let alone = start_download_alone(&asked);
    let source = DownloadSource::new(&inner, asked.clone(), Arc::default(), &alone.0, &alone.1, no_throttle_wait());
    assert!(run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, None)).is_ok());
    assert!(run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, None)).is_ok(), "neither told: nothing disagrees");
    assert_eq!(source.find_refusal(), None);
    assert!(matches!(run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, None)), Err(SourceError::AnotherContent(_))), "emptied in OneDrive: its version says so");
    assert_eq!(source.find_refusal(), Some(DownloadRefusal::AnotherContent));
    // A real empty file against a row of 0 bytes, with its size said and not said.
    let inner = QueuedSource::default();
    inner.queue_content(b"", 0);
    inner.queue(Ok(QueuedAnswer { size: None, version: Some(version_of(b"")), served_from: 0, bytes: Vec::new() }));
    inner.queue_content(b"bytes", 0);
    let alone = start_download_alone(&empty);
    let source = DownloadSource::new(&inner, empty, Arc::default(), &alone.0, &alone.1, no_throttle_wait());
    assert!(run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, None)).is_ok());
    assert!(run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, None)).is_ok());
    assert!(matches!(run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, None)), Err(SourceError::AnotherContent(_))));

    // A whole download: the answer that tells no size, nor by its content tag that it is the content
    // whose size the row knows, fails that one asking, and nothing is remembered of it.
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("report.txt", b"the content");
    let inner = Arc::new(QueuedSource::default());
    inner.queue(Ok(QueuedAnswer { size: None, version: None, served_from: 0, bytes: b"the content".to_vec() }));
    let retagged = Version { content_tag: "c-other".into(), ..version_of(b"the content") };
    inner.queue(Ok(QueuedAnswer { size: None, version: Some(retagged), served_from: 0, bytes: b"the content".to_vec() }));
    let (downloader, _) = make_downloader_from(&fixture, Arc::clone(&inner) as Arc<dyn ContentSource>);
    for what in ["no version", "the asked hash with another content tag"] {
        assert_eq!(hear(ask(&downloader, &shown, DownloadAsker::Read)), Err(libc::EIO), "{what}");
        assert!(!fixture.download_states.is_another_content(&key_of(&shown)), "{what}");
        assert_eq!(fixture.read_disk_file("report.txt"), None, "{what}");
    }
}

/// OneDrive gives a file no valid size, and the folder shows it, for its row knows the size of that
/// very content (#412): it is downloaded by that size, and checked by its hash as any other.
#[test]
fn a_file_answered_with_no_size_is_downloaded_by_the_size_its_row_knows_of_the_same_content() {
    for content in [&b"the content"[..], b""] {
        let fixture = ItemFixture::new();
        let shown = fixture.show_cloud_file("report.txt", content);
        let inner = Arc::new(QueuedSource::default());
        inner.queue(Ok(QueuedAnswer { size: None, version: Some(version_of(content)), served_from: 0, bytes: content.to_vec() }));
        let (downloader, _) = make_downloader_from(&fixture, Arc::clone(&inner) as Arc<dyn ContentSource>);
        assert_eq!(hear(ask(&downloader, &shown, DownloadAsker::Read)), Ok(()));
        assert_eq!(fixture.read_disk_file("report.txt").as_deref(), Some(content));
    }

    // A stream that breaks is gone on with, and bytes that are not the content are refused.
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("report.txt", b"the content");
    let inner = Arc::new(QueuedSource::default());
    let sizeless = |served_from: u64, bytes: &[u8]| Ok(QueuedAnswer { size: None, version: Some(version_of(b"the content")), served_from, bytes: bytes.to_vec() });
    for _ in 0..2 {
        inner.queue(sizeless(0, b"THE CONTENT"));
    }
    inner.queue(sizeless(0, b"the c"));
    inner.queue(sizeless(5, b"ontent"));
    let (downloader, _) = make_downloader_from(&fixture, Arc::clone(&inner) as Arc<dyn ContentSource>);
    assert_eq!(hear(ask(&downloader, &shown, DownloadAsker::Read)), Err(libc::EIO), "not the content, twice");
    assert_eq!(fixture.read_disk_file("report.txt"), None);
    assert_eq!(hear(ask(&downloader, &shown, DownloadAsker::Read)), Ok(()));
    assert_eq!(fixture.read_disk_file("report.txt").as_deref(), Some(&b"the content"[..]));
}

#[test]
fn the_mark_is_taken_back_the_moment_the_download_does_not_trust_what_is_on_disk() {
    let asked = ItemFixture::cloud_content_of(b"the content");
    let alone = start_download_alone(&asked);
    let (inner, written_up_to) = (QueuedSource::default(), Arc::new(AtomicU64::new(0)));
    inner.queue_content(b"the content", 0);
    inner.queue_content(b"the content", 0);
    let source = DownloadSource::new(&inner, asked, Arc::clone(&written_up_to), &alone.0, &alone.1, no_throttle_wait());
    run(async { read_whole(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, None).await.ok().expect("the asked content")).await });
    assert_eq!(written_up_to.load(Ordering::SeqCst), 11);

    // The download found the hash of what it wrote wrong: at once, with no fetch between.
    source.reject_written();
    assert_eq!(written_up_to.load(Ordering::SeqCst), 0);
    assert_eq!(inner.fetches.lock().unwrap().len(), 1);
    // What it writes when it starts over counts again.
    run(async { read_whole(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, None).await.ok().expect("the asked content")).await });
    assert_eq!(written_up_to.load(Ordering::SeqCst), 11);
}

#[test]
fn what_was_remembered_of_a_key_is_void_at_the_first_answer_its_next_download_accepts() {
    let asked = ItemFixture::cloud_content_of(b"the content");
    let (download_states, first) = start_download_alone(&asked);
    let key = first.key().clone();
    let start = || match download_states.start_or_join(&key, &DownloadAsker::Read, None) {
        ItemDownloadStart::Started { run, .. } => run,
        ItemDownloadStart::Joined | ItemDownloadStart::Stopped => panic!("no download of it runs"),
    };
    download_states.finish_as_another_content(&first).answer();

    // The one stream: neither a refusal nor an answer of another content voids it.
    let (run_again, inner) = (start(), QueuedSource::default());
    let source = DownloadSource::new(&inner, asked.clone(), Arc::default(), &download_states, &run_again, no_throttle_wait());
    assert!(download_states.is_another_content(&key), "asked for, and OneDrive has not answered");
    inner.queue(Err(SourceError::Transient("no network".into())));
    assert!(run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, None)).is_err());
    assert!(download_states.is_another_content(&key), "a refusal is no answer about the content");
    inner.queue_content(b"THE CONTENT", 0);
    assert!(run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, None)).is_err());
    assert!(download_states.is_another_content(&key), "another content again");
    inner.queue_content(b"the content", 0);
    let fetched = run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 0, None)).ok().expect("the asked content");
    assert!(!download_states.is_another_content(&key), "void at the answer, before a byte of it is read");
    drop(fetched);
    download_states.finish_as_another_content(&run_again).answer();

    // A part of a download in parts is an answer as well.
    let (run_again, inner) = (start(), QueuedSource::default());
    let source = DownloadSource::new(&inner, asked, Arc::default(), &download_states, &run_again, no_throttle_wait());
    inner.queue(Ok(QueuedAnswer { size: Some(11), version: Some(version_of(b"the content")), served_from: 4, bytes: b"cont".to_vec() }));
    assert!(download_states.is_another_content(&key));
    assert!(run(source.fetch(&crate::content_source::source::item_of_test_drive("id"), 4, Some(8))).is_ok());
    assert!(!download_states.is_another_content(&key));
}

/// What the states remember of a key the cloud stated another content for, after its
/// downloads since failed with `failures`, in turn.
fn remember_after(failures: &[i32]) -> Option<AnotherContentFact> {
    let (download_states, first) = start_download_alone(&ItemFixture::cloud_content_of(b"the content"));
    let key = first.key().clone();
    download_states.finish_as_another_content(&first).answer();
    for errno in failures {
        match download_states.start_or_join(&key, &DownloadAsker::Read, None) {
            ItemDownloadStart::Started { run, .. } => download_states.finish(&run, Err(*errno)).answer(),
            ItemDownloadStart::Joined | ItemDownloadStart::Stopped => panic!("no download of it runs"),
        }
    }
    download_states.find_another_content(&key)
}

#[test]
fn the_end_of_a_download_is_news_per_case() {
    let another_content: DownloadEnd = Err(DownloadRefusal::AnotherContent);
    let (remembered, failed_with_eio, failed_with_estale) = (remember_after(&[]), remember_after(&[libc::EIO]), remember_after(&[libc::ESTALE]));
    assert_eq!(decide_end_news(&another_content, None), DownloadEndNews::Changed, "the first time OneDrive states another content");
    assert_eq!(decide_end_news(&another_content, remembered), DownloadEndNews::AnotherContentAgain, "OneDrive states what is remembered of the key");
    assert_eq!(decide_end_news(&another_content, failed_with_eio), DownloadEndNews::AnotherContentAgain, "also after a failure between");

    let failures = [
        (Err(DownloadRefusal::SignedOut), libc::EIO),
        (Err(DownloadRefusal::Throttled { retry_after: None }), THROTTLE_WAIT_ERRNO),
        (Err(DownloadRefusal::Transient { detail: "no network".into() }), libc::EIO),
        (Err(DownloadRefusal::ItemGone), libc::ESTALE),
        (Ok(ItemLandingOutcome::Failed { errno: libc::EIO }), libc::EIO),
        (Ok(ItemLandingOutcome::Failed { errno: libc::ENOSPC }), libc::ENOSPC),
    ];
    for (end, errno) in failures {
        // Nothing is remembered of the key: a failure is told each time.
        assert_eq!(decide_end_news(&end, None), DownloadEndNews::Changed, "{end:?}");
        // Remembered, and the cloud answered the download before this one: the first such failure.
        assert_eq!(decide_end_news(&end, remembered), DownloadEndNews::Changed, "{end:?}");
        // Remembered, and the download before this one failed: news unless by the same errno.
        for (stands, stood_as) in [(failed_with_eio, libc::EIO), (failed_with_estale, libc::ESTALE)] {
            let expected = if errno == stood_as { DownloadEndNews::SameFailureAgain } else { DownloadEndNews::Changed };
            assert_eq!(decide_end_news(&end, stands), expected, "{end:?} after a failure with {stood_as}");
        }
    }
    // What the landing answered of the rows, the place or the step is no failure of the
    // asking: told, whatever is remembered and whatever errno its waiters hear.
    for end in [Ok(ItemLandingOutcome::RowsChanged), Ok(ItemLandingOutcome::PlaceHeld { path: "a".into() }), Ok(ItemLandingOutcome::StepStopped)] {
        for remembered in [None, remembered, failed_with_eio, failed_with_estale] {
            assert_eq!(decide_end_news(&end, remembered), DownloadEndNews::Changed, "{end:?}");
        }
    }
}

/// The same noise as a content the cloud keeps stating another one for: while that is
/// remembered and the asking fails otherwise, each read asks, and one failure is told.
#[test]
fn a_failure_that_stands_for_a_content_cloud_stated_another_one_for_is_told_once() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("report.txt", b"the report");
    let item = shown.local_item_id;
    fixture.serve_content(item, b"THE REPORT");
    let (source, report) = (HeldSource::open(&fixture), make_report(&fixture));
    let (downloader, _) = make_downloader_reporting_to(&fixture, Arc::clone(&source) as Arc<dyn ContentSource>, report.clone());
    let count_events = |kind: EventKind| report.activity.recent(100).expect("the activity kept in memory").iter().filter(|event| event.kind == kind).count();
    let count_announcements = || fixture.inotify_bridge.list_queued().iter().flatten().filter(|announcement| matches!(announcement, ItemAnnouncement::ContentChanged { item: announced, .. } if *announced == item)).count();
    let announced_before = count_announcements();
    let told = || (count_events(EventKind::Failed), count_announcements() - announced_before);
    let read = || hear(ask(&downloader, &shown, DownloadAsker::Read));

    // The cloud states another content: told, and remembered.
    assert_eq!(read(), Err(libc::ESTALE));
    assert_eq!(told(), (1, 2));

    // The account is signed out: the first read's failure is told, by its end alone.
    source.refuse(Some(|| SourceError::SignedOut("401".into())));
    assert_eq!(read(), Err(libc::EIO));
    assert_eq!(told(), (2, 3), "the first failure since OneDrive answered");
    for _read in 0..3 {
        assert_eq!(read(), Err(libc::EIO));
    }
    assert_eq!(told(), (2, 3), "the same failure stands: each read asks, none is told");
    assert!(fixture.download_states.is_another_content(&key_of(&shown)), "no answer voided what is remembered");

    // Another failure, by the errno the reads hear: told, once.
    source.refuse(Some(|| SourceError::NotFound("404".into())));
    assert_eq!((read(), read()), (Err(libc::ESTALE), Err(libc::ESTALE)));
    assert_eq!(told(), (3, 4));

    // The cloud answers, with another content again: no news. The failure that comes
    // after that answer is told again.
    source.refuse(None);
    assert_eq!(read(), Err(libc::ESTALE));
    assert_eq!(told(), (3, 4));
    source.refuse(Some(|| SourceError::NotFound("404".into())));
    assert_eq!((read(), read()), (Err(libc::ESTALE), Err(libc::ESTALE)));
    assert_eq!(told(), (4, 5));
    assert_eq!(report.transfers.list(), [], "none of these downloads left an entry of `Transfers`");

    // The cloud states the asked content again: told as any download.
    source.refuse(None);
    fixture.serve_content(item, b"the report");
    assert_eq!(read(), Ok(()));
    assert_eq!((count_events(EventKind::Failed), count_events(EventKind::Downloaded), count_announcements() - announced_before), (4, 1, 6));
}

/// Whoever reads the state of a file on the announcement of its download's end reads the
/// end, whatever the end: the download states say by then that it runs no more. Its waiter
/// hears after the announcement (#358).
#[test]
fn the_end_of_a_download_is_announced_once_its_states_say_it_runs_no_more() {
    let fixture = ItemFixture::new();
    let row = fixture.show_cloud_file("report.txt", b"the report");
    let (states, item) = (&fixture.download_states, row.local_item_id);
    let place = ItemPlace { parent_local_item_id: item, name: "report.txt".into() };
    let landed = ItemLandingOutcome::Landed { place: place.clone(), path: "report.txt".into() };
    let ends: [DownloadEnd; 4] = [Ok(landed), Ok(ItemLandingOutcome::Failed { errno: libc::EIO }), Err(DownloadRefusal::SignedOut), Err(DownloadRefusal::AnotherContent)];
    for end in ends {
        let (waiter, mut heard) = oneshot::channel();
        let ItemDownloadStart::Started { run, .. } = states.start_or_join(&key_of(&row), &DownloadAsker::Read, Some(waiter)) else { panic!("started") };
        assert!(states.is_downloading(item));

        let mut read_at_announcement = None;
        let announcement = ItemAnnouncement::ContentChanged { item, place: place.clone() };
        end_download(states, &run, &end, Some(announcement), |_| read_at_announcement = Some((states.is_downloading(item), heard.try_recv().is_ok())));
        assert_eq!(read_at_announcement, Some((false, false)), "{end:?}: no more downloading, and the waiter not told yet");
        assert_eq!(heard.try_recv(), Ok(decide_waiters_answer(&end)), "{end:?}: the waiter hears last");
    }
}

/// What a source refuses every fetch with; `None` for one that answers.
type Refusal = Option<fn() -> SourceError>;

/// A source that counts what it is asked: it answers through the fixture's, or refuses as
/// an account offline or signed out is refused.
struct CountedSource {
    inner: Arc<dyn ContentSource>,
    refusal: Refusal,
    fetches: AtomicUsize,
}

#[async_trait::async_trait]
impl ContentSource for CountedSource {
    async fn fetch(&self, item: &k1drive_cloud::CloudItemReference, from: u64, end: Option<u64>) -> Result<Fetched, SourceError> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        match self.refusal {
            Some(refusal) => Err(refusal()),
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

/// The whole download of an empty file asks the cloud nothing: its content is 0 bytes,
/// whole as it is. It lands as any download does, offline and signed out too: told as
/// downloaded and never as failed, announced at its start and at its end, with no slot of
/// the pool and no entry of `Transfers`.
#[test]
fn an_empty_file_lands_with_nothing_asked_of_cloud_offline_and_signed_out_too() {
    let cases: [(&str, Refusal); 3] = [
        ("OneDrive answers", None),
        ("offline", Some(|| SourceError::Transient("connection refused".into()))),
        ("signed out", Some(|| SourceError::SignedOut("401".into()))),
    ];
    for (case, refusal) in cases {
        let fixture = ItemFixture::new();
        let empty = fixture.show_cloud_file("empty.txt", b"");
        let source = Arc::new(CountedSource { inner: fixture.content_source(), refusal, fetches: AtomicUsize::new(0) });
        let report = make_report(&fixture);
        let (downloader, _) = make_downloader_reporting_to(&fixture, Arc::clone(&source) as Arc<dyn ContentSource>, report.clone());
        let count_events = |kind: EventKind| report.activity.recent(100).expect("the activity kept in memory").iter().filter(|event| event.kind == kind).count();
        let count_announcements = || fixture.inotify_bridge.list_queued().iter().flatten().filter(|announcement| matches!(announcement, ItemAnnouncement::ContentChanged { item, .. } if *item == empty.local_item_id)).count();

        assert_eq!(hear(ask(&downloader, &empty, DownloadAsker::Read)), Ok(()), "{case}");
        assert_eq!(source.fetches.load(Ordering::SeqCst), 0, "{case}: nothing is asked of OneDrive");
        assert_eq!(presence_of(&fixture, &empty), ContentPresence::OnDisk, "{case}");
        assert_eq!(fixture.read_disk_file("empty.txt").as_deref(), Some(&b""[..]), "{case}");
        assert_eq!((count_events(EventKind::Downloaded), count_events(EventKind::Failed), count_announcements()), (1, 0, 2), "{case}");
        assert_eq!((fixture.pool.held(Class::Open), report.transfers.list()), (0, vec![]), "{case}");
        fixture.assert_rows_and_disk_agree();
    }
}

/// `Transfers` shows a download for exactly as long as it holds its slot of the pool.
#[test]
fn a_download_is_shown_from_its_slot_to_its_landing() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("report.txt", b"the report");
    let (source, report) = (HeldSource::held(&fixture), make_report(&fixture));
    let (downloader, _) = make_downloader_reporting_to(&fixture, Arc::clone(&source) as Arc<dyn ContentSource>, report.clone());
    let path = fixture.folder().join("report.txt").display().to_string();
    let entry = |done: u64, open: bool| vec![Transfer { item: shown.local_item_id, path: path.clone(), done, total: 10, open }];
    let held = || fixture.pool.held(Class::Open) + fixture.pool.held(Class::Download);
    let mut ends = report.transfer_ends.subscribe();

    // The slot is held and the cloud has answered nothing yet: shown, by the row's size.
    let heard = ask(&downloader, &shown, DownloadAsker::Read);
    wait_until_it_writes(&fixture, &shown);
    assert_eq!((held(), report.transfers.list()), (1, entry(0, true)), "shown before the first answer");
    let id = *report.transfers.subscribe().borrow().keys().next().expect("listed");

    // The bytes are all here and the landing waits for the write-operation thread: shown.
    let (let_thread_go, thread_held) = mpsc::channel::<()>();
    let (tell_taken, thread_taken) = mpsc::channel::<()>();
    fixture.write_operation_thread.run(move || {
        let _ = tell_taken.send(());
        let _ = thread_held.recv();
    });
    thread_taken.recv().expect("the thread took the job that holds it");
    source.let_go();
    wait_until("the landing's job is queued", || fixture.write_operation_thread.count_queued_jobs() == 1);
    assert_eq!((held(), report.transfers.list()), (1, entry(10, true)), "shown while it is checked and put in place");

    // Landed, and the row written: gone with the slot, and told done.
    let_thread_go.send(()).expect("the thread is let go");
    assert_eq!(hear(heard), Ok(()));
    assert_eq!(presence_of(&fixture, &shown), ContentPresence::OnDisk);
    assert_eq!((held(), report.transfers.list()), (0, Vec::new()));
    assert_eq!(ends.try_recv().ok(), Some(TransferEnd { direction: Direction::Download, id, path, outcome: k1drive_dbus::TransferOutcome::Done, reason: String::new() }));
    assert!(ends.try_recv().is_err(), "told once");
}

/// The causes the plan was woken by since this was asked last; none when it was not.
fn take_wake_causes(fixture: &ItemFixture) -> BTreeSet<WakeCause> {
    let wake = Arc::clone(&fixture.sync_plan_wake);
    fixture.runtime().block_on(async move { tokio::time::timeout(Duration::ZERO, wake.wait()).await.unwrap_or_default() })
}

/// A pinned file that lands for a program wakes the plan, an empty one too, which takes no
/// slot; nothing else that ends does: a file no pin holds for, a download that fails, a
/// landing as the plan's step, whose end wakes the plan.
#[test]
fn a_pinned_file_that_lands_for_a_program_wakes_the_plan() {
    let fixture = ItemFixture::new();
    let source = HeldSource::open(&fixture);
    let downloader = make_downloader(&fixture, &source);
    let show_pinned = |path: &str, content: &[u8]| {
        let row = fixture.show_cloud_file(path, content);
        let item = row.local_item_id;
        fixture.write_rows(move |store| store.item_store().set_item_pin(item, true));
        row
    };
    let landed_by_plan = show_pinned("by-plan.txt", b"by the plan");
    let (read, empty, failed) = (show_pinned("read.txt", b"read"), show_pinned("empty.txt", b""), show_pinned("failed.txt", b"failed"));
    let not_pinned = fixture.show_cloud_file("not-pinned.txt", b"not pinned");
    take_wake_causes(&fixture);
    let pinned_file_landed = BTreeSet::from([WakeCause::PinnedFileLanded]);

    assert_eq!(hear(ask(&downloader, &read, DownloadAsker::Read)), Ok(()));
    assert_eq!(take_wake_causes(&fixture), pinned_file_landed, "a pinned file a program read");
    assert_eq!(hear(ask(&downloader, &empty, DownloadAsker::FilesInterface)), Ok(()));
    assert_eq!(take_wake_causes(&fixture), pinned_file_landed, "an empty pinned file");

    assert_eq!(hear(ask(&downloader, &not_pinned, DownloadAsker::Read)), Ok(()));
    assert_eq!(take_wake_causes(&fixture), BTreeSet::new(), "a file no pin holds for");
    source.refuse(Some(|| SourceError::SignedOut("401".into())));
    assert_eq!(hear(ask(&downloader, &failed, DownloadAsker::Read)), Err(libc::EIO));
    assert_eq!(take_wake_causes(&fixture), BTreeSet::new(), "a download that failed");
    source.refuse(None);
    begin_download_step(&fixture, &landed_by_plan);
    let landed = fixture.runtime().block_on(downloader.download_and_land(to_download(&landed_by_plan), ItemVersions::of(&landed_by_plan)));
    assert!(matches!(landed, Ok(ItemLandingOutcome::Landed { .. })), "{landed:?}");
    assert_eq!(take_wake_causes(&fixture), BTreeSet::new(), "a landing as the plan's step");
    assert_eq!([&read, &empty, &not_pinned, &landed_by_plan].map(|row| presence_of(&fixture, row)), [ContentPresence::OnDisk; 4]);
}

#[test]
fn a_download_that_fails_is_shown_while_it_is_tried_and_leaves_no_entry() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("report.txt", b"the report");
    let (source, report) = (HeldSource::held(&fixture), make_report(&fixture));
    let (downloader, _) = make_downloader_reporting_to(&fixture, Arc::clone(&source) as Arc<dyn ContentSource>, report.clone());
    source.refuse(Some(|| SourceError::SignedOut("401".into())));
    let mut ends = report.transfer_ends.subscribe();

    let heard = ask(&downloader, &shown, DownloadAsker::Read);
    wait_until_it_writes(&fixture, &shown);
    assert_eq!(report.transfers.list().len(), 1, "tried: it holds a slot");
    source.let_go();
    assert_eq!(hear(heard), Err(libc::EIO));
    assert_eq!(report.transfers.list(), []);
    // A read waited for it: it failed, and says why.
    let end = ends.try_recv().expect("its end is told as its entry goes");
    assert_eq!((end.outcome, end.reason.as_str()), (k1drive_dbus::TransferOutcome::Failed, "signed-out"));
}

#[test]
fn a_download_that_waits_for_its_slot_is_not_shown() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("pinned.txt", b"pinned");
    let (source, report) = (HeldSource::open(&fixture), make_report(&fixture));
    let (downloader, _) = make_downloader_reporting_to(&fixture, Arc::clone(&source) as Arc<dyn ContentSource>, report.clone());
    let transfers = report.transfers.subscribe();
    // "Pause syncing": the pool hands out no slot of the plan's class.
    fixture.pool.set_paused(true);
    begin_download_step(&fixture, &shown);

    let heard = ask(&downloader, &shown, plan_pin(&shown));
    wait_until("the download waits for its slot", || fixture.pool.waiting());
    assert!(!transfers.has_changed().unwrap(), "held back: no slot, no entry, not even for a moment");

    // Given its slot: a pinned file's download, shown and landed.
    fixture.pool.set_paused(false);
    assert_eq!(hear(heard), Ok(()));
    assert!(transfers.has_changed().unwrap(), "it was shown once it had its slot");
    assert_eq!(report.transfers.list(), []);
}

/// A report whose wait is the fixture's (`ItemFixture::start_throttle_wait`) and whose
/// activity keeps the events of the fixture's folder.
fn make_report_with_wait(fixture: &ItemFixture) -> Report {
    fixture.sync_state.update(|s| s.folder.root_path = fixture.folder().display().to_string());
    Report { activity: Arc::new(activity::Activity::new(fixture.sync_state.clone())), ..fixture.report() }
}

fn refused_file(fixture: &ItemFixture) -> String {
    fixture.sync_state.get().transfers.retry_after_refusal
}

#[test]
fn a_program_is_the_asker_of_every_download_but_the_plans_pin() {
    let shown = ItemFixture::new().show_cloud_file("a.txt", b"a");
    for asker in [DownloadAsker::Read, DownloadAsker::OpenForWriting, DownloadAsker::FilesInterface] {
        assert_eq!(decide_content_asker(&asker), ContentAsker::Program, "{asker:?}");
    }
    assert_eq!(decide_content_asker(&plan_pin(&shown)), ContentAsker::BackgroundWork);
}

#[test]
fn a_download_a_program_asks_for_during_the_wait_is_refused_at_once_and_fetches_nothing() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("a.txt", b"the content");
    let source = HeldSource::open(&fixture);
    let (downloader, _) = make_downloader_reporting_to(&fixture, Arc::clone(&source) as Arc<dyn ContentSource>, fixture.report());
    fixture.start_throttle_wait(300);

    for asker in [DownloadAsker::Read, DownloadAsker::OpenForWriting, DownloadAsker::FilesInterface] {
        assert_eq!(hear_soon(&fixture, ask(&downloader, &shown, asker.clone())), Some(Err(THROTTLE_WAIT_ERRNO)), "{asker:?}");
    }
    assert_eq!(fixture.fixture_content_source().list_fetches().len(), 0, "OneDrive is not asked");
    assert!(fixture.download_states.find_running_download(&key_of(&shown)).is_none(), "and no download was started");
    assert_eq!(fixture.read_disk_file("a.txt"), None);

    // The wait is over: the same asking downloads the file.
    fixture.start_throttle_wait(0);
    assert_eq!(hear(ask(&downloader, &shown, DownloadAsker::OpenForWriting)), Ok(()));
    assert_eq!(fixture.read_disk_file("a.txt").as_deref(), Some(&b"the content"[..]));
}

#[test]
fn a_download_that_waits_for_its_slot_is_given_up_when_the_wait_starts() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("a.txt", b"the content");
    let source = HeldSource::open(&fixture);
    let (downloader, _) = make_downloader_reporting_to(&fixture, Arc::clone(&source) as Arc<dyn ContentSource>, fixture.report());
    // Every slot a file being opened may take is held: the pool's size and its reserve.
    let held: Vec<Slot> = std::iter::from_fn(|| fixture.pool.try_acquire_sized(Class::Open, Size::Small)).collect();
    assert!(!held.is_empty());

    let heard = ask(&downloader, &shown, DownloadAsker::OpenForWriting);
    wait_until("the download waits for its slot", || fixture.pool.waiting());
    fixture.start_throttle_wait(300);

    assert_eq!(hear_soon(&fixture, heard), Some(Err(THROTTLE_WAIT_ERRNO)), "not kept for the wait");
    wait_until("its place in the pool's line is given up", || !fixture.pool.waiting());
    assert_eq!(fixture.fixture_content_source().list_fetches().len(), 0);
}

#[test]
fn a_download_cloud_has_not_answered_is_given_up_when_the_wait_starts() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("a.txt", b"the content");
    let source = HeldSource::held(&fixture);
    let (downloader, _) = make_downloader_reporting_to(&fixture, Arc::clone(&source) as Arc<dyn ContentSource>, fixture.report());

    let heard = ask(&downloader, &shown, DownloadAsker::OpenForWriting);
    wait_until_it_writes(&fixture, &shown);
    fixture.start_throttle_wait(300);

    assert_eq!(hear_soon(&fixture, heard), Some(Err(THROTTLE_WAIT_ERRNO)), "OneDrive has not answered: not waited for");
    assert_eq!(fixture.read_disk_file("a.txt"), None);
    wait_until("the pool has its slot back", || fixture.pool.held(Class::Open) == 0);

    // After the wait the file is downloaded as always.
    fixture.start_throttle_wait(0);
    source.let_go();
    assert_eq!(hear(ask(&downloader, &shown, DownloadAsker::OpenForWriting)), Ok(()));
    assert_eq!(fixture.read_disk_file("a.txt").as_deref(), Some(&b"the content"[..]));
}

#[test]
fn the_plans_download_waits_the_wait_out() {
    let fixture = ItemFixture::new();
    let shown = fixture.show_cloud_file("pinned.txt", b"pinned");
    let source = HeldSource::held(&fixture);
    let (downloader, _) = make_downloader_reporting_to(&fixture, Arc::clone(&source) as Arc<dyn ContentSource>, fixture.report());
    fixture.start_throttle_wait(300);
    begin_download_step(&fixture, &shown);
    let (plans, file) = (Arc::clone(&downloader), to_download(&shown));
    let planned_from = ItemVersions::of(&shown);
    let step = fixture.runtime().spawn(async move { plans.download_and_land(file, planned_from).await });
    // Started in the wait, and it waits for the cloud's answer: nobody waits for it.
    wait_until_it_writes(&fixture, &shown);

    // A program that asks for the same file meanwhile is refused, and joins nothing.
    assert_eq!(hear_soon(&fixture, ask(&downloader, &shown, DownloadAsker::OpenForWriting)), Some(Err(THROTTLE_WAIT_ERRNO)));
    assert!(!step.is_finished(), "the plan's download goes on");

    source.let_go();
    assert!(matches!(fixture.runtime().block_on(step).expect("the step's task"), Ok(ItemLandingOutcome::Landed { .. })));
    assert_eq!(fixture.read_disk_file("pinned.txt").as_deref(), Some(&b"pinned"[..]));
}

#[test]
fn the_first_file_refused_during_a_wait_is_told_and_no_failure_is_recorded() {
    let fixture = ItemFixture::new();
    let (first, second) = (fixture.show_cloud_file("first.xlsx", b"first"), fixture.show_cloud_file("second.docx", b"second"));
    let (source, report) = (HeldSource::held(&fixture), make_report_with_wait(&fixture));
    let (downloader, _) = make_downloader_reporting_to(&fixture, Arc::clone(&source) as Arc<dyn ContentSource>, report.clone());
    let count_failures = || report.activity.recent(100).expect("the activity kept in memory").iter().filter(|event| event.kind == EventKind::Failed).count();
    let path_of = |name: &str| fixture.folder().join(name).display().to_string();

    // A download under way when the wait starts: its file is the wait's refusal.
    let heard = ask(&downloader, &first, DownloadAsker::Read);
    wait_until_it_writes(&fixture, &first);
    fixture.start_throttle_wait(300);
    assert_eq!(hear_soon(&fixture, heard), Some(Err(THROTTLE_WAIT_ERRNO)));
    assert_eq!(refused_file(&fixture), path_of("first.xlsx"));

    // Every other refusal of the same wait tells nothing more.
    assert_eq!(hear_soon(&fixture, ask(&downloader, &second, DownloadAsker::OpenForWriting)), Some(Err(THROTTLE_WAIT_ERRNO)));
    fixture.runtime().block_on(downloader.tell_throttle_refusal(second.local_item_id));
    assert_eq!(refused_file(&fixture), path_of("first.xlsx"));
    assert_eq!(count_failures(), 0, "a refusal for the wait is no failed download");

    // The next wait has its own: here a download that was not started.
    fixture.start_throttle_wait(0);
    assert_eq!(refused_file(&fixture), "");
    fixture.start_throttle_wait(30);
    assert_eq!(hear_soon(&fixture, ask(&downloader, &second, DownloadAsker::OpenForWriting)), Some(Err(THROTTLE_WAIT_ERRNO)));
    wait_until("the refused file is told", || refused_file(&fixture) == path_of("second.docx"));
    assert_eq!(count_failures(), 0);
}

/// Any answer of the cloud's within the time reached it, a refusal too; a transient failure, which
/// is what a connection that cannot be made ends as, and no answer in time did not.
#[tokio::test]
async fn a_question_reached_the_cloud_where_it_answered_anything_in_time() {
    let answered = || Ok(Fetched { served_from: 0, size: Some(1), mtime: SystemTime::UNIX_EPOCH, version: None, stream: Box::new(std::io::Cursor::new(vec![0])) });
    let refused = |error: SourceError| Ok(Err(error));
    assert!(decide_is_reached(&Ok(answered())));
    for error in [SourceError::NotFound(String::new()), SourceError::AnotherContent(String::new()), SourceError::SignedOut(String::new()), SourceError::Throttled { detail: String::new(), retry_after: None }] {
        assert!(decide_is_reached(&refused(error)));
    }
    assert!(!decide_is_reached(&refused(SourceError::Transient("no route".into()))));
    let late = tokio::time::timeout(Duration::ZERO, std::future::pending::<Result<Fetched, SourceError>>()).await;
    assert!(!decide_is_reached(&late));
}
