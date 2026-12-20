//! What downloads a file of the cloud whole into the backing directory, by item
//! (`docs/design/mount.md` §5.3).
//!
//! **State owned:** none; the states are `ItemDownloadStates`'. It holds what a download
//! goes through.
//!
//! **Who takes the pool's slot:** the downloader, and nobody else: a step of the plan that
//! waits for a download holds none (the plan's task only counts its downloads against
//! `StepLimits::download`).
//!
//! **One download:** asked for with the item, its binding and the content to download
//! ([`ItemToDownload`]); joined or started (`ItemDownloadStates::start_or_join`); fetched
//! on the runtime into a file that has no name, through the content source and the
//! transfer pool; checked against the content's size and hash; synced — by the
//! downloader, with no lock held; then landed as ONE job of the write-operation thread
//! (`ItemDownloadLanding::land`), which links it under the name the row has by then,
//! syncs the directory and commits conditionally; then ended in the download states,
//! announced once they say it runs no more — whoever reads the file's state on the
//! announcement reads the end —, and its waiters answered last: `ESTALE` when the
//! landing found the row changed.
//!
//! **What the source refuses, typed.** The download (`download_staged`) answers an errno;
//! the source it fetches through (`download_source`) keeps what the content source
//! refused, and a download that failed is answered by it: a sign-out, a throttle, an item
//! the cloud does not have, another content than the asked one.
//!
//! **Another content than was asked for** — the cloud states another content than the row
//! by now — is told from the FIRST answer of the source, before a byte of it is written
//! and before the mark that reads go by is raised (`download_source`): the download ends
//! there and fetches no further, its waiters hear `ESTALE`, nothing lands, nothing of its
//! file is kept, and the download states remember it
//! (`ItemDownloadStates::finish_as_another_content`). So a read is answered from a
//! running download's file only once that download is known to be of the content the
//! handle was opened as. What is remembered answers nothing by itself: the next download
//! of that item and content asks the cloud anew — a read of such a content asks for
//! exactly that (`item_kernel_requests`), and the plan's next step for a pinned file
//! does — and it is forgotten at the first answer that download's source accepts
//! (`download_source`), not at its start.
//!
//! **A download of a content that is remembered so** is told from the cloud's
//! answer on, not from its asking: it is not announced as being downloaded at its start,
//! and where its first answer states another content again, its end is no news
//! ([`decide_end_news`]) — no activity event, no count of the space, no announcement.
//! Where the cloud gives it no answer about the content — the account is offline, signed
//! out, held back, the item is not there —, its failure is news once: while the downloads
//! of the key keep failing with the same errno and the cloud has answered none of them,
//! nothing more is told (`AnotherContentFact::failed_asking`).
//! The first time a content is found to be another one, everything is told.
//!
//! **`Transfers` shows a download for as long as it holds its slot of the pool**
//! (`fetch_and_land`): from the slot, while the cloud is asked, through the bytes, the check
//! and the landing, to the row written or the failure. One that waits for its slot is not
//! shown; one cloud does not answer, or answers with another content, is shown for the
//! time of its asking and leaves nothing behind.
//!
//! **An item the cloud does not have** (`DownloadRefusal::ItemGone`: the source's "no such
//! item"), and an answer that tells neither a size nor a version, state no other content:
//! the download failed, as by any other refusal. Its waiters hear the errno, nothing is
//! remembered, and its unfinished file is kept to be gone on from.
//!
//! **The class a download runs in** is the starter's ([`decide_pool_class`]) — until
//! anything but the plan asks for a download the plan started and that still waits for
//! its slot: it gives that wait up and asks for an open's slot, which a pause does not
//! hold back. A program is never kept in `open()` for as long as syncing is paused.
//!
//! **While the cloud asks the account to wait** (`status::throttle_wait`) a download a
//! program waits for — a read's, an open for writing's, `Files.Hydrate`'s — is not
//! started and not joined: its waiter hears `errno::THROTTLE_WAIT_ERRNO` at once
//! ([`decide_content_asker`], `throttle_wait::decide_content_request`). One that runs when
//! the wait starts is given up where it asks: while it waits for its slot of the pool, and
//! while the cloud has not answered a fetch of it (`download_source`); its waiters hear the
//! same errno, and its unfinished file is kept to be gone on from. An answer whose bytes
//! come is read to its end, and the file lands. The plan's download of a pinned file that
//! nobody else asked for waits the time out in the pool, as before. The file first
//! refused during a wait is told once ([`ItemDownloader::tell_throttle_refusal`]), and
//! such a refusal is no `failed` event of the activity.
//!
//! **After the stop** (`stop`) nothing is started: an asking answers its waiter `EIO` and
//! fetches nothing (`ItemDownloadStates::stop`).
//!
//! **The plan and another asker of one download.** The plan's step gives its asking up
//! when the plan withdraws it (`RunningSteps::withdraw_downloads`: a stop, a pin taken
//! off), which its download watches while it waits
//! ([`download_and_land`](ItemDownloader::download_and_land)): the step ends at once,
//! as `StepStopped`, and its task is never aborted. The download states give the asking
//! up as one change (`ItemDownloadStates::withdraw_plan`): a download the plan alone
//! asked for is aborted, its unfinished file kept for a stop, let go for a pin taken
//! off; one a read, an open for writing or `Files.Hydrate` asked for too goes on, and
//! lands for them by the content alone. Its landing decides what it commits as when it
//! begins (`ItemDownloadStates::begin_landing`): as the plan's step where the plan
//! started the download and still asks for it, and from then on the withdrawal waits
//! for its answer; by the content alone otherwise. A landing as the plan's step that
//! finds no pin holding for the file lands nothing for the plan: for whoever else asked
//! for the download, by the content alone, in the same job — and where nobody did, the
//! download is closed with that decision (`ItemDownloadStates::close_unless_asked_beyond_plan`),
//! so that no program joins one that lands nothing. Where a read started it and the plan
//! joined, the landing does not commit as the plan's step: the plan's step is answered
//! that the rows changed, which they did — the row says on disk — and the next plan has
//! no download to plan.
//!
//! **What is shown.** A download is shown under its file's path, and announced by its
//! item and place; the downloader holds no store, so both are the landing's to read
//! (`ItemDownloadLanding::find_shown_place`) and to answer (`ItemLandingOutcome::Landed`).
//! How far the plan's download got is not told to `RunningSteps`: the downloader does not
//! hold them; `Transfers` shows it, as it shows every download. Its entry ends with how
//! the download ended (`decide_download_outcome`, `decide_download_failure`:
//! `Transfers.DownloadEnded`); the failure is also the detail of the `failed` event.
//!
//! **A pinned file that lands for a program** wakes the plan
//! (`WakeCause::PinnedFileLanded`): no step of the plan ends with it, and what is left to
//! download counts it until a plan finds it on the disk.
//!
//! **Tested without the rest**, with a content source the test holds, a temporary backing
//! directory and a store in memory:
// test: a_download_lands_at_the_place_the_row_has_when_it_ends
// test: a_download_whose_content_the_row_no_longer_has_lands_nothing_and_answers_stale
// test: a_download_asked_twice_runs_once_and_answers_both
// test: a_download_that_fails_keeps_its_unfinished_file_and_goes_on_from_it
// test: the_file_is_synced_before_the_landing_job_is_queued
// test: a_download_for_the_plan_commits_as_the_plans_step
// test: a_sign_out_a_throttle_and_a_missing_item_of_the_source_are_answered_as_such
// test: the_plans_download_is_aborted_when_the_plan_alone_asked_for_it_and_withdraws
// test: a_download_a_read_joined_goes_on_when_the_plan_withdraws_and_lands_for_the_read
// test: a_download_aborted_and_asked_again_is_not_ended_by_the_aborted_tasks_guard
// test: a_download_the_plan_withdraws_keeps_its_unfinished_file_for_a_stop_and_not_for_a_pin_taken_off_and_is_announced
// test: a_withdrawal_waits_for_a_landing_that_has_begun
// test: a_landing_for_the_plan_that_finds_no_pin_lands_for_a_program_that_asked_too_and_nothing_otherwise
// test: the_pools_class_is_open_for_every_asker_but_the_plans_pin
// test: a_stop_aborts_every_download
// test: a_refusal_of_the_source_is_typed_by_what_the_plans_task_does_about_it
// test: a_download_ends_by_what_came_of_it_and_who_asked_case_by_case
// test: content_of_another_size_or_version_than_was_asked_for_is_not_the_asked_content
// test: a_download_of_content_cloud_no_longer_has_lands_nothing
// test: a_plan_that_joins_a_reads_download_is_answered_that_the_rows_changed
// test: an_answer_of_the_source_is_used_by_its_content_and_its_place_case_by_case
// test: an_answer_of_another_content_ends_the_download_before_the_mark_is_raised_or_a_byte_read
// test: a_refusal_is_kept_until_the_same_range_is_answered_and_the_gravest_is_told
// test: a_download_asked_for_after_the_stop_answers_eio_and_fetches_nothing
// test: an_open_for_writing_that_joins_the_plans_download_does_not_wait_for_the_pause
// test: a_download_whose_landing_removed_what_it_named_starts_the_next_with_a_new_file
// test: a_download_of_an_item_cloud_does_not_have_fails_and_keeps_its_unfinished_file
// test: a_size_the_source_does_not_tell_is_no_other_content
// test: a_file_answered_with_no_size_is_downloaded_by_the_size_its_row_knows_of_the_same_content
// test: the_mark_is_taken_back_the_moment_the_download_does_not_trust_what_is_on_disk
// test: what_was_remembered_of_a_key_is_void_at_the_first_answer_its_next_download_accepts
// test: the_end_of_a_download_is_news_per_case
// test: a_failure_that_stands_for_a_content_cloud_stated_another_one_for_is_told_once
// test: a_download_is_shown_from_its_slot_to_its_landing
// test: a_pinned_file_that_lands_for_a_program_wakes_the_plan
// test: the_end_of_a_download_is_announced_once_its_states_say_it_runs_no_more
// test: a_download_that_fails_is_shown_while_it_is_tried_and_leaves_no_entry
// test: a_download_that_waits_for_its_slot_is_not_shown
// test: a_program_is_the_asker_of_every_download_but_the_plans_pin
// test: a_download_a_program_asks_for_during_the_wait_is_refused_at_once_and_fetches_nothing
// test: a_download_that_waits_for_its_slot_is_given_up_when_the_wait_starts
// test: a_download_cloud_has_not_answered_is_given_up_when_the_wait_starts
// test: the_plans_download_waits_the_wait_out
// test: the_first_file_refused_during_a_wait_is_told_and_no_failure_is_recorded
// test: a_question_reached_the_cloud_where_it_answered_anything_in_time

