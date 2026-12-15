//! The bytes of a file that is not on disk, asked of the cloud as a range, by the item's
//! binding and the content the reader opened.
//!
//! **State owned:** none of its own: the files being read as ranges are `range_readers`',
//! keyed by the binding's item id (`RangeSource::cloud_item`), which is what the
//! content source is asked by; what the content source remembers between two reads is
//! the source's.
//!
//! **Answers for:** a read of a file not on disk: the ranges come from the cloud
//! (`docs/design/mount.md` §5.1); the
//! range is of the content the handle was opened as, never of whatever the cloud has by
//! then at the size the mount shows.
//!
//! **Tested without the rest**, with a content source the test holds:
// test: a_stream_that_starts_elsewhere_than_asked_is_an_error
// test: an_answer_tells_another_content_by_its_content_tag_else_by_its_size_and_time_and_one_that_says_nothing_tells_none
// test: a_source_that_fails_is_an_error_of_the_read
// test: a_range_asked_when_the_wait_starts_is_refused_and_not_waited_for
// test: an_answer_that_ends_before_the_end_asked_is_an_error

use std::sync::Arc;
use std::time::UNIX_EPOCH;

use konedrive_tree::{ContentVersion, LocalItemId};

use super::errno::to_raw_errno;
use crate::content_source::source::{Fetched, SourceError};

use super::item_read_origin::RangeSource;
use super::range_readers::RangeReaders;
use crate::content_source::source::ContentSource;
use crate::status::throttle_wait::{ContentAsker, ThrottleWait};

/// Why a range did not come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RangeRefusal {
    /// The cloud has another content of the item than the one the reader opened: `ESTALE`.
    AnotherContent,
    /// The source failed: the errno.
    Failed { errno: i32 },
    /// The cloud asked the account to wait, and the cloud is not asked for the range until
    /// the wait is over: `errno::THROTTLE_WAIT_ERRNO`.
    ThrottleWait,
}

/// What the answer to a range says of the item it is a range of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RangeAnswerFacts {
    /// The item's size, when the source says it.
    pub(super) size: Option<u64>,
    /// The item's modification time in Unix seconds; 0 from a source that does not say.
    pub(super) mtime: i64,
    /// The tag of the content the bytes are of, when the source says it.
    pub(super) content_tag: Option<konedrive_tree::ContentTag>,
}

impl RangeAnswerFacts {
    fn of(fetched: &Fetched) -> Self {
        let mtime = fetched.mtime.duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64);
        RangeAnswerFacts { size: fetched.size, mtime, content_tag: fetched.version.as_ref().map(|version| version.content_tag.clone()) }
    }
}

/// Whether an answer that says `answer` is of another content than `content`, the one the
/// reader opened. Pure. The content tags decide when both sides have one. Else the size and the
/// time in whole seconds do, each when the answer says it: what was not said disagrees
/// with nothing, and a size of 0 that was said is a size — against a content that has
/// bytes, another content. An answer with neither (`ContentSource::read_range` may leave
/// both out, and the source over the cloud does) says nothing, and tells no other content.
pub(super) fn decide_is_another_content(answer: &RangeAnswerFacts, content: &ContentVersion) -> bool {
    if let (Some(answered), ContentVersion::Hashed { content_tag: Some(opened), .. }) = (&answer.content_tag, content) {
        return answered != opened;
    }
    let is_another_size = answer.size.is_some_and(|size| size != content.size());
    let is_another_time = answer.mtime != 0 && answer.mtime != content.mtime().0;
    is_another_size || is_another_time
}

/// The range fetcher of one mount.
pub(crate) struct ItemRangeFetcher {
    range_readers: Arc<RangeReaders>,
    source: Arc<dyn ContentSource>,
    throttle_wait: ThrottleWait,
}

impl ItemRangeFetcher {
    /// Made by the mount's build. `new` and `forget_ranges` are filled first, with the
    /// daemon's leaves (the steps towards the folder call `forget_ranges`); `fetch_range`
    /// with the reading requests.
    pub(super) fn new(range_readers: Arc<RangeReaders>, source: Arc<dyn ContentSource>, throttle_wait: ThrottleWait) -> Self {
        ItemRangeFetcher { range_readers, source, throttle_wait }
    }

