use std::time::Duration;

use super::*;
use crate::status::snapshot::{UploadQueueStatus, PauseStatus, TransferStatus};
use k1drive_cloud::transfer_pool::{Direction, TransferPool, STILL_AFTER};
use k1drive_tree::{LocalItemId, PinnedFilesToDownload};

const MIB: u64 = 1024 * 1024;

fn uploading(pending: u32, bytes: u64, sent: u64) -> SyncSnapshot {
    let upload_queue = UploadQueueStatus { pending_count: pending, pending_bytes: bytes, uploads: vec![k1drive_dbus::rows::Transfer { id: 0, path: "/r/big.bin".into(), done: sent, total: 8 * MIB }], ..UploadQueueStatus::default() };
    SyncSnapshot { upload_queue, ..SyncSnapshot::default() }
}

/// Uploads: the changes not uploaded yet, less what the uploads under way have sent; done
/// is this run's bytes; the time left comes from the pool's average — on a paused clock,
/// one MiB a second for four seconds — and is gone once nothing has moved for 10 s.
#[tokio::test(start_paused = true)]
async fn uploads_left_done_and_time_left_follow_the_pool() {
    let pool = TransferPool::starting_at(4, 64);
    let mut counter = Counter::default();
    let mut s = uploading(6, 20 * MIB, 0);
    s.transfers.throughput = pool.throughput();
    let up = counter.count(&s, &BTreeMap::new()).up;
    assert_eq!(up, Totals { left_count: 6, left_bytes: 20 * MIB, done_bytes: 0, time_left: 0 }, "nothing moved yet");

    for _ in 0..4 {
        pool.moved(Direction::Up, MIB);
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    let mut s = uploading(6, 20 * MIB, 4 * MIB);
    s.transfers.throughput = pool.throughput();
    let up = counter.count(&s, &BTreeMap::new()).up;
    assert_eq!(up, Totals { left_count: 6, left_bytes: 16 * MIB, done_bytes: 4 * MIB, time_left: 16 });

    // Paused, or during the cloud's `Retry-After`: no time left, the rest as it was.
    let paused = SyncSnapshot { pause: PauseStatus { paused_until: Some(0), ..PauseStatus::default() }, ..s.clone() };
    assert_eq!(counter.count(&paused, &BTreeMap::new()).up, Totals { time_left: 0, ..up });
    let mut throttled = s.clone();
    throttled.transfers.throughput.retry_after = 30;
    assert_eq!(counter.count(&throttled, &BTreeMap::new()).up, Totals { time_left: 0, ..up });

    // Nothing moved for ten seconds: no time left either.
    tokio::time::sleep(STILL_AFTER).await;
    s.transfers.throughput = pool.throughput();
    assert_eq!(counter.count(&s, &BTreeMap::new()).up, Totals { time_left: 0, ..up });
}

/// What waits for space, or is too big for it, is kept back: not left.
#[test]
fn changes_waiting_for_space_are_not_left() {
    let mut counter = Counter::default();
    let mut s = uploading(5, 50 * MIB, 0);
    s.upload_queue.uploads.clear();
    s.upload_queue.space_waiting_count = 3;
    s.upload_queue.space_waiting_bytes = 30 * MIB;
    s.upload_queue.too_big_count = 1;
    s.upload_queue.too_big_bytes = 15 * MIB;
    let up = counter.count(&s, &BTreeMap::new()).up;
    assert_eq!((up.left_count, up.left_bytes), (1, 5 * MIB));

    s.upload_queue.pending_count = 4;
    s.upload_queue.pending_bytes = 45 * MIB;
    assert_eq!(counter.count(&s, &BTreeMap::new()).up, Totals::default(), "all of it kept back");
}

/// Done goes back to 0 when nothing is left — what is kept back does not hold it — and
/// the next run counts from there.
#[test]
fn done_starts_again_when_nothing_is_left() {
    let mut counter = Counter::default();
    let mut s = uploading(2, 10 * MIB, 0);
    s.upload_queue.uploads.clear();
    s.transfers.throughput.up_moved = 7 * MIB;
    assert_eq!(counter.count(&s, &BTreeMap::new()).up.done_bytes, 7 * MIB, "since the daemon started");

    let kept_back = SyncSnapshot {
        upload_queue: UploadQueueStatus { blocked_count: 3, ..UploadQueueStatus::default() },
        transfers: TransferStatus { throughput: s.transfers.throughput, ..TransferStatus::default() },
        ..SyncSnapshot::default()
    };
    assert_eq!(counter.count(&kept_back, &BTreeMap::new()).up, Totals::default());

    s.transfers.throughput.up_moved = 9 * MIB;
    assert_eq!(counter.count(&s, &BTreeMap::new()).up.done_bytes, 2 * MIB, "this run only");
}

/// The totals reach the published state, and follow it.
#[tokio::test(start_paused = true)]
async fn the_totals_are_published_and_kept_up_to_date() {
    let state = SyncStateHandle::new(SyncSnapshot::default());
    let transfers = Transfers::default();
    let task = tokio::spawn(run(state.clone(), transfers.clone()));
    state.update(|s| {
        s.upload_queue.pending_count = 2;
        s.upload_queue.pending_bytes = MIB;
    });
    tokio::time::sleep(k1drive_cloud::transfer_pool::PUBLISH_EVERY * 2).await;
    assert_eq!((state.get().transfers.queue.up.left_count, state.get().transfers.queue.up.left_bytes), (2, MIB));

    // A directory was pinned: all of it is left before any download runs.
    state.update(|s| s.transfers.pinned_files_to_download = pinned(1..=2500, 5000 * MIB));
    tokio::time::sleep(k1drive_cloud::transfer_pool::PUBLISH_EVERY * 2).await;
    assert_eq!((state.get().transfers.queue.down.left_count, state.get().transfers.queue.down.left_bytes), (2500, 5000 * MIB));
    let entry = transfers.start(LocalItemId::new(1), "/r/f.bin".into(), 3 * MIB, false);
    entry.progress(MIB, 3 * MIB);
    tokio::time::sleep(k1drive_cloud::transfer_pool::PUBLISH_EVERY * 2).await;
    assert_eq!((state.get().transfers.queue.down.left_count, state.get().transfers.queue.down.left_bytes), (2500, 4999 * MIB), "a download under way is still left, less what it received");
    drop(entry);
    state.update(|s| s.transfers.pinned_files_to_download = PinnedFilesToDownload::default());
    tokio::time::sleep(k1drive_cloud::transfer_pool::PUBLISH_EVERY * 2).await;
    assert_eq!(state.get().transfers.queue.down, Totals::default());
    task.abort();
}

/// The pinned files `numbers` miss, of `bytes` together.
fn pinned(numbers: std::ops::RangeInclusive<i64>, bytes: u64) -> PinnedFilesToDownload {
    PinnedFilesToDownload { items: std::sync::Arc::new(numbers.map(LocalItemId::new).collect()), bytes }
}

/// A download of the file `item` that received `done` of `total` bytes, in an open's slot
/// when `open`.
fn transfer(item: i64, done: u64, total: u64, open: bool) -> Transfer {
    Transfer { item: LocalItemId::new(item), path: "/r/f.bin".into(), done, total, open }
}

/// What is left to download is the pinned files with no content here, whether or not their
/// downloads run and whatever slot those run in, and each other file that downloads now,
/// once: twelve pinned files of 2 MiB are missing, and file 100 is not pinned.
#[test]
fn a_file_is_left_to_download_once_whether_it_is_pinned_opened_or_both() {
    let twelve = pinned(1..=12, 24 * MIB);
    let none = PinnedFilesToDownload::default();
    let of = |transfers: &[Transfer]| transfers.iter().cloned().zip(0u64..).map(|(t, id)| (id, t)).collect::<BTreeMap<u64, Transfer>>();

    assert_eq!(count_downloads_left(&none, &of(&[])), (0, 0), "nothing pinned is missing and nothing downloads");
    assert_eq!(count_downloads_left(&twelve, &of(&[])), (12, 24 * MIB), "pinned a moment ago: no download runs yet");
    assert_eq!(count_downloads_left(&twelve, &of(&[transfer(1, MIB, 2 * MIB, false)])), (12, 23 * MIB), "one of the twelve, by its step");
    assert_eq!(count_downloads_left(&twelve, &of(&[transfer(1, MIB, 2 * MIB, true)])), (12, 23 * MIB), "one of the twelve, opened: not counted again");
    assert_eq!(count_downloads_left(&twelve, &of(&[transfer(100, MIB, 4 * MIB, true)])), (13, 27 * MIB), "another file, opened");
    assert_eq!(count_downloads_left(&twelve, &of(&[transfer(1, MIB, 2 * MIB, true), transfer(100, MIB, 4 * MIB, true)])), (13, 26 * MIB), "both");
    assert_eq!(count_downloads_left(&none, &of(&[transfer(100, MIB, 4 * MIB, true)])), (1, 3 * MIB), "a file being opened counts while it downloads");
    assert_eq!(count_downloads_left(&none, &of(&[transfer(100, MIB, 4 * MIB, false)])), (1, 3 * MIB), "its pin taken off while it downloads for a program");
    // A download is shown for as long as it holds its slot. All bytes here, being checked
    // and put in place: still a file left, with none of its bytes left.
    assert_eq!(count_downloads_left(&none, &of(&[transfer(100, 4 * MIB, 4 * MIB, true)])), (1, 0), "a file whose download finishes");
    assert_eq!(count_downloads_left(&twelve, &of(&[transfer(1, 2 * MIB, 2 * MIB, false)])), (12, 22 * MIB), "a pinned file whose download finishes");
    assert_eq!(count_downloads_left(&none, &of(&[transfer(100, 0, 0, true)])), (1, 0), "a size not known yet");
    assert_eq!(count_downloads_left(&none, &of(&[transfer(100, MIB, 4 * MIB, true), transfer(100, MIB, 4 * MIB, true)])), (1, 6 * MIB), "two downloads of one file, of its old content and its new");
    // Two pinned files of 10 MiB; the first changed in OneDrive while a program read it, and
    // the plan downloads its new content beside the old one: the old one's bytes are of no file.
    let changed = [transfer(1, 8 * MIB, 10 * MIB, true), transfer(1, 2 * MIB, 10 * MIB, false)];
    assert_eq!(count_downloads_left(&pinned(1..=2, 20 * MIB), &of(&changed)), (2, 18 * MIB), "two downloads of one pinned file: the latest is taken off");
    // A download that received more than the store counts of its file: nothing below 0.
    assert_eq!(count_downloads_left(&pinned(1..=1, MIB), &of(&[transfer(1, 2 * MIB, 2 * MIB, false)])), (1, 0));
}
