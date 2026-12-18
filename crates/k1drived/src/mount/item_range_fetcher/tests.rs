
use k1drive_tree::{ContentVersion, DriveId, CloudItemId, CloudItemReference};

use super::*;
use crate::mount::range_readers::tests::range_readers;
use crate::content_source::source::{Fetched, SourceError};

/// The wait of an account the cloud asked nothing of.
fn no_throttle_wait() -> ThrottleWait {
    ThrottleWait::new(crate::status::snapshot::SyncStateHandle::new(Default::default()))
}

fn range_source(item_id: &str) -> RangeSource {
    RangeSource {
        cloud_item: CloudItemReference { drive_id: DriveId::new("drive").unwrap(), item_id: CloudItemId::new(item_id) },
        content: ContentVersion::Hashed { size: 10, mtime: 1_700_000_000, mtime_nsec: 0, hash: None, content_tag: Some("c1".into()) },
    }
}

// The fetch, with the fixture's content source: what it serves by item id, and what it
// was asked.

use std::time::Duration;

use crate::mount::item_fixture::{ContentRefusal, FixtureContentSource};
use crate::content_source::source::Version;

const MTIME: i64 = 1_700_000_000;
/// The item the ranges are of: named in the journal alone.
const ITEM: LocalItemId = LocalItemId::ROOT;

fn fetcher(source: Arc<dyn ContentSource>) -> ItemRangeFetcher {
    let (_pool, range_readers) = range_readers();
    ItemRangeFetcher::new(range_readers, source, no_throttle_wait())
}

/// The content a reader opened: ten bytes, with the content tag `c1`.
fn opened() -> RangeSource {
    range_source("A1")
}

fn version(content_tag: &str) -> Option<Version> {
    Some(Version { content_tag: content_tag.into(), hash: None })
}

/// A source that restarts the body at 0 whatever was asked, as a server that answers
/// `200` to a range request does, and serves more than was asked.
struct RestartingSource;

#[async_trait::async_trait]
impl ContentSource for RestartingSource {
    async fn fetch(&self, _item: &k1drive_cloud::CloudItemReference, _from: u64, _end: Option<u64>) -> Result<Fetched, SourceError> {
        Ok(Fetched { served_from: 0, size: Some(10), mtime: UNIX_EPOCH + Duration::from_secs(MTIME as u64), version: None, stream: Box::new(std::io::Cursor::new(b"0123456789".to_vec())) })
    }

    fn content_hasher(&self) -> Box<dyn k1drive_cloud::ContentHasher> {
        Box::new(k1drive_onedrive::quickxor::QuickXor::new())
    }

    fn content_hasher_at(&self, offset: u64) -> Option<Box<dyn k1drive_cloud::ContentHasher>> {
        Some(Box::new(k1drive_onedrive::quickxor::QuickXor::at(offset)))
    }
}

#[tokio::test]
async fn a_stream_that_starts_elsewhere_than_asked_is_an_error() {
    let range_fetcher = fetcher(Arc::new(RestartingSource));
    assert_eq!(range_fetcher.fetch_range(ITEM, &opened(), 4, 6).await, Err(RangeRefusal::Failed { errno: libc::EIO }), "never the bytes of another offset");
    // From the start the stream is the one asked for; no more than was asked is read.
    assert_eq!(range_fetcher.fetch_range(ITEM, &opened(), 0, 4).await, Ok(b"0123".to_vec()));
}

/// A source whose answer starts where it was asked and ends after two bytes, as a
/// connection that is cut does.
struct CutSource;

#[async_trait::async_trait]
impl ContentSource for CutSource {
    async fn fetch(&self, _item: &k1drive_cloud::CloudItemReference, from: u64, _end: Option<u64>) -> Result<Fetched, SourceError> {
        let served: Vec<u8> = b"0123456789".iter().copied().skip(from as usize).take(2).collect();
        Ok(Fetched { served_from: from, size: None, mtime: UNIX_EPOCH + Duration::from_secs(MTIME as u64), version: None, stream: Box::new(std::io::Cursor::new(served)) })
    }

