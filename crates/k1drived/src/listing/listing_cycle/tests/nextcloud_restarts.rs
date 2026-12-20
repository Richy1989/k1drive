//! The listing of a Nextcloud drive over a daemon that is killed and started again: the store
//! is a file, opened anew by every life of the daemon, and nothing else is kept between two. A
//! page is written in one transaction, so a life that ends at each of its requests in turn ends at
//! every point a kill can leave the store at.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use futures_util::StreamExt;
use k1drive_nextcloud::fake_nextcloud::{FakeNextcloud, Files};
use k1drive_nextcloud::WebDavClient;
use k1drive_tree::{CloudItemReference, ConfirmedItem, ContentVersion, DriveId, ItemKind, ItemVersions, LocalItemId, LocalVersionChange, StepCommitOutcome};

use super::*;
use crate::cloud_service::DriveConnection;

/// How many cases run at once, with as many threads: more wake each other up and take longer.
const CASES_AT_ONCE: usize = 3;

/// The name of the file made here that no life sends.
const UNSENT: &str = "made here.txt";

/// What somebody else does on the server; nothing where what it is done to is not there.
type Change = (&'static str, fn(&mut Files));

const CHANGES: [Change; 9] = [
    ("nothing", |_| {}),
    ("a file deleted", |files| remove(files, "a/f.txt")),
    ("a folder deleted", |files| remove(files, "a/sub")),
    ("a file moved", |files| rename(files, "a/sub/g.txt", "b/g.txt")),
    ("a folder moved to one that is listed later", |files| rename(files, "a/sub", "b/deep/sub")),
    ("a folder moved to one that is listed earlier", |files| rename(files, "b/deep", "deep")),
    ("a file changed", |files| {
        if files.has("b/h.txt") {
            files.file("b/h.txt", "a longer content");
        }
    }),
    ("a folder made", |files| {
        files.folder("new");
        files.file("new/n.txt", "n");
    }),
    ("a folder deleted and another made in its name", |files| {
        remove(files, "a");
        files.folder("a");
        files.file("a/other.txt", "other");
    }),
];

fn remove(files: &mut Files, path: &str) {
    if files.has(path) {
        files.remove(path);
    }
}

fn rename(files: &mut Files, from: &str, to: &str) {
    if files.has(from) && !files.has(to) && to.rsplit_once('/').is_none_or(|(folder, _)| files.has(folder)) {
        files.rename(from, to);
    }
}

/// A drive, the store of its folder, and no daemon.
struct Dead {
    fake: FakeNextcloud,
    /// What every life asks with. It keeps nothing of the drive, and is slow to make.
    client: WebDavClient,
    directory: tempfile::TempDir,
    is_read_only: AtomicBool,
    /// The sending holds of the life that runs now.
    holds: Arc<Mutex<Option<Arc<SendingHolds>>>>,
}

impl Dead {
    async fn over(fill: impl FnOnce(&mut Files)) -> Self {
        let fake = FakeNextcloud::start().await;
        fake.change(fill);
        Self { client: fake.client(), fake, directory: tempfile::tempdir().unwrap(), is_read_only: AtomicBool::new(false), holds: Arc::default() }
    }

    /// A drive that was never listed.
    async fn unlisted() -> Self {
        Self::over(|files| {
            for folder in ["a", "a/sub", "b", "b/deep"] {
                files.folder(folder);
            }
            for file in ["a/f.txt", "a/sub/g.txt", "b/h.txt", "b/deep/i.txt", "top.txt"] {
                files.file(file, file);
            }
        })
        .await
    }

    /// The same drive, listed whole, with a file made here that is not sent.
    async fn listed() -> Self {
        let dead = Self::unlisted().await;
        dead.live().await.unwrap();
        let place = ItemPlace { parent_local_item_id: LocalItemId::ROOT, name: UNSENT.into() };
        let content = ContentVersion::ChangedHere { size: 3, mtime: 1, mtime_nsec: 0, change_count: 1 };
        dead.write(|store| store.item_store().apply(&LocalVersionChange::Made { kind: ItemKind::File, place, content: Some(content), is_name_ignored: false, replaced: None }));
        dead
    }

    fn sha1(&self, content: &str) -> Option<k1drive_tree::ContentHash> {
        let mut hasher = DriveConnection::new(self.client.clone()).open().content_hasher();
        hasher.update(content.as_bytes());
        Some(hasher.finish())
    }

    fn store_path(&self) -> PathBuf {
        self.directory.path().join("tree.db")
    }

    /// The store, with no daemon.
    fn write<T>(&self, work: impl FnOnce(&mut TreeStore) -> Result<T, TreeError>) -> T {
        work(&mut TreeStore::open(&self.store_path()).unwrap()).unwrap()
    }

    /// One life of the daemon: one cycle.
    async fn live(&self) -> Result<ListingCycleReport, CycleError> {
        self.live_for(1).await.pop().unwrap()
    }

    /// One life of so many cycles, whether they fail or not.
    async fn live_for(&self, cycles: usize) -> Vec<Result<ListingCycleReport, CycleError>> {
        let store = Store::new(TreeStore::open(&self.store_path()).unwrap());
        let mut results = Vec::new();
        let sending_holds = Arc::new(SendingHolds::new(Arc::new(SyncPlanWake::new())));
        sending_holds.set_folder_read_only(self.is_read_only.load(Ordering::Relaxed));
        *self.holds.lock().unwrap() = Some(Arc::clone(&sending_holds));
        {
            let cycle = ListingCycle::new(ListingCycleSetup {
                drives: crate::cloud_drives::CloudDrives::new(DriveConnection::new(self.client.clone()).open()),
                shared_folder_states: Arc::new(crate::sync_parts::shared_folder_states::SharedFolderStates::new(Arc::new(crate::clock::unix_now))),
                store: store.clone(),
                sync_plan_wake: Arc::new(SyncPlanWake::new()),
                state: SyncStateHandle::new(SyncSnapshot::default()),
                drive_record: None,
                neighbours: None,
                report: Report::nowhere(),
                after_listing: None,
                sending_holds,
            });
            for _ in 0..cycles {
                results.push(cycle.run(&CancellationToken::new()).await);
            }
        }
        store.close().await;
        results
    }

    /// One life, ended at its request of the number `at`, which nothing answers any more;
    /// whether it came so far.
    async fn live_until_request(&self, at: usize) -> bool {
        let is_killed = Arc::new(AtomicBool::new(false));
        let mut requests = 0;
        self.fake.on_request({
            let is_killed = Arc::clone(&is_killed);
            move |files, _, _| {
                requests += 1;
                if requests == at {
                    is_killed.store(true, Ordering::SeqCst);
                    files.fail_with(Some(ResponseTemplate::new(500)));
                }
            }
        });
        let result = self.live().await;
        self.fake.on_request(|_, _, _| {});
        self.fake.change(|files| files.fail_with(None));
        let is_killed = is_killed.load(Ordering::SeqCst);
        assert_eq!(result.is_err(), is_killed, "{result:?}");
        is_killed
    }

    /// What the rows say the drive has: the path and the size of every item but the root, by its id.
    fn rows(&self) -> BTreeMap<String, (String, Option<u64>)> {
        let items: BTreeMap<LocalItemId, Item> = self.write(|store| store.item_store().list_items()).into_iter().map(|item| (item.local_item_id, item)).collect();
        let place = |item: &Item| item.cloud.as_ref().and_then(|cloud| cloud.place.clone());
        let mut rows = BTreeMap::new();
        for item in items.values() {
            let Some(mut at) = place(item) else { continue };
            let mut path = at.name.to_string_lossy().into_owned();
            // While a listing is under way two folders may be said to be in each other.
            for _ in 0..items.len() {
                let Some(above) = place(&items[&at.parent_local_item_id]) else { break };
                path = format!("{}/{path}", above.name.to_string_lossy());
                at = above;
            }
            let size = item.cloud.as_ref().and_then(|cloud| cloud.content.as_ref()).map(ContentVersion::size);
            rows.insert(item.cloud_item.as_ref().unwrap().item_id.as_str().to_owned(), (path, size));
        }
        rows
    }

    /// What the server has, as [`rows`](Self::rows) tells it.
    fn drive(&self) -> BTreeMap<String, (String, Option<u64>)> {
        self.fake.change(|files| files.paths().into_iter().map(|path| (files.id(&path), (path.clone(), files.content_len(&path).map(|len| len as u64)))).collect())
    }

    fn unsent(&self) -> Vec<String> {
        let unsent = self.write(|store| store.item_store().list_unsent(None, 10));
        unsent.into_iter().map(|item| item.local.unwrap().place.unwrap().name.to_string_lossy().into_owned()).collect()
    }

    /// How many folders were listed so far.
    fn listed_count(&self) -> usize {
        self.fake.change(|files| files.count("LIST", ""))
    }
}

/// `first` happens, a life is killed at the request `at`, `second` happens, another is killed at
/// the same request, and a third ends by itself: whether the first came so far. What was known and
/// is still on the server is never said to be gone, and in the end the rows are the drive's.
async fn run_case(dead: &Dead, first: Change, at: usize, second: Change) -> bool {
    let case = format!("{}, killed at request {at}, {}", first.0, second.0);
    let keeps_what_is_there = |before: &BTreeMap<String, (String, Option<u64>)>| {
        let (rows, drive) = (dead.rows(), dead.drive());
        let lost: Vec<_> = before.keys().filter(|id| drive.contains_key(*id) && !rows.contains_key(*id)).collect();
        assert!(lost.is_empty(), "{case}: {lost:?} of {drive:?} are said to be gone: {rows:?}");
    };
    let (known, unsent) = (dead.rows(), dead.unsent());
    dead.fake.change(first.1);
    let was_killed = dead.live_until_request(at).await;
    keeps_what_is_there(&known);
    let known = dead.rows();
    dead.fake.change(second.1);
    dead.live_until_request(at).await;
    keeps_what_is_there(&known);
    dead.live().await.unwrap_or_else(|error| panic!("{case}: {error:?}"));
    assert_eq!(dead.rows(), dead.drive(), "{case}");
    assert_eq!(dead.unsent(), unsent, "{case}");
    was_killed
}

/// Every one of `cases` with a kill at its first request, its second, and so on until a life ends
/// before it is killed. `make` gives each the drive it begins with.
async fn run_cases<F>(cases: Vec<(Change, Change)>, make: fn() -> F)
where
    F: std::future::Future<Output = Dead> + Send + 'static,
{
    let kills: Vec<usize> = futures_util::stream::iter(cases)
        .map(|(first, second)| async move {
            // A task of its own: what reads the store holds its thread.
            let kills = tokio::spawn(async move {
                let mut at = 1;
                while run_case(&make().await, first, at, second).await {
                    at += 1;
                }
                at - 1
            });
            kills.await.unwrap_or_else(|failed| std::panic::resume_unwind(failed.into_panic()))
        })
        .buffer_unordered(CASES_AT_ONCE)
        .collect()
        .await;
    assert!(kills.iter().all(|kills| *kills >= 2), "each was killed at several points: {kills:?}");
}

/// Every change before the kill with every change after it.
fn every_pair() -> impl Iterator<Item = (Change, Change)> {
    CHANGES.iter().flat_map(|first| CHANGES.iter().map(|second| (*first, *second)))
}

/// Each change alone, before the kill or after it, and every pair of those that take an item from
/// its folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn a_daemon_killed_at_any_point_of_a_listing_of_changes_ends_with_what_the_drive_has() {
    let takes_away = |change: &Change| ["deleted", "moved"].iter().any(|word| change.0.contains(word));
    let is_alone = |first: &Change, second: &Change| first.0 == CHANGES[0].0 || second.0 == CHANGES[0].0;
    let cases: Vec<_> = every_pair().filter(|(first, second)| is_alone(first, second) || (takes_away(first) && takes_away(second))).collect();
    assert_eq!(cases.len(), 17 + 36);
    run_cases(cases, Dead::listed).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "takes a minute: the pairs the test above leaves out"]