use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;

use k1drive_dbus::{DownloadFailure, TransferOutcome};
use k1drive_cloud::transfer_pool::{Class, Size, Slot, TransferPool};
use k1drive_tree::{ContentVersion, ItemVersions, LocalItemId, CloudItemReference};
use tokio::sync::{oneshot, watch};

use super::backing_directory::BackingDirectory;
use super::directories_with_downloads::DirectoriesWithDownloads;
use super::errno::THROTTLE_WAIT_ERRNO;
use super::item_download_states::Waiter;
use super::item_announcements::ItemAnnouncement;
use super::item_content_files::{to_content_time, write_whole_copy_marks};
use super::item_download_landing::{ItemDownloadLanding, ItemLandingOutcome, LandingCondition};
use super::item_download_states::{AnotherContentFact, DownloadAsker, DownloadKey, DownloadRun, ItemDownloadStart, ItemDownloadStates};
use super::item_inotify_bridge::ItemInotifyBridge;
use super::write_operation_thread::WriteOperationThread;
use crate::content_source::source::{download_staged, ContentSource, Fetched, Share, SourceError, Split, Version};
use crate::content_source::tracked::Tracked;
use crate::sync_parts::running_steps::{RunningSteps, WithdrawalCause};
use crate::sync_parts::sync_plan_wake::{SyncPlanWake, WakeCause};
use crate::status::activity::{self, Kind as EventKind};
use crate::status::report::Report;
use crate::status::throttle_wait::{decide_content_request, ContentAsker, ContentRequest};
use crate::status::transfers::TransferEntry;

mod download_source;

use download_source::{wait_for_throttle_refusal, DownloadSource};

/// A file of the cloud that is to be downloaded whole. Who asks, and for the plan the
/// versions its step was planned from, is not said here: `DownloadAsker` says it, once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ItemToDownload {
    pub(crate) item: LocalItemId,
    /// What the content source is asked by.
    pub(crate) cloud_item: CloudItemReference,
    /// The content to download: the item's local content, which is the cloud's while the
    /// file is not on disk.
    pub(crate) content: ContentVersion,
}