    /// The bytes of `source` from `from` up to `end`, all of them: an answer that ends
    /// before `end` fails the read (`EIO`), and no part of it is given. Asks the content source by the
    /// binding's item id (`ContentSource::read_range`; the drive is the account's until
    /// the source can ask by drive), and tells another content by what the answer says of
    /// the item's size and version against `source.content`
    /// ([`decide_is_another_content`]). A source that says the cloud has no such file any
    /// more (`SourceError::NotFound`), or another content (`SourceError::AnotherContent`),
    /// is another content too: the one the reader opened is not there. While the range is fetched the item counts as being read
    /// (`RangeReaders`), which holds the background downloads back. `item` is named in
    /// the journal.
    ///
    /// **While the cloud asks the account to wait** (`status::throttle_wait`) the range is
    /// refused at once ([`RangeRefusal::ThrottleWait`]), and one whose asking is under way
    /// when the wait starts — it waits for the reader's slot of the pool, or the cloud has
    /// not answered it — is given up then: a program is never kept for the wait. An
    /// answer whose bytes come is read to its end, wait or no wait. A source that says the
    /// throttle itself (`SourceError::Throttled`: the drive waited out as much as it
    /// does) is the same refusal.
    ///
    /// **The limit:** a drive whose range answers say no size, no time and no content tag
    /// (OneDrive's) tells another content through them only by not having the file; a
    /// content the cloud replaced is read as the one opened until the listing's step
    /// changes the row (`decide_not_on_disk_read_origin` then says `ESTALE`). And where a
    /// source says a size and a time and no content tag, a content of the same size and time
    /// reads as the same content.
    // A range answer may name no version (OneDrive's): another content is told after the
    // answer, not by a refused request (`docs/limitations/F297.md`).
    pub(super) async fn fetch_range(&self, item: LocalItemId, source: &RangeSource, from: u64, end: u64) -> Result<Vec<u8>, RangeRefusal> {
        use tokio::io::AsyncReadExt;
        let cloud_item_id = source.cloud_item.item_id.as_str();
        let asked = std::time::Instant::now();
        let asking = async {
            let active_read = self.range_readers.begin_read(cloud_item_id).await;
            (self.source.read_range(cloud_item_id, from, end).await, active_read)
        };
        let (fetched, _active_read) = match self.throttle_wait.ask_unless_refused(ContentAsker::Program, asking).await {
            Ok(answered) => answered,
            Err(seconds_left) => {
                tracing::info!("a range of item {item} was not fetched: the cloud asked to wait, {seconds_left} s are left");
                return Err(RangeRefusal::ThrottleWait);
            }
        };
        let fetched = match fetched {
            Ok(fetched) => fetched,
            Err(SourceError::NotFound(detail) | SourceError::AnotherContent(detail)) => {
                tracing::info!("a range of item {item} was not fetched: the cloud does not have the content that was opened: {detail}");
                return Err(RangeRefusal::AnotherContent);
            }
            // A sign-out and a throttle are no other content: the read fails, and is asked again.
            Err(SourceError::Throttled { detail, .. }) => {
                tracing::warn!("a range of item {item} was not fetched: {detail}");
                return Err(RangeRefusal::ThrottleWait);
            }
            Err(SourceError::Transient(detail) | SourceError::SignedOut(detail)) => {
                tracing::warn!("a range of item {item} was not fetched: {detail}");
                return Err(RangeRefusal::Failed { errno: libc::EIO });
            }
        };
        if decide_is_another_content(&RangeAnswerFacts::of(&fetched), &source.content) {
            tracing::info!("a range of item {item} is of another content than the one that was opened: nothing of it is read");
            return Err(RangeRefusal::AnotherContent);
        }
        if fetched.served_from != from {
            tracing::error!("item {item}: asked for byte {from} and got a stream starting at {}", fetched.served_from);
            return Err(RangeRefusal::Failed { errno: libc::EIO });
        }
        let mut bytes = Vec::with_capacity(end.saturating_sub(from) as usize);
        let answered = asked.elapsed();
        let wanted = end.saturating_sub(from);
        fetched.stream.take(wanted).read_to_end(&mut bytes).await.map_err(|error| RangeRefusal::Failed { errno: to_raw_errno(&error) })?;
        // The caller asks within the content it opened: an answer that ends sooner is not the range, and its end is
        // not the file's.
        if bytes.len() as u64 != wanted {
            tracing::warn!("item {item}: asked for {wanted} bytes at {from} and the answer of the cloud ended after {}", bytes.len());
            return Err(RangeRefusal::Failed { errno: libc::EIO });
        }
        tracing::info!("{} bytes at {from} of item {item} came from the cloud in {} ms ({} ms to the answer)", bytes.len(), asked.elapsed().as_millis(), answered.as_millis());
        Ok(bytes)
    }

    /// `item` shows another content, or is gone: what the source remembered of its
    /// binding between range reads is dropped. Called by the steps towards the folder
    /// that take the cloud's content or remove an item.
    pub(crate) fn forget_ranges(&self, source: &RangeSource) {
        self.source.forget(source.cloud_item.item_id.as_str());
    }
}

#[cfg(test)]
mod tests;