async fn a_daemon_killed_at_any_point_after_any_pair_of_changes_ends_with_what_the_drive_has() {
    run_cases(every_pair().collect(), Dead::listed).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn a_daemon_killed_at_any_point_of_its_first_listing_ends_with_what_the_drive_has() {
    run_cases(CHANGES.iter().map(|second| (CHANGES[0], *second)).collect(), Dead::unlisted).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn a_daemon_killed_at_any_point_of_a_full_listing_asked_for_ends_with_what_the_drive_has() {
    let make = || async {
        let dead = Dead::listed().await;
        dead.write(|store| store.item_store().request_full_listing(FullListingCause::BoundByMarkAtStart(k1drive_tree::CloudFileSystemId::OWN)));
        dead
    };
    run_cases(CHANGES.iter().flat_map(|change| [(*change, CHANGES[0]), (CHANGES[0], *change)]).collect(), make).await;
}

/// An item a step sent is in the rows and in no listing. Deleted on the server before one had it,
/// it is gone here all the same: also when the step writes that it was sent only after a listing
/// that had it no more, whose tags are the server's then.
#[tokio::test]
async fn an_item_sent_before_a_restart_and_deleted_there_before_a_listing_is_gone() {
    for is_listed_before in [false, true] {
        send_and_delete(is_listed_before).await;
    }
}

/// What the step that sent `sent.txt` into `folder` writes once it is answered.
fn commit_sent(store: &std::path::Path, folder: &CloudItemReference, sent: &CloudItemReference) {
    let mut store = TreeStore::open(store).unwrap();
    let mut items = store.item_store();
    let shown = ItemVersions::of(&items.find_bound_item(folder).unwrap().unwrap());
    assert_eq!(items.commit_show_item(&shown, false).unwrap(), StepCommitOutcome::Written);
    let parent = shown.local_item_id;
    let place = ItemPlace { parent_local_item_id: parent, name: "sent.txt".into() };
    let content = ContentVersion::ChangedHere { size: 4, mtime: 1, mtime_nsec: 0, change_count: 1 };
    let made = items.apply(&LocalVersionChange::Made { kind: ItemKind::File, place, content: Some(content), is_name_ignored: false, replaced: None }).unwrap();
    let planned = ItemVersions::of(&items.find_item(made).unwrap().unwrap());
    let content = ContentVersion::Hashed { size: 4, mtime: 1, mtime_nsec: 0, hash: None, content_tag: Some("sent".into()) };
    let confirmed = ConfirmedItem { item: sent.clone(), parent: folder.clone(), name: "sent.txt".into(), web_link_extension: None, content: Some(content), item_tag: "sent".into() };
    assert_eq!(items.commit_send_new_file(&planned, folder, "sent.txt".as_ref(), &confirmed, None).unwrap(), StepCommitOutcome::Written);
}

async fn send_and_delete(is_listed_before: bool) {
    for at in 1.. {
        let dead = Dead::listed().await;
        dead.fake.change(|files| files.file("b/sent.txt", "sent"));
        let drive = DriveId::new(dead.write(|store| store.drive_id()).unwrap()).unwrap();
        let reference = |path: &str| CloudItemReference { drive_id: drive.clone(), item_id: CloudItemId::new(dead.fake.id(path)) };
        let (folder, sent) = (reference("b"), reference("b/sent.txt"));
        if is_listed_before {
            dead.fake.change(|files| files.remove("b/sent.txt"));
            dead.live().await.unwrap();
        }
        commit_sent(&dead.store_path(), &folder, &sent);
        assert!(dead.rows().contains_key(sent.item_id.as_str()));
        dead.fake.change(|files| remove(files, "b/sent.txt"));
        let was_killed = dead.live_until_request(at).await;
        dead.live().await.unwrap();
        assert_eq!(dead.rows(), dead.drive(), "killed at request {at}, listed before: {is_listed_before}");
        if !was_killed {
            return;
        }
    }
}

/// The page is older than what a step wrote, and the item is deleted before it is read again: one
/// cycle ends with that, and the next, of the same daemon, finds it gone and nothing else.
#[tokio::test]
async fn an_item_deleted_as_it_is_read_again_is_gone_with_the_next_cycle() {
    let dead = Dead::listed().await;
    dead.fake.change(|files| files.file("b/sent.txt", "sent"));
    let drive = DriveId::new(dead.write(|store| store.drive_id()).unwrap()).unwrap();
    let reference = |path: &str| CloudItemReference { drive_id: drive.clone(), item_id: CloudItemId::new(dead.fake.id(path)) };
    let (folder, sent, store) = (reference("b"), reference("b/sent.txt"), dead.store_path());
    let (mut is_sent, is_reread) = (false, Arc::new(AtomicBool::new(false)));
    dead.fake.on_request({
        let is_reread = Arc::clone(&is_reread);
        move |files, method, path| {
            if !is_sent && method == "PROPFIND" && path == "b" {
                is_sent = true;
                commit_sent(&store, &folder, &sent);
            } else if path == "b/sent.txt" && files.has(path) {
                files.remove("b/sent.txt");
                is_reread.store(true, Ordering::SeqCst);
            }
        }
    });
    let results = dead.live_for(2).await;
    assert!(is_reread.load(Ordering::SeqCst), "it was read again: {results:?}");
    assert!(matches!(&results[0], Err(CycleError::Offline(_))), "{results:?}");
    assert!(results[1].is_ok(), "{results:?}");
    assert_eq!(dead.rows(), dead.drive());
}

/// What is in a folder the server refuses to list stays known over restarts, and what is gone from
/// it is found once it can be listed again, though the folder's own tag did not move since.
#[tokio::test]
async fn a_refused_folder_stays_as_it_was_over_restarts_until_it_can_be_listed() {
    let dead = Dead::listed().await;
    let known = dead.rows();
    dead.fake.change(|files| {
        files.remove("a/sub/g.txt");
        files.refuse_to_list(Some("a/sub"));
    });
    for _ in 0..3 {
        dead.live().await.unwrap();
        assert_eq!(dead.rows(), known, "refused, what is in it is not said to be gone");
    }
    dead.fake.change(|files| files.refuse_to_list(None));
    dead.live().await.unwrap();
    assert_eq!(dead.rows(), dead.drive());
}

/// Where no tag moves, a full listing that is asked for finds what changed.
#[tokio::test]
async fn a_full_listing_asked_for_finds_what_no_tag_told() {
    let dead = Dead::listed().await;
    dead.fake.change(|files| files.remove_unseen("a/f.txt"));
    dead.write(|store| store.item_store().request_full_listing(FullListingCause::BoundByMarkAtStart(k1drive_tree::CloudFileSystemId::OWN)));
    dead.live().await.unwrap();
    assert_eq!(dead.rows(), dead.drive());
}

/// The older state is no change somebody made: nothing here is taken for deleted, by a listing of
/// changes or a full one, over restarts too. Once the server is at its state again, the folder goes on.
#[tokio::test]
async fn a_server_put_back_from_a_backup_takes_nothing_away() {
    for is_full in [false, true] {
        let dead = Dead::listed().await;
        let (known, unsent) = (dead.rows(), dead.unsent());
        dead.fake.change(|files| {
            files.remove("a/sub");
            files.file("b/h.txt", "older");
            files.say_restored("after the backup");
        });
        if is_full {
            dead.write(|store| store.item_store().request_full_listing(FullListingCause::BoundByMarkAtStart(k1drive_tree::CloudFileSystemId::OWN)));
        }
        for _ in 0..3 {
            let error = dead.live().await.unwrap_err();
            assert_eq!(error, CycleError::ServerRestored, "it is said, over a restart too");
            assert!(error.blocking());
            assert_eq!((dead.rows(), dead.unsent()), (known.clone(), unsent.clone()));
        }
        dead.fake.change(|files| files.say_restored(""));
        dead.live().await.unwrap();
        assert_eq!(dead.rows(), dead.drive());
    }
}

/// So too where the first listing was cut short.
#[tokio::test]
async fn a_server_put_back_before_the_first_listing_ended_takes_nothing_away() {
    let dead = Dead::unlisted().await;
    assert!(dead.live_until_request(6).await);
    let known = dead.rows();
    assert!(!known.is_empty());
    dead.fake.change(|files| {
        files.remove("a");
        files.say_restored("after the backup");
    });
    assert_eq!(dead.live().await.unwrap_err(), CycleError::ServerRestored);
    assert_eq!(dead.rows(), known);
}

/// A cycle that comes too early asks nothing, not even whose drive it is.
#[tokio::test]
async fn a_server_that_asked_to_wait_hears_nothing_of_the_cycles_until_then() {
    let dead = Dead::listed().await;
    let known = dead.rows();
    dead.fake.change(|files| {
        files.remove("a/f.txt");
        files.fail_with(Some(ResponseTemplate::new(429).insert_header("retry-after", "2")));
    });
    assert!(matches!(dead.live().await, Err(CycleError::Offline(_))));
    dead.fake.requests().await;
    assert!(matches!(dead.live().await, Err(CycleError::Offline(_))));
    assert_eq!(dead.fake.requests().await, Vec::<String>::new());
    assert_eq!(dead.rows(), known);
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
    dead.fake.change(|files| files.fail_with(None));
    dead.live().await.unwrap();
    assert_eq!(dead.rows(), dead.drive());
}

#[tokio::test]
async fn a_daemon_started_again_lists_only_what_changed() {
    let dead = Dead::listed().await;
    let before = dead.listed_count();
    dead.live().await.unwrap();
    assert_eq!(dead.listed_count() - before, 0, "nothing changed");
    dead.fake.change(|files| files.file("b/deep/new.txt", "new"));
    dead.live().await.unwrap();
    assert_eq!(dead.listed_count() - before, 3, "the root, b and b/deep");
    assert_eq!(dead.rows(), dead.drive());
}

#[tokio::test]
async fn a_first_listing_that_was_killed_goes_on_where_it_stood() {
    const FOLDERS: usize = 200;
    let dead = Dead::over(|files| files.fill((0..FOLDERS).map(|number| (format!("d{number:03}"), None)))).await;
    assert!(dead.live_until_request(FOLDERS * 3 / 4).await);
    let before = dead.listed_count();
    dead.live().await.unwrap();
    let again = dead.listed_count() - before;
    assert!(again < FOLDERS / 2, "{again} of {FOLDERS} folders are listed again");
    assert_eq!(dead.rows(), dead.drive());
}

/// Uploads `abc` in the place of the file made here, its answer lost; `change` is what the server
/// does meanwhile. Then only a listing runs: the row's content, as the cloud has it.
async fn list_after_a_lost_upload(dead: &Dead, change: impl FnOnce(&mut Files)) -> ContentVersion {
    use k1drive_cloud::{CloudDrive, UploadPart, UploadTarget};
    let drive = k1drive_nextcloud::NextcloudDrive::new(dead.client.clone());
    // As a step's drive, which the folder's listing cycle gave its rows.
    let store = Store::new(TreeStore::open(&dead.store_path()).unwrap());
    let known: Arc<dyn KnownFolders> = Arc::new(RowsOfStore::new(store.clone()));
    drive.compare_with(Arc::downgrade(&known));
    let target = UploadTarget::NewFile { parent: CloudItemId::new(dead.fake.id("")), name: UNSENT.into(), requested_id: None };
    let session = drive.open_upload(&target, 3, 1).await.unwrap();
    dead.fake.change(|files| {
        files.lose_answers("PUT", 1);
        change(files);
    });
    let part = UploadPart::new(Arc::new(bytes::Bytes::from("abc")), 0, 3).unwrap();
    assert!(matches!(drive.send_upload_part(&target, &session, &part).await, Err(CloudError::Transient(_))));
    drop((drive, known));
    store.close().await;
    dead.live().await.unwrap();
    let cloud_id = CloudItemId::new(dead.fake.id(UNSENT));
    let rows = dead.write(|store| store.item_store().list_items());
    let listed = rows.iter().find(|row| row.cloud_item.as_ref().is_some_and(|item| item.item_id == cloud_id)).unwrap();
    listed.cloud.as_ref().unwrap().content.clone().unwrap()
}

/// The server kept the supplied digest even though it corrupted the first byte of this upload.
#[tokio::test]
async fn a_listing_after_a_lost_upload_cannot_prove_the_wrong_bytes_synced() {
    let dead = Dead::listed().await;
    let listed = list_after_a_lost_upload(&dead, |files| files.damages = true).await;
    let held = dead.fake.change(|files| files.text(UNSENT)).unwrap();
    assert_ne!(held, "abc");
    assert!(matches!(&listed, ContentVersion::Hashed { hash, .. } if *hash == dead.sha1(&held)), "the hash of what is there: {listed:?}");
    let rows = dead.write(|store| store.item_store().list_items());
    let local = rows.iter().find(|row| row.local.as_ref().and_then(|here| here.place.as_ref()).is_some_and(|place| place.name == UNSENT)).unwrap();
    let content = local.local.as_ref().unwrap().content.as_ref().unwrap();
    assert_eq!(dead.write(|store| store.item_store().commit_freed_content(local.local_item_id, content)), StepCommitOutcome::RowsChanged);
    assert_eq!(dead.unsent(), [UNSENT]);
}

#[tokio::test]
async fn a_listing_after_a_lost_upload_knows_the_content_that_arrived() {
    let dead = Dead::listed().await;
    let listed = list_after_a_lost_upload(&dead, |_| {}).await;
    assert!(matches!(&listed, ContentVersion::Hashed { hash, .. } if *hash == dead.sha1("abc")), "{listed:?}");
    // Asked for that one file, and not for those nothing is unsent of.
    assert_eq!(dead.fake.change(|files| files.count("PATCH", "")), 1);
}

/// The server would keep the hash it is asked to take.
#[tokio::test]
async fn a_listing_of_a_read_only_folder_reads_the_content_that_arrived_and_changes_nothing() {
    let dead = Dead::listed().await;
    dead.is_read_only.store(true, Ordering::Relaxed);
    let listed = list_after_a_lost_upload(&dead, |_| {}).await;
    assert!(matches!(&listed, ContentVersion::Hashed { hash, .. } if *hash == dead.sha1("abc")), "{listed:?}");
    assert_eq!(dead.fake.change(|files| (files.count("PATCH", ""), files.count("GET", UNSENT))), (0, 1));
}

/// The folder is made read-only while the listing looks for the file whose hash it asks for: the
/// server is not asked to change it, and the hash is taken of a download.
#[tokio::test]
async fn a_listing_paused_while_it_looks_for_a_file_changes_no_hash() {
    let dead = Dead::listed().await;
    let holds = Arc::clone(&dead.holds);
    dead.fake.on_request(move |_, method, _| {
        // Looked for by its id, once the choice was made.
        if method == "SEARCH" {
            if let Some(holds) = holds.lock().unwrap().as_ref() {
                holds.set_folder_read_only(true);
            }
        }
    });
    let listed = list_after_a_lost_upload(&dead, |_| {}).await;
    assert!(matches!(&listed, ContentVersion::Hashed { hash, .. } if *hash == dead.sha1("abc")), "{listed:?}");
    assert_eq!(dead.fake.change(|files| (files.count("PATCH", ""), files.count("GET", UNSENT))), (0, 1));
}

#[tokio::test]
async fn a_content_whose_hash_is_not_told_is_listed_without_one() {
    let dead = Dead::listed().await;
    dead.fake.on_request(|files, method, _| files.fail_with((method == "PATCH").then(|| wiremock::ResponseTemplate::new(500))));
    let listed = list_after_a_lost_upload(&dead, |_| {}).await;
    assert!(matches!(&listed, ContentVersion::Hashed { hash: None, .. }), "{listed:?}");
    assert_eq!(dead.unsent(), [UNSENT]);
}