/// Why the content source did not give a file, by what the plan's task does about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DownloadRefusal {
    /// The account is signed out (401): all downloads wait for the sign-in.
    SignedOut,
    /// 429 or 503, with the time the source named.
    Throttled { retry_after: Option<std::time::Duration> },
    /// The cloud does not have the item (the source's "no such item"): this one asking
    /// failed, and nothing is said of the content.
    ItemGone,
    /// The cloud stated another content of the item than the asked one: a size or a
    /// version that disagrees, in an answer to this download.
    AnotherContent,
    /// The network, or the download was aborted: tried again later.
    Transient { detail: String },
}

/// How one download ended: what its landing answered, or what the source refused.
pub(super) type DownloadEnd = Result<ItemLandingOutcome, DownloadRefusal>;

/// The slot of the pool a download fetched in, and its entry of `Transfers`: held from the
/// slot to the landing, however the download ends, and ended with how it ended
/// ([`end`](Self::end)); dropped without, its task aborted, the entry ends as stopped. The
/// entry goes first, as the slot is let go: a transfer is never shown without its slot.
struct FetchedIn {
    shown: TransferEntry,
    slot: Slot,
}

impl FetchedIn {
    /// The download ended as `end`, for a program when `is_for_program`: its entry ends so
    /// ([`decide_download_outcome`], [`decide_download_failure`]), then the slot is let go.
    fn end(self, end: &DownloadEnd, is_for_program: bool) {
        let FetchedIn { shown, slot } = self;
        shown.end(decide_download_outcome(end, is_for_program), decide_download_failure(end));
        drop(slot);
    }
}

/// How long the cloud is given to answer, while the network seems gone, before a program is told
/// that there is none.
const REACH_TIME: std::time::Duration = std::time::Duration::from_secs(3);

/// Whether a question to the cloud reached it: any answer of the cloud's within the time, a
/// refusal too; not a transient failure, which is what a connection that cannot be made is.
/// Pure.
pub(super) fn decide_is_reached(answer: &Result<Result<Fetched, SourceError>, tokio::time::error::Elapsed>) -> bool {
    match answer {
        Ok(Ok(_) | Err(SourceError::NotFound(_) | SourceError::AnotherContent(_) | SourceError::SignedOut(_) | SourceError::Throttled { .. })) => true,
        Ok(Err(SourceError::Transient(_))) | Err(_) => false,
    }
}

/// The pool's class a download of `asker` runs in: `Open` for a read, an open for writing
/// and `Files.Hydrate`, `Download` for the plan's pin. Pure.
pub(super) fn decide_pool_class(asker: &DownloadAsker) -> Class {
    match asker {
        DownloadAsker::Read | DownloadAsker::OpenForWriting | DownloadAsker::FilesInterface => Class::Open,
        DownloadAsker::PlanPin { .. } => Class::Download,
    }
}

/// Who waits for the content a download of `asker` fetches: a program for a read, an open
/// for writing and `Files.Hydrate`; nobody for the plan's pin. Pure.
pub(super) fn decide_content_asker(asker: &DownloadAsker) -> ContentAsker {
    match asker {
        DownloadAsker::Read | DownloadAsker::OpenForWriting | DownloadAsker::FilesInterface => ContentAsker::Program,
        DownloadAsker::PlanPin { .. } => ContentAsker::BackgroundWork,
    }
}

/// Whether what the cloud told — `size` bytes, when a size was told, of `version`, when the
/// source said one — is `content`, the content that was asked for. Pure. What was not
/// told disagrees with nothing: the content is told by what else was.
///
/// - Another size: no.
/// - The source said a version: it is the asked one when both have a hash and the
///   hashes are equal; when either has none, when the asked content has no content tag or
///   the tags are equal.
/// - The source said none: the size alone says it.
/// - Neither was told: nothing disagrees.
pub(super) fn decide_is_asked_content(content: &ContentVersion, size: Option<u64>, version: Option<&Version>) -> bool {
    let (asked_hash, asked_tag) = match content {
        ContentVersion::Hashed { hash, content_tag, .. } => (hash.as_ref(), content_tag.as_ref()),
        ContentVersion::ChangedHere { .. } => (None, None),
    };
    size.is_none_or(|size| content.size() == size)
        && version.is_none_or(|version| match (asked_hash, version.hash.as_ref()) {
            (Some(asked), Some(downloaded)) => asked == downloaded,
            (None, _) | (_, None) => asked_tag.is_none_or(|tag| *tag == version.content_tag),
        })
}

/// What a download that failed with `errno` is answered as: by what the source refused
/// (`DownloadSource::find_refusal`), when it refused; a failure of the disk or of the
/// check otherwise. Pure.
pub(super) fn decide_fetch_end(errno: i32, refusal: Option<DownloadRefusal>) -> DownloadEnd {
    match refusal {
        Some(refusal) => Err(refusal),
        None => Ok(ItemLandingOutcome::Failed { errno }),
    }
}

/// Why a download that ended as `end` did not land, as the activity's `failed` event and
/// `Transfers.DownloadEnded` say it; `None` for one that landed. Pure. `EIO` that no refusal
/// of the source explains says no cause: a stream that broke three times, an answer that
/// could not be used, bytes that did not match the hash twice
/// (`content_source::source::download`) — or a write or a sync of the disk here, which the
/// content source and the landing answer with `EIO` too.
pub(super) fn decide_download_failure(end: &DownloadEnd) -> Option<DownloadFailure> {
    Some(match end {
        Ok(ItemLandingOutcome::Landed { .. }) => return None,
        Ok(ItemLandingOutcome::Failed { errno: libc::ENOSPC | libc::EDQUOT }) => DownloadFailure::NoDiskSpace,
        Ok(ItemLandingOutcome::Failed { errno: libc::EIO }) => DownloadFailure::Io,
        Ok(ItemLandingOutcome::Failed { errno }) => DownloadFailure::LocalError(Some(std::io::Error::from_raw_os_error(*errno).to_string())),
        Ok(ItemLandingOutcome::RowsChanged) | Err(DownloadRefusal::ItemGone | DownloadRefusal::AnotherContent) => DownloadFailure::ChangedInOneDrive,
        Ok(ItemLandingOutcome::PlaceHeld { .. }) => DownloadFailure::PlaceHeld,
        Ok(ItemLandingOutcome::StepStopped) => DownloadFailure::Stopped,
        Err(DownloadRefusal::SignedOut) => DownloadFailure::SignedOut,
        Err(DownloadRefusal::Throttled { .. }) => DownloadFailure::Throttled,
        Err(DownloadRefusal::Transient { .. }) => DownloadFailure::Network,
    })
}