    fn content_hasher(&self) -> Box<dyn k1drive_cloud::ContentHasher> {
        Box::new(k1drive_onedrive::quickxor::QuickXor::new())
    }

    fn content_hasher_at(&self, offset: u64) -> Option<Box<dyn k1drive_cloud::ContentHasher>> {
        Some(Box::new(k1drive_onedrive::quickxor::QuickXor::at(offset)))
    }
}

#[tokio::test]
async fn an_answer_that_ends_before_the_end_asked_is_an_error() {
    let range_fetcher = fetcher(Arc::new(CutSource));
    assert_eq!(range_fetcher.fetch_range(ITEM, &opened(), 4, 8).await, Err(RangeRefusal::Failed { errno: libc::EIO }), "never a part as if it were the range");
    assert_eq!(range_fetcher.fetch_range(ITEM, &opened(), 8, 10).await, Ok(b"89".to_vec()), "a range that is answered whole is given");
}

#[tokio::test]
async fn a_source_that_fails_is_an_error_of_the_read() {
    let source = Arc::new(FixtureContentSource::default());
    source.serve("A1", b"0123456789", MTIME, version("c1"));
    source.refuse("A1", Some(ContentRefusal::Transient));
    let range_fetcher = fetcher(Arc::clone(&source) as Arc<dyn ContentSource>);
    assert_eq!(range_fetcher.fetch_range(ITEM, &opened(), 2, 6).await, Err(RangeRefusal::Failed { errno: libc::EIO }));
}

#[test]
fn an_answer_tells_another_content_by_its_content_tag_else_by_its_size_and_time_and_one_that_says_nothing_tells_none() {
    let opened = opened().content;
    let answer = |size: Option<u64>, mtime, content_tag: Option<&str>| RangeAnswerFacts { size, mtime, content_tag: content_tag.map(Into::into) };
    // The content tags decide when both sides have one, whatever the size and the time say.
    assert!(!decide_is_another_content(&answer(Some(10), MTIME, Some("c1")), &opened));
    assert!(!decide_is_another_content(&answer(None, 0, Some("c1")), &opened));
    assert!(!decide_is_another_content(&answer(Some(0), 0, Some("c1")), &opened));
    assert!(!decide_is_another_content(&answer(Some(10), MTIME + 60, Some("c1")), &opened), "the time of a content can be set; its content tag is the content's");
    assert!(decide_is_another_content(&answer(Some(10), MTIME, Some("c2")), &opened));
    // No content tag on one side: the size and the time in whole seconds.
    assert!(!decide_is_another_content(&answer(Some(10), MTIME, None), &opened));
    assert!(decide_is_another_content(&answer(Some(11), MTIME, None), &opened));
    assert!(decide_is_another_content(&answer(Some(10), MTIME + 1, None), &opened));
    let without_content_tag = ContentVersion::Hashed { size: 10, mtime: MTIME, mtime_nsec: 0, hash: None, content_tag: None };
    assert!(!decide_is_another_content(&answer(Some(10), MTIME, Some("c2")), &without_content_tag), "the limit: the same size and time read as the same content");
    assert!(decide_is_another_content(&answer(Some(11), MTIME, Some("c2")), &without_content_tag));
    // Only what was said is held against the content: a size that was not said is not a
    // size of 0, and a time that was not said is no time.
    assert!(!decide_is_another_content(&answer(None, MTIME, None), &opened), "no size said: the time alone");
    assert!(decide_is_another_content(&answer(None, MTIME + 1, None), &opened));
    assert!(!decide_is_another_content(&answer(Some(10), 0, None), &opened), "no time said: the size alone");
    // A size of 0 that was said is a size: the file was emptied in the cloud.
    assert!(decide_is_another_content(&answer(Some(0), 0, None), &opened), "0 said against a content that has bytes");
    let empty = ContentVersion::Hashed { size: 0, mtime: MTIME, mtime_nsec: 0, hash: None, content_tag: None };
    assert!(!decide_is_another_content(&answer(Some(0), MTIME, None), &empty), "an empty file is 0 bytes long");
    assert!(decide_is_another_content(&answer(Some(5), MTIME, None), &empty));
    // An answer that says nothing of the item, as the source over Graph's: no other
    // content is told by it.
    assert!(!decide_is_another_content(&answer(None, 0, None), &opened));
    assert!(!decide_is_another_content(&answer(None, 0, None), &without_content_tag));
}

