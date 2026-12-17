use std::sync::Mutex;

use futures_util::TryStreamExt;

use super::*;

/// Bytes `0..size` of a pattern no two reads of which are alike.
fn content(size: usize) -> Arc<dyn UploadContent> {
    Arc::new(Bytes::from((0..size).map(|at| (at % 251) as u8).collect::<Vec<u8>>()))
}

/// A content whose reads fail with `why` from `failing_at` on, and that keeps the offsets read.
struct FailingContent {
    bytes: Bytes,
    failing_at: u64,
    why: ContentNotRead,
    read_at: Mutex<Vec<u64>>,
}

#[async_trait]
impl UploadContent for FailingContent {
    async fn read(&self, offset: u64, len: usize) -> Result<Bytes, ContentNotRead> {
        self.read_at.lock().unwrap().push(offset);
        match offset >= self.failing_at {
            true => Err(self.why),
            false => self.bytes.read(offset, len).await,
        }
    }
}

#[test]
fn a_part_of_no_bytes_is_refused() {
    assert!(UploadPart::new(content(10), 4, 0).is_none());
    let part = UploadPart::new(content(10), 4, 6).expect("a part of 6 bytes");
    assert_eq!((part.offset(), part.length(), part.end()), (4, 6, 10));
}

#[tokio::test]
async fn a_part_is_read_in_reads_of_at_most_read_bytes_each_counted() {
    let size = 3 * UploadPart::READ + 100;
    let whole = content(size);
    let pool = TransferPool::new(4);
    let part = UploadPart::new(Arc::clone(&whole), 100, (size - 100) as u64).unwrap();

    let reads: Vec<Bytes> = part.reads(Arc::clone(&pool)).try_collect().await.expect("the reads");

    assert_eq!(reads.iter().map(Bytes::len).collect::<Vec<_>>(), [UploadPart::READ, UploadPart::READ, UploadPart::READ]);
    assert_eq!(reads.concat(), whole.read(100, size - 100).await.unwrap(), "the part's bytes, in order");
    assert_eq!(pool.throughput().up_moved, (size - 100) as u64, "each read counted once");
    let again: Vec<Bytes> = part.reads(Arc::clone(&pool)).try_collect().await.expect("the reads of a second send");
    assert_eq!((again.concat(), pool.throughput().up_moved), (reads.concat(), 2 * (size - 100) as u64), "a second send reads the content again");
}

#[tokio::test]
async fn a_read_that_fails_ends_the_reads_with_why() {
    for why in [ContentNotRead::Changed, ContentNotRead::Failed { errno: 5 }, ContentNotRead::Ended] {
        let bytes = Bytes::from(vec![7; 2 * UploadPart::READ]);
        let failing = Arc::new(FailingContent { bytes, failing_at: UploadPart::READ as u64, why, read_at: Mutex::default() });
        let pool = TransferPool::new(4);
        let part = UploadPart::new(Arc::clone(&failing) as Arc<dyn UploadContent>, 0, 2 * UploadPart::READ as u64).unwrap();

        let reads: Vec<Result<Bytes, ContentNotRead>> = futures_util::StreamExt::collect(part.reads(Arc::clone(&pool))).await;

        assert_eq!(reads.iter().map(|read| read.as_ref().map(Bytes::len)).collect::<Vec<_>>(), [Ok(UploadPart::READ), Err(&why)]);
        assert_eq!((failing.read_at.lock().unwrap().clone(), pool.throughput().up_moved), (vec![0, UploadPart::READ as u64], UploadPart::READ as u64), "nothing read or counted after it");
    }
    assert_eq!(Bytes::from_static(b"abc").read(2, 2).await, Err(ContentNotRead::Changed), "bytes in memory that end before the read");
}

/// An error that holds another as its source, as the HTTP client's errors hold a body's.
#[derive(Debug)]
struct Wrapping(Box<dyn Error + Send + Sync>);

impl std::fmt::Display for Wrapping {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a request failed")
    }
}

impl Error for Wrapping {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(self.0.as_ref())
    }
}

#[test]
fn why_a_read_failed_is_found_among_an_errors_sources() {
    let why = ContentNotRead::Failed { errno: 5 };
    let sent = Wrapping(Box::new(Wrapping(Box::new(why))));
    assert_eq!(ContentNotRead::find_in(&sent), Some(&why));
    assert_eq!(ContentNotRead::find_in(&why), Some(&why));
    let other = Wrapping(Box::new(std::io::Error::other("a dropped connection")));
    assert_eq!(ContentNotRead::find_in(&other), None);
}