/// How a download that ended as `end` ended, for `Transfers.DownloadEnded`. Pure.
///
/// - Landed: done.
/// - A program waits for it (`is_for_program`): anything else failed, as the program was
///   answered.
/// - The plan's pin alone: the disk full failed, until space is freed; a cause that passes
///   by itself — the cloud's wait, the network, the disk refusing otherwise, a place held on
///   disk — is retried by the plan; a sign-out, the plan withdrawing it, and the item
///   changed or gone in the cloud stopped it: what follows is the next plan's.
pub(super) fn decide_download_outcome(end: &DownloadEnd, is_for_program: bool) -> TransferOutcome {
    match end {
        Ok(ItemLandingOutcome::Landed { .. }) => TransferOutcome::Done,
        _ if is_for_program => TransferOutcome::Failed,
        Ok(ItemLandingOutcome::Failed { errno: libc::ENOSPC | libc::EDQUOT }) => TransferOutcome::Failed,
        Ok(ItemLandingOutcome::Failed { .. } | ItemLandingOutcome::PlaceHeld { .. }) | Err(DownloadRefusal::Throttled { .. } | DownloadRefusal::Transient { .. }) => TransferOutcome::Retry,
        Ok(ItemLandingOutcome::RowsChanged | ItemLandingOutcome::StepStopped) | Err(DownloadRefusal::SignedOut | DownloadRefusal::ItemGone | DownloadRefusal::AnotherContent) => {
            TransferOutcome::Stopped
        }
    }
}

/// Whether the end of a download is news to whoever is told of downloads: the activity,
/// the count of the space, the folder's watchers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DownloadEndNews {
    /// It is: the download landed, or failed, or the cloud stated another content than
    /// anything known of the key said.
    Changed,
    /// It is not: the cloud stated another content in the first answer to a download of a
    /// key the download states remembered so already. Nothing changed since that was
    /// told.
    AnotherContentAgain,
    /// It is not: a download of a key remembered so got no answer of the cloud about the
    /// content, and failed with the errno the last download of the key failed with, which
    /// was told then. The same failure stands.
    SameFailureAgain,
}

/// Whether a download that ended as `end` is news, by what the download states still
/// remember of its key as another content then (`fact`:
/// `ItemDownloadStates::find_another_content`, asked before the end is told to them — an
/// answer the download accepted would have voided it). Pure.
///
/// - Nothing is remembered of the key: news, whatever the end.
/// - Remembered, and the cloud stated another content again: no news.
/// - Remembered, and the download failed otherwise — the source refused, or the download
///   ended with an errno; the cloud gave no answer about the content —: news the first
///   time, and when the errno its waiters hear
///   ([`decide_waiters_answer`]) is another one than the last such download of the key
///   failed with; no news while it is the same. An answer of the cloud between two
///   failures — another content again — ends that: the failure after it is told.
pub(super) fn decide_end_news(end: &DownloadEnd, fact: Option<AnotherContentFact>) -> DownloadEndNews {
    match (end, fact) {
        (_, None) => DownloadEndNews::Changed,
        (Err(DownloadRefusal::AnotherContent), Some(_)) => DownloadEndNews::AnotherContentAgain,
        (Err(_) | Ok(ItemLandingOutcome::Failed { .. }), Some(fact)) => match decide_waiters_answer(end) {
            Err(errno) if fact.failed_asking == Some(errno) => DownloadEndNews::SameFailureAgain,
            Ok(()) | Err(_) => DownloadEndNews::Changed,
        },
        // What the landing answered: no failure of the asking.
        (Ok(ItemLandingOutcome::Landed { .. } | ItemLandingOutcome::RowsChanged | ItemLandingOutcome::PlaceHeld { .. } | ItemLandingOutcome::StepStopped), Some(_)) => DownloadEndNews::Changed,
    }
}

/// What whoever waits for a download is answered when it ended as `end`: nothing for a
/// landed file, else an errno. `ESTALE` when the row, or the cloud's content, is not what
/// was asked for any more, and when the cloud does not have the item;
/// `errno::THROTTLE_WAIT_ERRNO` when the cloud asked the account to wait. Pure.
pub(super) fn decide_waiters_answer(end: &DownloadEnd) -> Result<(), i32> {
    match end {
        Ok(ItemLandingOutcome::Landed { .. }) => Ok(()),
        Ok(ItemLandingOutcome::RowsChanged) | Err(DownloadRefusal::ItemGone | DownloadRefusal::AnotherContent) => Err(libc::ESTALE),
        Ok(ItemLandingOutcome::PlaceHeld { .. }) => Err(libc::EEXIST),
        Ok(ItemLandingOutcome::Failed { errno }) => Err(*errno),
        Err(DownloadRefusal::Throttled { .. }) => Err(THROTTLE_WAIT_ERRNO),
        Ok(ItemLandingOutcome::StepStopped) | Err(DownloadRefusal::SignedOut | DownloadRefusal::Transient { .. }) => Err(libc::EIO),
    }
}

/// Ends `run` in the download states as `end`, then announces `end_announcement` through
/// `announce`, then answers the run's waiters. Whoever reads the file's state on the
/// announcement reads the end, not `hydrating` (#358), and a waiter hears once everything
/// is told. After this the key is free for another download; only an answer that stated
/// another content is remembered as one.
pub(super) fn end_download(
    download_states: &ItemDownloadStates,
    run: &DownloadRun,
    end: &DownloadEnd,
    end_announcement: Option<ItemAnnouncement>,
    announce: impl FnOnce(Vec<ItemAnnouncement>),
) {
    let waiters = match end {
        Err(DownloadRefusal::AnotherContent) => download_states.finish_as_another_content(run),
        end => download_states.finish(run, decide_waiters_answer(end)),
    };
    if let Some(announcement) = end_announcement {
        announce(vec![announcement]);
    }
    waiters.answer();
}

/// What the plan's step is answered when it joined a download somebody else started, by
/// what its waiter heard: the landing did not commit as the step. Pure.
///
/// - Landed, by the content alone: the row says on disk, which is not what the step was
///   planned from: the rows changed, and the next plan has nothing to download.
/// - `ESTALE`: the rows changed. `EEXIST`: the place is held (where is not known here).
/// - Anything else: tried again later.
pub(super) fn decide_joined_end(heard: Result<(), i32>) -> DownloadEnd {
    match heard {
        Ok(()) | Err(libc::ESTALE) => Ok(ItemLandingOutcome::RowsChanged),
        Err(libc::EEXIST) => Ok(ItemLandingOutcome::PlaceHeld { path: PathBuf::new() }),
        Err(errno) => Err(DownloadRefusal::Transient { detail: format!("the download failed: {}", std::io::Error::from_raw_os_error(errno)) }),
    }
}