/// A fetcher over `source` with a wait of its own, and the state the wait is published in.
fn fetcher_with_wait(source: Arc<dyn ContentSource>) -> (ItemRangeFetcher, crate::status::snapshot::SyncStateHandle) {
    let (_pool, range_readers) = range_readers();
    let state = crate::status::snapshot::SyncStateHandle::new(Default::default());
    (ItemRangeFetcher::new(range_readers, source, ThrottleWait::new(state.clone())), state)
}

fn publish_wait(state: &crate::status::snapshot::SyncStateHandle, seconds_left: u32) {
    state.set_throughput(k1drive_cloud::transfer_pool::Throughput { retry_after: seconds_left, ..Default::default() });
}

/// A source that never answers, as a request that waits out a throttle does; and one
/// that says the throttle itself.
struct SilentSource;

#[async_trait::async_trait]
impl ContentSource for SilentSource {
    async fn fetch(&self, _item: &k1drive_cloud::CloudItemReference, _from: u64, _end: Option<u64>) -> Result<Fetched, SourceError> {
        std::future::pending().await
    }

    fn content_hasher(&self) -> Box<dyn k1drive_cloud::ContentHasher> {
        Box::new(k1drive_onedrive::quickxor::QuickXor::new())
    }

    fn content_hasher_at(&self, offset: u64) -> Option<Box<dyn k1drive_cloud::ContentHasher>> {
        Some(Box::new(k1drive_onedrive::quickxor::QuickXor::at(offset)))
    }
}

struct ThrottledSource;

#[async_trait::async_trait]
impl ContentSource for ThrottledSource {
    async fn fetch(&self, _item: &k1drive_cloud::CloudItemReference, _from: u64, _end: Option<u64>) -> Result<Fetched, SourceError> {
        Err(SourceError::Throttled { detail: "429".into(), retry_after: None })
    }

    fn content_hasher(&self) -> Box<dyn k1drive_cloud::ContentHasher> {
        Box::new(k1drive_onedrive::quickxor::QuickXor::new())
    }

    fn content_hasher_at(&self, offset: u64) -> Option<Box<dyn k1drive_cloud::ContentHasher>> {
        Some(Box::new(k1drive_onedrive::quickxor::QuickXor::at(offset)))
    }
}

#[tokio::test]
async fn a_range_asked_when_the_wait_starts_is_refused_and_not_waited_for() {
    let (range_fetcher, state) = fetcher_with_wait(Arc::new(SilentSource));
    let read = tokio::spawn(async move { range_fetcher.fetch_range(ITEM, &opened(), 2, 6).await });
    tokio::task::yield_now().await;
    assert!(!read.is_finished(), "OneDrive has not answered");
    publish_wait(&state, 300);
    let refused = tokio::time::timeout(Duration::from_secs(5), read).await.expect("given up when the wait starts").unwrap();
    assert_eq!(refused, Err(RangeRefusal::ThrottleWait));

    // A source that says the throttle itself: the same refusal.
    let (range_fetcher, _state) = fetcher_with_wait(Arc::new(ThrottledSource));
    assert_eq!(range_fetcher.fetch_range(ITEM, &opened(), 2, 6).await, Err(RangeRefusal::ThrottleWait));
}