/// Why the plan withdraws the download of its step, once it does
/// (`RunningSteps::withdraw_downloads`); never, where no step of the item runs. Awaited by
/// [`ItemDownloader::download_and_land`].
async fn wait_for_withdrawal(withdrawal: Option<watch::Receiver<Option<WithdrawalCause>>>) -> WithdrawalCause {
    let told = match withdrawal {
        Some(mut withdrawal) => withdrawal.wait_for(Option::is_some).await.ok().and_then(|told| *told),
        None => None,
    };
    match told {
        Some(cause) => cause,
        None => std::future::pending().await,
    }
}

/// Abandons a download in the download states when its task is dropped, whatever drops
/// it: for one that ended, or was aborted there, this changes nothing.
struct RunningDownload {
    download_states: Arc<ItemDownloadStates>,
    run: Arc<DownloadRun>,
}

impl Drop for RunningDownload {
    fn drop(&mut self) {
        self.download_states.abandon(&self.run);
    }
}

/// The downloader of one mount.
pub(crate) struct ItemDownloader {
    backing_directory: Arc<BackingDirectory>,
    download_states: Arc<ItemDownloadStates>,
    /// Each download counts itself below the directories above its file while it runs.
    directories_with_downloads: Arc<DirectoriesWithDownloads>,
    download_landing: Arc<ItemDownloadLanding>,
    /// Watched by the download of the plan's step: the plan withdraws it there.
    running_steps: Arc<RunningSteps>,
    /// Woken when a pinned file lands for a program (`WakeCause::PinnedFileLanded`).
    sync_plan_wake: Arc<SyncPlanWake>,
    inotify_bridge: Arc<ItemInotifyBridge>,
    write_operation_thread: Arc<WriteOperationThread>,
    source: Arc<dyn ContentSource>,
    pool: Arc<TransferPool>,
    split_download_share: Arc<Share>,
    report: Report,
    /// The folder's path, which is the mount: a download is shown under its file's path.
    folder: PathBuf,
    runtime: tokio::runtime::Handle,
}

impl ItemDownloader {
    /// Made by the mount's build, after the landing and the bridge.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        backing_directory: Arc<BackingDirectory>,
        download_states: Arc<ItemDownloadStates>,
        directories_with_downloads: Arc<DirectoriesWithDownloads>,
        download_landing: Arc<ItemDownloadLanding>,
        running_steps: Arc<RunningSteps>,
        sync_plan_wake: Arc<SyncPlanWake>,
        inotify_bridge: Arc<ItemInotifyBridge>,
        write_operation_thread: Arc<WriteOperationThread>,
        source: Arc<dyn ContentSource>,
        pool: Arc<TransferPool>,
        split_download_share: Arc<Share>,
        report: Report,
        folder: PathBuf,
        runtime: tokio::runtime::Handle,
    ) -> Self {
        Self { backing_directory, download_states, directories_with_downloads, download_landing, running_steps, sync_plan_wake, inotify_bridge, write_operation_thread, source, pool, split_download_share, report, folder, runtime }
    }

    /// Downloads `file` for `asker` unless a download of the same item and content runs
    /// already, which `asker` then joins (`ItemDownloadStates::start_or_join`, which keeps
    /// who asked); `waiter` is answered when the download ends, however it ends. The
    /// pool's class follows from who asks ([`decide_pool_class`]). Spawns on the runtime
    /// and returns at once.
    ///
    /// The spawned task holds the `DownloadRun` its start answered and says every word of
    /// its download with it: the abort handle kept (`keep_abort_handle`), the file
    /// (`begin_writing`), its end (`finish`, before the end is announced and its waiters
    /// answered), and — by a guard it holds from its first line, whatever drops it —
    /// `abandon`. None of them touches a later download of the same item and content.
    ///
    /// Called by a read as ranges and an open to read when the whole download is due
    /// (`item_download_states::is_whole_download_due`; `DownloadAsker::Read`, no waiter),
    /// by a read of a content the cloud stated another one for (`Read`, with a
    /// waiter: `ItemKernelRequests::fetch_range_after_download`), by the open for writing and the truncation of a file that is not on disk
    /// (`OpenForWriting`), by `ItemFilesInterface::download` (`FilesInterface`), and by
    /// [`download_and_land`](Self::download_and_land) (`PlanPin`, which carries the
    /// versions the step was planned from). The landing commits as the plan's step where
    /// the plan STARTED the download and asks for it still when the landing begins, by
    /// the content alone otherwise (`ItemDownloadStates::begin_landing`); one that joins
    /// takes the landing it finds.
    ///
    /// While the cloud asks the account to wait, an asking a program waits for starts and
    /// joins nothing: `waiter` hears `errno::THROTTLE_WAIT_ERRNO` at once, and the file is
    /// told as refused during the wait.
    pub(super) fn download(self: &Arc<Self>, file: ItemToDownload, asker: DownloadAsker, waiter: Option<Waiter>) {
        self.start_or_join(file, asker, waiter, None);
    }

    /// [`download`](Self::download), with who is told how the download ended, typed, when
    /// this asking starts it; an asking that joins hears its waiter alone, and `answer`
    /// is dropped.
    fn start_or_join(self: &Arc<Self>, file: ItemToDownload, asker: DownloadAsker, waiter: Option<Waiter>, answer: Option<oneshot::Sender<DownloadEnd>>) {
        if let ContentRequest::Refused { .. } = decide_content_request(decide_content_asker(&asker), self.report.throttle_wait.seconds_left()) {
            if let Some(waiter) = waiter {
                let _ = waiter.send(Err(THROTTLE_WAIT_ERRNO));
                let downloader = Arc::clone(self);
                crate::task_start::task_on(&self.runtime, async move { downloader.tell_throttle_refusal(file.item).await });
            }
            return;
        }
        let key = DownloadKey { item: file.item, content: file.content.clone() };
        let (run, unfinished_file) = match self.download_states.start_or_join(&key, &asker, waiter) {
            ItemDownloadStart::Started { run, unfinished_file } => (Arc::new(run), unfinished_file),
            // The waiter hears the download's end, or heard `EIO` after the stop.
            ItemDownloadStart::Joined | ItemDownloadStart::Stopped => return,
        };
        // Made before the spawn and moved into the task: a task that is aborted before
        // its first line still says its download is over.
        let running = RunningDownload { download_states: Arc::clone(&self.download_states), run: Arc::clone(&run) };
        let downloader = Arc::clone(self);
        let task = crate::task_start::task_on(&self.runtime, async move {
            let running = running;
            let (end, end_announcement) = downloader.run_download(&file, &asker, &running.run, unfinished_file).await;
            if let Some(answer) = answer {
                let _ = answer.send(end.clone());
            }
            end_download(&downloader.download_states, &running.run, &end, end_announcement, |announcements| downloader.inotify_bridge.announce(announcements));
        });
        self.download_states.keep_abort_handle(&run, task.abort_handle());
    }

    /// One download from its start to what it is shown as: the place and the path the
    /// folder shows the file at are read, the change announced (the file is shown as
    /// being downloaded), the download counted below the directories above the file until
    /// it ends, however it ends (`DirectoriesWithDownloads::begin`), the content fetched
    /// and landed ([`fetch_and_land`](Self::fetch_and_land)), the activity told for a
    /// download that lands for a program (`ItemDownloadStates::is_landing_for_program`) —
    /// one that lands as the plan's step is told by the plan's task —, the plan woken when
    /// that file is pinned (`WakeCause::PinnedFileLanded`), and the space counted again.
    /// Answers how it ended, and the change to announce at its end: the task announces it
    /// once the download states say the download runs no more
    /// ([`start_or_join`](Self::start_or_join)).
    ///
    /// A download of a key remembered as another content
    /// (`ItemDownloadStates::is_another_content`) is not announced at its start: it asks
    /// the cloud anew, and nothing is known to change yet. Where it ends as
    /// [`DownloadEndNews::AnotherContentAgain`] or [`DownloadEndNews::SameFailureAgain`],
    /// nothing is told at its end either: no change to announce.
    async fn run_download(self: &Arc<Self>, file: &ItemToDownload, asker: &DownloadAsker, run: &Arc<DownloadRun>, unfinished_file: Option<Arc<File>>) -> (DownloadEnd, Option<ItemAnnouncement>) {
        let Some((place, path)) = self.download_landing.find_shown_place(file.item).await else { return (Ok(ItemLandingOutcome::RowsChanged), None) };
        let shown_path = self.folder.join(&path).display().to_string();
        if !self.download_states.is_another_content(run.key()) {
            self.inotify_bridge.announce(vec![ItemAnnouncement::ContentChanged { item: file.item, place: place.clone() }]);
        }
        // Held to the end of the download, and dropped with its task when it is aborted.
        let _below = self.directories_with_downloads.begin(self.download_landing.list_directories_above(file.item).await);
        let (end, fetched) = self.fetch_and_land(file, asker, run, unfinished_file, &shown_path).await;
        if let Some(fetched) = fetched {
            fetched.end(&end, self.download_states.is_asked_beyond_plan(run));
        }
        // Asked before the end is told to the states, which remember the key anew then.
        match decide_end_news(&end, self.download_states.find_another_content(run.key())) {
            DownloadEndNews::AnotherContentAgain | DownloadEndNews::SameFailureAgain => return (end, None),
            DownloadEndNews::Changed => {}
        }
        // A program was refused the file because of the cloud's wait: told as the wait's
        // refusal, once for the wait, and no failure of this file.
        let is_told_as_throttle_refusal = matches!(end, Err(DownloadRefusal::Throttled { .. })) && self.download_states.is_asked_beyond_plan(run) && self.report.throttle_wait.tell_refusal(&shown_path);
        // Recorded here for a program; the plan's step records what came of its own. Asked
        // before `run_download` returns: once the task ends the download, the states have
        // it no more.
        let is_landing_for_program = self.download_states.is_landing_for_program(run);
        if is_landing_for_program && !is_told_as_throttle_refusal {
            let event = match (&end, decide_download_failure(&end)) {
                (Ok(ItemLandingOutcome::Landed { path, .. }), _) => activity::event(EventKind::Downloaded, self.folder.join(path).display().to_string(), activity::human_size(file.content.size())),
                (_, Some(failure)) => activity::event(EventKind::Failed, shown_path, failure.to_string()),
                (_, None) => activity::event(EventKind::Downloaded, shown_path, activity::human_size(file.content.size())),
            };
            self.report.activity.record(vec![event]).await;
        }
        // Whether it landed alone, and not whether an entry of `Transfers` was ended above:
        // an empty file takes no slot and has none, and is one of the pinned files missing
        // all the same. The pin is read after the landing: one set before it is seen here,
        // one set after it wakes the plan itself.
        if is_landing_for_program && matches!(end, Ok(ItemLandingOutcome::Landed { .. })) && self.download_landing.is_pinned(file.item).await {
            self.sync_plan_wake.wake(WakeCause::PinnedFileLanded);
        }
        self.report.space.kick();
        let place = match &end {
            Ok(ItemLandingOutcome::Landed { place, .. }) => place.clone(),
            _ => place,
        };
        (end, Some(ItemAnnouncement::ContentChanged { item: file.item, place }))
    }

    /// The pool's slot the download `run`, which `asker` started, fetches in: of the
    /// asker's class ([`decide_pool_class`]). A download the plan started that still
    /// waits for its slot when anything else asks for it
    /// (`ItemDownloadStates::wait_for_asker_beyond_plan`) gives that wait up and asks for
    /// an open's slot: a pause holds back everything but opens, and a program waits for
    /// this one. A slot that is held already is kept as it is.
    ///
    /// The pool hands out no slot while the cloud asks the account to wait: the caller
    /// gives this wait up for a download a program waits for
    /// ([`fetch_and_land`](Self::fetch_and_land)).
    async fn acquire_slot(&self, asker: &DownloadAsker, run: &DownloadRun, size: Size) -> Slot {
        match decide_pool_class(asker) {
            Class::Open => self.pool.acquire_sized(Class::Open, size).await,
            class => tokio::select! {
                slot = self.pool.acquire_sized(class, size) => slot,
                () = self.download_states.wait_for_asker_beyond_plan(run) => self.pool.acquire_sized(Class::Open, size).await,
            },
        }
    }

    /// Fetches the content of `file` ([`fetch`](Self::fetch)), checks it is the content
    /// asked for, gives it the content's time and the marks of a whole copy, syncs it,
    /// with no lock held, and lands it as one job of the write-operation thread.
    ///
    /// An empty content is whole as it is: nothing is asked of the cloud for it, so its
    /// download lands offline and signed out too, and it holds no slot of the pool and
    /// shows as no transfer. It lands as any other does, against the row's content.
    ///
    /// Answers how it ended, and the slot with the entry it fetched in, to be ended with
    /// that (`FetchedIn::end`); none where it got no slot.
    async fn fetch_and_land(self: &Arc<Self>, file: &ItemToDownload, asker: &DownloadAsker, run: &Arc<DownloadRun>, unfinished_file: Option<Arc<File>>, shown_path: &str) -> (DownloadEnd, Option<FetchedIn>) {
        let fail = |error: std::io::Error| ItemLandingOutcome::Failed { errno: error.raw_os_error().unwrap_or(libc::EIO) };
        let (staged, mut held) = match file.content.size() {
            0 => match unfinished_file.map_or_else(|| self.backing_directory.make_unnamed_file().map(Arc::new), Ok) {
                Ok(staged) => (staged, None),
                Err(error) => return (Ok(fail(error)), None),
            },
            _ => match self.fetch(file, asker, run, unfinished_file, shown_path).await {
                Ok((staged, held)) => (staged, Some(held)),
                Err(ended) => return ended,
            },
        };
        // Whole from here on: it may be given a name, and is never gone on from.
        self.download_states.end_writing(run);
        // The time, the marks and the data synced here, by the downloader, with no lock
        // held: the landing's job, under the tree lock, waits for no file to reach the
        // disk, and a copy that has its name after a power loss has its marks too.
        let (to_sync, cloud_item_id, content) = (Arc::clone(&staged), file.cloud_item.item_id.clone(), file.content.clone());
        let synced = crate::task_start::blocking(move || {
            k1drive_fs::placeholder::set_mtime(&to_sync, to_content_time(&content))?;
            write_whole_copy_marks(&to_sync, cloud_item_id.as_str(), &content)?;
            to_sync.sync_all()
        });
        match synced.await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return (Ok(fail(error)), held),
            Err(_) => return (Ok(ItemLandingOutcome::Failed { errno: libc::EIO }), held),
        }
        let outcome = self.land(&staged, run).await;
        if let (ItemLandingOutcome::Landed { .. }, Some(FetchedIn { slot, .. })) = (&outcome, &mut held) {
            slot.succeeded();
        }
        (Ok(outcome), held)
    }

    /// Fetches the content of `file` into a file that has no name — the unfinished file
    /// of an earlier try, gone on from its checkpoint, or a new one —, in the pool's slot
    /// ([`acquire_slot`](Self::acquire_slot)), through a source that lets through no
    /// answer of another content (`download_source`) and, over it, the one that says how
    /// far the bytes are to the download's entry of `Transfers`; checks that the whole is
    /// the content asked for. Answers the file, and the slot with the entry, which the
    /// caller holds to the landing; how the download ended where it ends here, with the
    /// slot and the entry once it has them.
    async fn fetch(self: &Arc<Self>, file: &ItemToDownload, asker: &DownloadAsker, run: &Arc<DownloadRun>, unfinished_file: Option<Arc<File>>, shown_path: &str) -> Result<(Arc<File>, FetchedIn), (DownloadEnd, Option<FetchedIn>)> {
        let fail = |error: std::io::Error| Ok(ItemLandingOutcome::Failed { errno: error.raw_os_error().unwrap_or(libc::EIO) });
        let size = file.content.size();
        // Given up the moment the cloud asks the account to wait while a program waits for
        // this download: the pool hands out no slot until the wait is over.
        let slot = tokio::select! {
            biased;
            left = wait_for_throttle_refusal(&self.download_states, run, &self.report.throttle_wait) => return Err((Err(DownloadRefusal::Throttled { retry_after: Some(left) }), None)),
            slot = self.acquire_slot(asker, run, Size::of(size)) => slot,
        };
        let class = slot.class();
        // Shown as a transfer for as long as the slot is held: this is ended where the
        // slot is let go, whatever ends the download. The size is the row's until the
        // source says one.
        let fetched = FetchedIn { shown: self.report.transfers.start(file.item, shown_path.to_owned(), size, class == Class::Open), slot };
        // The file a download is built in has no name: it is in the backing directory's
        // filesystem and in no directory, so nothing lists a file that is not whole, and
        // one the daemon leaves behind goes by itself.
        let staged = match unfinished_file {
            Some(staged) => staged,
            None => match self.backing_directory.make_unnamed_file() {
                Ok(staged) => Arc::new(staged),
                Err(error) => return Err((fail(error), Some(fetched))),
            },
        };
        // What of the download is on disk in order, for the reads that come meanwhile:
        // raised by the source alone, and only for answers of the asked content. The
        // source also tells the states of the first such answer.
        let written_up_to = self.download_states.begin_writing(run, Arc::clone(&staged));
        let source = DownloadSource::new(self.source.as_ref(), file.content.clone(), written_up_to, &self.download_states, run, self.report.throttle_wait.clone());
        let tracked = Tracked::new(&source, fetched.shown.handle());
        // A large file that nothing waits to open (a pinned one) goes in parallel parts,
        // the slot held here being its first stream's.
        let split = (class != Class::Open && Size::of(size) == Size::Large).then(|| Split::new(Arc::clone(&self.pool), Arc::clone(&self.split_download_share)));
        let downloaded = download_staged(&staged, &file.cloud_item, size, &tracked, split.as_ref()).await;
        let refusal = source.find_refusal();
        let downloaded = match downloaded {
            Ok(downloaded) => downloaded,
            Err(errno) => return Err((decide_fetch_end(errno, refusal), Some(fetched))),
        };
        // Every answer was held against the asked content already; asked once more of
        // what the download says it checked the whole file as.
        if !decide_is_asked_content(&file.content, Some(downloaded.size), downloaded.version.as_ref()) {
            tracing::info!("{shown_path}: the cloud has another content than the one that was asked for; nothing lands");
            return Err((Err(DownloadRefusal::AnotherContent), Some(fetched)));
        }
        Ok((staged, fetched))
    }

    /// The landing of `staged`, the whole file of the download `run`, as one job of the
    /// write-operation thread, which is no thread of the runtime. What it commits as is
    /// decided as it begins (`ItemDownloadStates::begin_landing`): nothing lands for a
    /// download that runs no more. A landing as the plan's step that finds no pin holding
    /// for the file (`StepStopped`) lands, in the same job, for whoever else asked for the
    /// download, by the content alone, as a read's does; where nobody did, the download is
    /// closed with that decision, and nothing lands
    /// (`ItemDownloadStates::close_unless_asked_beyond_plan`). A thread that is stopped
    /// drops the job: the folder is no longer served, and nothing lands.
    async fn land(&self, staged: &Arc<File>, run: &Arc<DownloadRun>) -> ItemLandingOutcome {
        let (landing, download_states, staged, run) = (Arc::clone(&self.download_landing), Arc::clone(&self.download_states), Arc::clone(staged), Arc::clone(run));
        let landed = self.write_operation_thread.run_and_wait(move || {
            let Some(condition) = download_states.begin_landing(&run) else { return ItemLandingOutcome::StepStopped };
            match landing.land(&staged, &condition) {
                ItemLandingOutcome::StepStopped if !download_states.close_unless_asked_beyond_plan(&run) => {
                    let key = run.key();
                    landing.land(&staged, &LandingCondition::ContentUnchanged { item: key.item, downloaded: key.content.clone() })
                }
                outcome => outcome,
            }
        });
        landed.await.unwrap_or(ItemLandingOutcome::Failed { errno: libc::EIO })
    }

    /// As [`download`](Self::download) for the plan's pin (`DownloadAsker::PlanPin {
    /// planned_from }`), awaited: what the landing answered, or the source's refusal
    /// typed, for the plan's step (`FolderSteps::run_download_content`, which turns it
    /// into `StepRefusal::{SignedOut, Throttled, ItemGone, ItemChanged, Transient}`). Where the plan's
    /// asking joined a download somebody else started, the answer is made of what the
    /// plan's waiter heard ([`decide_joined_end`]); a download that was aborted, and one
    /// asked for after the stop — the mount stops — is `DownloadRefusal::Transient`.
    ///
    /// While it waits, it watches the plan's step (`RunningSteps::watch_withdrawal`): when
    /// the plan withdraws the download, the plan's asking is given up
    /// (`ItemDownloadStates::withdraw_plan`; the unfinished file of a download the plan
    /// alone asked for is kept for `WithdrawalCause::SyncStopped` alone), the file's change
    /// announced ([`announce_given_up`](Self::announce_given_up)), and the answer is
    /// `StepStopped` at once, whatever the download does for others. Where its landing has
    /// begun, or it ended, the answer it gives is waited for.
    pub(crate) async fn download_and_land(self: &Arc<Self>, file: ItemToDownload, planned_from: ItemVersions) -> Result<ItemLandingOutcome, DownloadRefusal> {
        let key = DownloadKey { item: file.item, content: file.content.clone() };
        // Watched before the asking: a withdrawal told before it is seen at once.
        let withdrawal = self.running_steps.watch_withdrawal(file.item);
        let ((waiter, heard), (answer, answered)) = (oneshot::channel(), oneshot::channel());
        self.start_or_join(file, DownloadAsker::PlanPin { planned_from }, Some(waiter), Some(answer));
        // The waiter is answered by the download's last act: awaited also where the typed
        // answer came, so that the download is over, and its key free, when this returns.
        let ended = async {
            match (answered.await, heard.await) {
                (Ok(end), _) => end,
                (Err(_), Ok(heard)) => decide_joined_end(heard),
                (Err(_), Err(_)) => Err(DownloadRefusal::Transient { detail: "the download was given up".into() }),
            }
        };
        tokio::pin!(ended);
        let cause = tokio::select! {
            biased;
            end = &mut ended => return end,
            cause = wait_for_withdrawal(withdrawal) => cause,
        };
        if !self.download_states.withdraw_plan(&key, cause == WithdrawalCause::SyncStopped) {
            return ended.await;
        }
        self.announce_given_up(key.item).await;
        Ok(ItemLandingOutcome::StepStopped)
    }

    /// The change of the file `item`, whose download the plan gave up, is announced
    /// (`ItemAnnouncement::ContentChanged`): a file manager reads again that nothing
    /// downloads it — where the download goes on for a program, that it still does.
    async fn announce_given_up(&self, item: LocalItemId) {
        if let Some((place, _)) = self.download_landing.find_shown_place(item).await {
            self.inotify_bridge.announce(vec![ItemAnnouncement::ContentChanged { item, place }]);
        }
    }

    /// The wait the cloud asked the account for, as the downloads go by it: for whoever
    /// says a refused download in words (`ItemFilesInterface`).
    pub(super) fn throttle_wait(&self) -> &crate::status::throttle_wait::ThrottleWait {
        &self.report.throttle_wait
    }

    /// Whether `file` cannot be downloaded for want of a network: the network seems gone, and the
    /// cloud did not answer a question for one byte of it within [`REACH_TIME`]
    /// (`NetworkPresence::is_out_of_reach`). Blocking: asked on the mount's threads, off the
    /// runtime.
    pub(super) fn is_out_of_reach(&self, file: &ItemToDownload) -> bool {
        self.report.network.is_out_of_reach(|| {
            let source = Arc::clone(&self.source);
            let item = file.cloud_item.clone();
            let answer = self.runtime.block_on(async move { tokio::time::timeout(REACH_TIME, source.read_range(&item, 0, 1)).await });
            decide_is_reached(&answer)
        })
    }

    /// A program was refused the content of `item` because the cloud asked the account to
    /// wait: told as the file refused during the wait, by the path the folder shows it
    /// at, when it is the first of this wait (`ThrottleWait::tell_refusal`); the path is
    /// read only then. Called for a range that was refused
    /// (`ItemKernelRequests::fetch_range`) and for a download that was not started.
    pub(super) async fn tell_throttle_refusal(&self, item: LocalItemId) {
        if !self.report.throttle_wait.is_refusal_untold() {
            return;
        }
        if let Some((_, path)) = self.download_landing.find_shown_place(item).await {
            self.report.throttle_wait.tell_refusal(&self.folder.join(path).display().to_string());
        }
    }

    /// Every download is aborted and whoever waits for one answered `EIO`, and none is
    /// started from here on: an asking answers its waiter `EIO` and fetches nothing
    /// (`ItemDownloadStates::stop`): the mount stops. After it no spawned download holds
    /// a clone of the store. The one path of the mount's stop to the downloads.
    pub(super) fn stop(&self) {
        self.download_states.stop();
    }
}

#[cfg(test)]
mod tests;
