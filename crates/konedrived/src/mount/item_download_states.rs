//! The state of each file's download, by the item and the content being downloaded.
//!
//! **State owned:** per (item, content version): a running download with who waits for
//! it, how far it was written, its file and whether that file is whole; or a failed one
//! with its unfinished file kept to go on from; or the word that the cloud stated another
//! content in its last answer to a download of it, which the next download of it carries
//! until it is answered; the handle each running download's task is aborted by, which
//! download of its key it is, whether anything but the plan asked for it, whether the
//! plan asks for it — and from which versions, where the plan started it —, and whether
//! its landing has begun; of an unfinished file kept, whether the plan alone left it;
//! and whether the mount stopped. Changed by the downloader, by read and by the plan's
//! steps towards the folder alone, through the functions here; no I/O. The bytes read as
//! ranges are counted by each reader's handle (`item_handles::BytesReadAsRanges`), not here.
//!
//! **Answers for:** who dedups (a download of the same
//! item and content that runs is joined, whoever asks: a read, an open for writing,
//! `Files.Hydrate`, the plan's pin); who answers "is downloading" (the state attribute,
//! free-up); from which file a read is answered while its download runs. A download of
//! another content of the same item is another download: the older one's landing finds
//! the row changed and drops its file.
//!
//! **Another content, remembered.** That the cloud stated another content than the key's
//! is a fact from one answer, and is void when the cloud has answered again, not when it
//! is asked: the next download of the key carries it while it runs, until its source
//! accepts an answer as of the key's content
//! ([`forget_another_content`](ItemDownloadStates::forget_another_content)); a download
//! that ends with no such answer leaves it as it was, and where it failed, the errno it
//! failed with is kept with it ([`AnotherContentFact`]): the failure that stands
//! for the key, which whoever tells of downloads tells once; and `forget_item` forgets
//! it. It
//! answers no request by itself: a read of a remembered key asks for the whole download,
//! or joins the one that runs and has no answer yet, which asks the cloud anew
//! (`item_kernel_requests`). Only an answer that states a version or a size
//! that disagrees is remembered so; a file the cloud does not have and a size it did not
//! say are failures like any other ([`finish`](ItemDownloadStates::finish)). The latest
//! [`ANOTHER_CONTENTS_REMEMBERED`] are kept.
//!
//! **The plan's asking** is the one thing of a download the plan gives up, and it is
//! given up here, under the one lock, as one change: by the download of the plan's step
//! when the plan withdraws it ([`withdraw_plan`](ItemDownloadStates::withdraw_plan)),
//! and by the landing that finds no pin holding for the file
//! ([`close_unless_asked_beyond_plan`](ItemDownloadStates::close_unless_asked_beyond_plan)).
//! A download the plan alone asked for is taken out with it, so that an asking after it
//! starts another download and never joins one that lands nothing; a download a read,
//! an open for writing or `Files.Hydrate` asked for too goes on for them. What the
//! landing commits as is decided when it begins, under the same lock
//! ([`begin_landing`](ItemDownloadStates::begin_landing)): from then on the plan's asking
//! stands, as a stop leaves a step alone whose commit has begun. An unfinished file the
//! plan alone left is kept only while a pin holds for the file: whoever finds none lets
//! it go ([`forget_plan_unfinished_files`](ItemDownloadStates::forget_plan_unfinished_files)).
//!
//! **Tested without the rest:**
// test: an_asking_for_another_content_of_the_item_starts_another_download
// test: every_waiter_is_answered_when_the_download_ends_however_it_ends
// test: a_failed_download_keeps_its_unfinished_file_for_the_next_asking_of_that_content
// test: the_unfinished_files_of_an_item_are_forgotten_with_it
// test: every_download_is_aborted_and_its_waiters_answered_when_the_mount_stops
// test: a_download_anything_but_the_plan_asked_for_goes_on_when_the_plan_withdraws_and_lands_by_the_content_alone
// test: a_landing_the_pin_left_closes_a_download_the_plan_alone_asked_for_and_leaves_one_a_program_asked_for_too
// test: an_unfinished_file_the_plan_alone_left_is_let_go_by_itself_and_one_a_program_left_is_kept
// test: an_end_told_by_an_older_download_of_the_key_changes_nothing_of_the_newer
// test: a_download_whose_file_is_whole_keeps_no_unfinished_file_however_it_ends
// test: a_download_cloud_answered_with_another_content_is_remembered_until_the_next_download_of_the_key_is_answered
// test: a_download_of_the_plans_is_told_when_anything_else_asks_for_it
// test: the_whole_download_is_due_by_the_bytes_read_at_a_read_and_by_the_whole_file_at_an_open
// test: no_more_than_the_latest_contents_cloud_answered_with_another_are_remembered
// test: the_failure_of_a_download_cloud_did_not_answer_is_kept_with_what_is_remembered_of_its_key
// test: a_handle_kept_after_the_abort_aborts_its_own_task_and_leaves_the_next_download_of_the_key
// test: the_unfinished_files_are_those_of_the_running_downloads_that_are_not_whole_and_of_the_failed_ones

use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use tokio::sync::oneshot;

use konedrive_tree::{ContentVersion, ItemVersions, LocalItemId};

use super::item_download_landing::LandingCondition;


/// How many downloads that failed keep their unfinished file, to be gone on from: the
/// latest ones.
const UNFINISHED_FILES_KEPT: usize = 16;

/// How many contents the cloud stated another one for are remembered: the latest ones. One
/// goes with the first answer the next download of its key accepts and with its item;
/// what stays is of handles nobody reads through any more, and of rows a program wrote
/// since. A read of a content that is remembered no more fetches ranges, as of any
/// content, until the next whole download tells again.
pub(super) const ANOTHER_CONTENTS_REMEMBERED: usize = 256;

/// What a download is of.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct DownloadKey {
    pub(crate) item: LocalItemId,
    pub(crate) content: ContentVersion,
}

/// Who asks for a download, with what only that asker has: the one place that says a
/// download is the plan's, and from which versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DownloadAsker {
    /// A read: when the whole download is due, at a read as ranges or at an open
    /// ([`is_whole_download_due`]), with no waiter; and of a content the cloud stated
    /// another one for in its answer to the last download, with one.
    Read,
    /// An open for writing, or a truncation, of a file that is not on disk.
    OpenForWriting,
    /// `Files.Hydrate`.
    FilesInterface,
    /// The plan's step for a pinned file, with the versions it was planned from: the
    /// landing of a download it started commits as the step
    /// (`ItemStore::commit_download_content`) while it asks for it, where every other
    /// asker's asks the content alone. The one asker whose asking is given up
    /// (`ItemDownloadStates::withdraw_plan`).
    PlanPin { planned_from: ItemVersions },
}

/// One download that runs, told from every other — also from an earlier and a later one
/// of the same key. Handed out when a download is started, and given back with every
/// word of that download: what an older download says changes nothing of a newer one.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct DownloadRun {
    key: DownloadKey,
    number: u64,
}

impl DownloadRun {
    /// What the download is of.
    pub(super) fn key(&self) -> &DownloadKey {
        &self.key
    }
}

/// What became of an asking for a download.
pub(super) enum ItemDownloadStart {
    /// A download of this item and content runs: the asker, and its waiter, were added
    /// to it.
    Joined,
    /// This asking starts it: the download it starts, and the unfinished file of an
    /// earlier try, when one was kept.
    Started { run: DownloadRun, unfinished_file: Option<Arc<File>> },
    /// The mount stopped: nothing is started, and the waiter was answered `EIO`.
    Stopped,
}

enum State {
    Running {
        /// Which download it is (`DownloadRun`).
        number: u64,
        waiters: Vec<Waiter>,
        written_up_to: Arc<AtomicU64>,
        file: Option<Arc<File>>,
        /// Whether `file` holds the whole content: it went to its landing, where it may
        /// be given a name, and is never kept to be gone on from.
        is_file_whole: bool,
        abort: Option<tokio::task::AbortHandle>,
        /// Whether anything but the plan's pin asked for it, with a waiter or without;
        /// the download's task waits on it while it waits for the plan's slot.
        is_asked_beyond_plan: tokio::sync::watch::Sender<bool>,
        /// Whether the plan's step asks for it, having started or joined it, and has not
        /// given its asking up ([`ItemDownloadStates::withdraw_plan`]).
        is_plan_asking: bool,
        /// The versions the plan's step was planned from, where the plan started it and
        /// still asks for it: its landing commits as that step. `None` otherwise: it lands
        /// by the content alone.
        planned_from: Option<ItemVersions>,
        /// Whether its landing has begun ([`ItemDownloadStates::begin_landing`]): the
        /// plan's asking stands from then on.
        is_landing_begun: bool,
        /// What was remembered of the key when this download started, while its source
        /// has accepted no answer yet: the key is remembered as before
        /// (`State::AnotherContent`) until the cloud has answered again.
        another_content: Option<AnotherContentFact>,
    },
    Failed {
        unfinished_file: Arc<File>,
        failure_number: u64,
        /// Whether nothing but the plan asked for the download that left it: kept while a
        /// pin holds for the file ([`ItemDownloadStates::forget_plan_unfinished_files`]).
        is_left_by_plan: bool,
    },
    /// The cloud stated another content than the key's in the last answer it gave to a
    /// download of the key: a read through a handle opened as this content asks for the
    /// whole download, until the next download of the key accepts an answer or the item
    /// is forgotten.
    AnotherContent { fact: AnotherContentFact },
}

/// The fact that the cloud stated another content than a key's, as it is remembered of
/// the key: from which answer, and what became of the askings since.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct AnotherContentFact {
    /// The download of the key the cloud answered so, the last it gave an answer about
    /// the content to: the latest [`ANOTHER_CONTENTS_REMEMBERED`] are kept by it.
    number: u64,
    /// The errno the last download of the key since then ended with, having got no
    /// answer of the cloud about the content (it was offline, signed out, held back; the
    /// item was not there): the failure that stands for the key. `None` when the cloud
    /// answered the last download of the key, with another content.
    pub(super) failed_asking: Option<i32>,
}

/// The downloads by what each is of, and whether the mount stopped.
#[derive(Default)]
struct States {
    by_key: HashMap<DownloadKey, State>,
    /// No download is started any more.
    is_stopped: bool,
}

/// A running download taken out of the states: who waited for it, the file it wrote
/// into, and what its task is aborted by.
struct TakenDownload {
    waiters: Vec<Waiter>,
    /// The file it wrote into, when that file is not whole: what may be gone on from.
    unfinished_file: Option<Arc<File>>,
    abort: Option<tokio::task::AbortHandle>,
    /// The number of the download the cloud answered with another content of the key,
    /// when this one carried that word to its end: no answer of its own was accepted.
    another_content: Option<AnotherContentFact>,
    /// Whether nothing but the plan asked for it.
    is_plan_alone: bool,
}

impl TakenDownload {
    /// Aborts the task and answers the waiters `EIO`. Called with no lock held.
    fn abort(self) {
        if let Some(abort) = self.abort {
            abort.abort();
        }
        for waiter in self.waiters {
            let _ = waiter.send(Err(libc::EIO));
        }
    }
}

/// The running download of `key`, taken out of the states. `None` when no download of it
/// runs, and nothing is changed.
fn take_running(states: &mut HashMap<DownloadKey, State>, key: &DownloadKey) -> Option<TakenDownload> {
    if !matches!(states.get(key), Some(State::Running { .. })) {
        return None;
    }
    match states.remove(key) {
        Some(State::Running { waiters, file, is_file_whole, abort, another_content, is_asked_beyond_plan, .. }) => {
            let is_plan_alone = !*is_asked_beyond_plan.borrow();
            Some(TakenDownload { waiters, unfinished_file: file.filter(|_| !is_file_whole), abort, another_content, is_plan_alone })
        }
        Some(State::Failed { .. } | State::AnotherContent { .. }) | None => None,
    }
}

/// Whether `run` is the download that runs now for its key: not one that ended, was
/// aborted or abandoned, whatever runs for the key since.
fn is_running(states: &HashMap<DownloadKey, State>, run: &DownloadRun) -> bool {
    matches!(states.get(&run.key), Some(State::Running { number, .. }) if *number == run.number)
}

/// The download of `key` ended with `unfinished_file` written in part: the file is kept,
/// as one the plan alone left where `is_left_by_plan`, and the oldest one beyond
/// [`UNFINISHED_FILES_KEPT`] is let go.
fn keep_unfinished_file(states: &mut HashMap<DownloadKey, State>, key: &DownloadKey, unfinished_file: Arc<File>, is_left_by_plan: bool) {
    let failure_number = list_failure_numbers(states).map(|(_, number)| number + 1).max().unwrap_or(0);
    states.insert(key.clone(), State::Failed { unfinished_file, failure_number, is_left_by_plan });
    if list_failure_numbers(states).count() <= UNFINISHED_FILES_KEPT {
        return;
    }
    let Some(oldest) = list_failure_numbers(states).min_by_key(|(_, number)| *number).map(|(key, _)| key.clone()) else { return };
    states.remove(&oldest);
}

/// A download of `key` failed with `failed_asking`, or was given up (`None`), and `taken`
/// is what it left: the word that the cloud stated another content, when the download
/// carried it to its end — no answer was accepted, so its file holds nothing to go on
/// from —, is remembered as before, with the errno of this failure where it failed;
/// else its unfinished file is kept.
fn keep_left_by_download(states: &mut HashMap<DownloadKey, State>, key: &DownloadKey, taken: &TakenDownload, failed_asking: Option<i32>) {
    match (taken.another_content, &taken.unfinished_file) {
        // A download that was given up failed with nothing: the failure before it stands.
        (Some(fact), _) => remember_another_content(states, key, AnotherContentFact { failed_asking: failed_asking.or(fact.failed_asking), ..fact }),
        (None, Some(file)) => keep_unfinished_file(states, key, Arc::clone(file), taken.is_plan_alone),
        (None, None) => {}
    }
}

/// The key and the failure number of every `Failed` state.
fn list_failure_numbers(states: &HashMap<DownloadKey, State>) -> impl Iterator<Item = (&DownloadKey, u64)> {
    states.iter().filter_map(|(key, state)| match state {
        State::Failed { failure_number, .. } => Some((key, *failure_number)),
        State::Running { .. } | State::AnotherContent { .. } => None,
    })
}

/// The cloud stated another content than `key`'s, as `fact` says: remembered, and
/// the oldest such word beyond [`ANOTHER_CONTENTS_REMEMBERED`] is forgotten.
fn remember_another_content(states: &mut HashMap<DownloadKey, State>, key: &DownloadKey, fact: AnotherContentFact) {
    states.insert(key.clone(), State::AnotherContent { fact });
    if list_another_content_numbers(states).count() <= ANOTHER_CONTENTS_REMEMBERED {
        return;
    }
    let Some(oldest) = list_another_content_numbers(states).min_by_key(|(_, number)| *number).map(|(key, _)| key.clone()) else { return };
    states.remove(&oldest);
}

/// The key of every `AnotherContent` state, and the number of the download that was
/// answered so.
fn list_another_content_numbers(states: &HashMap<DownloadKey, State>) -> impl Iterator<Item = (&DownloadKey, u64)> {
    states.iter().filter_map(|(key, state)| match state {
        State::AnotherContent { fact } => Some((key, fact.number)),
        State::Running { .. } | State::Failed { .. } => None,
    })
}

/// What the landing of a download of `key` asks of the row: every version the plan's
/// step was planned from (`planned_from`), where it lands as that step; the content
/// alone otherwise — for a read, an open for writing, `Files.Hydrate`, and for a download
/// the plan joined or gave up. Pure.
pub(super) fn decide_landing_condition(key: &DownloadKey, planned_from: Option<&ItemVersions>) -> LandingCondition {
    match planned_from {
        Some(planned_from) => LandingCondition::VersionsUnchanged { item: planned_from.clone() },
        None => LandingCondition::ContentUnchanged { item: key.item, downloaded: key.content.clone() },
    }
}

/// The download states of one mount.
pub(crate) struct ItemDownloadStates {
    states: std::sync::Mutex<States>,
    /// The number of the download started last.
    last_run_number: AtomicU64,
}

impl ItemDownloadStates {
    /// No download runs. Made by the mount's build.
    pub(super) fn new() -> Self {
        ItemDownloadStates { states: std::sync::Mutex::default(), last_run_number: AtomicU64::new(0) }
    }

    /// A download of `key` is asked for by `asker`: joined when one runs, started
    /// otherwise. `waiter`, when one is given, is answered when the download ends, however
    /// it ends. Who asked is kept: a download anything but the plan's pin asked for, with
    /// a waiter or without, is not aborted for the plan, and one the plan started is told
    /// of it ([`wait_for_asker_beyond_plan`](Self::wait_for_asker_beyond_plan)); the
    /// plan's asking, until it is given up ([`withdraw_plan`](Self::withdraw_plan)), and
    /// where the plan starts the download, the versions its landing commits as. After
    /// the stop nothing is started: `waiter` is answered `EIO`. A download that is started
    /// asks the cloud anew: what was remembered of the key from the answer to its last
    /// download ([`is_another_content`](Self::is_another_content)) stays remembered
    /// while this one runs, until an answer to it is accepted
    /// ([`forget_another_content`](Self::forget_another_content)).
    /// Called by `ItemDownloader::download` alone.
    pub(super) fn start_or_join(&self, key: &DownloadKey, asker: &DownloadAsker, waiter: Option<Waiter>) -> ItemDownloadStart {
        let planned_from = match asker {
            DownloadAsker::PlanPin { planned_from } => Some(planned_from.clone()),
            DownloadAsker::Read | DownloadAsker::OpenForWriting | DownloadAsker::FilesInterface => None,
        };
        let is_asker_beyond_plan = planned_from.is_none();
        let mut states = crate::panic::lock(&self.states);
        if states.is_stopped {
            drop(states);
            if let Some(waiter) = waiter {
                let _ = waiter.send(Err(libc::EIO));
            }
            return ItemDownloadStart::Stopped;
        }
        if let Some(State::Running { waiters, is_asked_beyond_plan, is_plan_asking, .. }) = states.by_key.get_mut(key) {
            waiters.extend(waiter);
            if is_asker_beyond_plan {
                is_asked_beyond_plan.send_replace(true);
            } else {
                *is_plan_asking = true;
            }
            return ItemDownloadStart::Joined;
        }
        let number = self.last_run_number.fetch_add(1, Ordering::SeqCst) + 1;
        let (unfinished_file, another_content) = match states.by_key.remove(key) {
            Some(State::Failed { unfinished_file, .. }) => (Some(unfinished_file), None),
            Some(State::AnotherContent { fact }) => (None, Some(fact)),
            Some(State::Running { .. }) | None => (None, None),
        };
        let running = State::Running {
            number,
            waiters: waiter.into_iter().collect(),
            written_up_to: Arc::default(),
            file: None,
            is_file_whole: false,
            abort: None,
            is_asked_beyond_plan: tokio::sync::watch::Sender::new(is_asker_beyond_plan),
            is_plan_asking: !is_asker_beyond_plan,
            planned_from,
            is_landing_begun: false,
            another_content,
        };
        states.by_key.insert(key.clone(), running);
        ItemDownloadStart::Started { run: DownloadRun { key: key.clone(), number }, unfinished_file }
    }

    /// Whether anything but the plan's pin has asked for the download `run`, which runs:
    /// a program waits for it.
    pub(super) fn is_asked_beyond_plan(&self, run: &DownloadRun) -> bool {
        matches!(crate::panic::lock(&self.states).by_key.get(&run.key), Some(State::Running { number, is_asked_beyond_plan, .. }) if *number == run.number && *is_asked_beyond_plan.borrow())
    }

    /// Whether the download `run` runs and lands for a program, by the content alone: a
    /// program started it, or the plan gave its asking up
    /// ([`withdraw_plan`](Self::withdraw_plan)). What came of such a download is the
    /// downloader's to record in the activity; the settlement of the plan's step records
    /// what came of one that lands as that step, and one taken out lands nothing.
    pub(super) fn is_landing_for_program(&self, run: &DownloadRun) -> bool {
        matches!(crate::panic::lock(&self.states).by_key.get(&run.key), Some(State::Running { number, planned_from: None, .. }) if *number == run.number)
    }

    /// Waits until anything but the plan's pin asked for the download `run`: at once for
    /// one a read, an open for writing or `Files.Hydrate` started or has joined. For ever
    /// for a download that runs no more: its task is aborted, or ends by itself. Awaited
    /// by the downloader's task while it waits for a slot of the plan's class, which a
    /// pause holds back: what a program waits for is given an open's slot.
    pub(super) async fn wait_for_asker_beyond_plan(&self, run: &DownloadRun) {
        let asked = match crate::panic::lock(&self.states).by_key.get(&run.key) {
            Some(State::Running { number, is_asked_beyond_plan, .. }) if *number == run.number => Some(is_asked_beyond_plan.subscribe()),
            _ => None,
        };
        let is_asked = match asked {
            Some(mut asked) => asked.wait_for(|is_asked| *is_asked).await.is_ok(),
            None => false,
        };
        if !is_asked {
            std::future::pending::<()>().await;
        }
    }

    /// The task of the download `run` is aborted by `abort`. Called by the downloader
    /// right after it spawned the task.
    ///
    /// When `run` runs no more, the task is aborted at once: it was cancelled, or the
    /// mount stopped, between its asking and this call — or it has ended already, and the
    /// abort does nothing. A newer download of the same key is not touched.
    pub(super) fn keep_abort_handle(&self, run: &DownloadRun, abort: tokio::task::AbortHandle) {
        let mut states = crate::panic::lock(&self.states);
        match states.by_key.get_mut(&run.key) {
            Some(State::Running { number, abort: kept, .. }) if *number == run.number => *kept = Some(abort),
            _ => abort.abort(),
        }
    }

    /// The plan's step gives its asking for the download of `key` up (`WithdrawalCause`):
    /// `true` when it was given up here, and the step ends without the download; `false`
    /// when no download of `key` the plan asks for runs — it ended, and its waiters are
    /// answered — or its landing has begun ([`begin_landing`](Self::begin_landing)), whose
    /// answer the step then waits for. Called by the download of the plan's step
    /// (`ItemDownloader::download_and_land`), of which one runs for an item at a time.
    ///
    /// A download the plan alone asked for — nothing else started or joined it, with a
    /// waiter or without — is taken out with it: an asking after this starts another
    /// download. Its task is aborted, its waiters answered `EIO`, and where
    /// `keeps_unfinished_file` its unfinished file kept as after a failure, as one the
    /// plan alone left; else nothing of it is kept, but what was remembered of the key
    /// before it where no answer was accepted yet. A download a read, an open for writing
    /// or `Files.Hydrate` asked for too goes on for them, and lands by the content alone.
    ///
    /// What the aborted task still says of its download — its guard's
    /// [`abandon`](Self::abandon), a late [`finish`](Self::finish) — is of a
    /// `DownloadRun` that runs no more, and changes nothing, whatever runs for the key by
    /// then.
    pub(super) fn withdraw_plan(&self, key: &DownloadKey, keeps_unfinished_file: bool) -> bool {
        let taken = {
            let mut states = crate::panic::lock(&self.states);
            let Some(State::Running { is_asked_beyond_plan, is_plan_asking, planned_from, is_landing_begun, .. }) = states.by_key.get_mut(key) else { return false };
            if !*is_plan_asking || *is_landing_begun {
                return false;
            }
            if *is_asked_beyond_plan.borrow() {
                (*is_plan_asking, *planned_from) = (false, None);
                return true;
            }
            let Some(taken) = take_running(&mut states.by_key, key) else { return false };
            if keeps_unfinished_file || taken.another_content.is_some() {
                keep_left_by_download(&mut states.by_key, key, &taken, None);
            }
            taken
        };
        taken.abort();
        true
    }

    /// The landing of the download `run` begins: the condition it commits on — as the
    /// plan's step, with the versions it was planned from, where the plan started the
    /// download and asks for it still; by the content alone otherwise
    /// ([`decide_landing_condition`]) —; from here on the plan's asking stands
    /// ([`withdraw_plan`](Self::withdraw_plan) answers `false`). `None` when `run` runs no
    /// more: the plan gave it up, or the mount stopped, and nothing lands. Called by the
    /// landing's job (`ItemDownloader::land`), under the tree lock: this lock is taken
    /// after that one, and nothing waits for the tree while it holds this one.
    pub(super) fn begin_landing(&self, run: &DownloadRun) -> Option<LandingCondition> {
        match crate::panic::lock(&self.states).by_key.get_mut(&run.key) {
            Some(State::Running { number, planned_from, is_landing_begun, .. }) if *number == run.number => {
                *is_landing_begun = true;
                Some(decide_landing_condition(&run.key, planned_from.as_ref()))
            }
            _ => None,
        }
    }

    /// The landing of the download `run` as the plan's step found that no pin holds for
    /// the file any more: whether nothing lands. Where nothing but the plan asked for the
    /// download, it is taken out under this one lock, and its waiters answered `EIO` — an
    /// asking after this starts another download, and none joins one that lands nothing
    /// —; its file is whole, and nothing of it is kept: `true`. Also `true` when `run`
    /// runs no more. `false` where anything else asked for it too: the landing lands it
    /// for them by the content alone, and joins after this hear that landing. Called by
    /// the landing's job (`ItemDownloader::land`).
    pub(super) fn close_unless_asked_beyond_plan(&self, run: &DownloadRun) -> bool {
        let taken = {
            let mut states = crate::panic::lock(&self.states);
            match states.by_key.get(&run.key) {
                Some(State::Running { number, is_asked_beyond_plan, .. }) if *number == run.number => {
                    if *is_asked_beyond_plan.borrow() {
                        return false;
                    }
                    take_running(&mut states.by_key, &run.key)
                }
                _ => return true,
            }
        };
        for waiter in taken.into_iter().flat_map(|taken| taken.waiters) {
            let _ = waiter.send(Err(libc::EIO));
        }
        true
    }

    /// The mount stops: every running download is aborted and its waiters answered `EIO`,
    /// and from here on no download is started
    /// ([`start_or_join`](Self::start_or_join) answers `Stopped`) — under the one lock, so
    /// that no asking comes between the two. Nothing of the aborted ones is kept; what
    /// the failed ones left stays until the states go.
    pub(super) fn stop(&self) {
        let taken: Vec<TakenDownload> = {
            let mut states = crate::panic::lock(&self.states);
            states.is_stopped = true;
            let running: Vec<DownloadKey> = states.by_key.iter().filter(|(_, state)| matches!(state, State::Running { .. })).map(|(key, _)| key.clone()).collect();
            running.iter().filter_map(|key| take_running(&mut states.by_key, key)).collect()
        };
        taken.into_iter().for_each(TakenDownload::abort);
    }

    /// The download `run` writes into `file` from now on; how far it was written, raised
    /// by the downloader as bytes come. A download that runs no more keeps nothing of it.
    pub(super) fn begin_writing(&self, run: &DownloadRun, file: Arc<File>) -> Arc<AtomicU64> {
        let mut states = crate::panic::lock(&self.states);
        match states.by_key.get_mut(&run.key) {
            Some(State::Running { number, written_up_to, file: writes_into, .. }) if *number == run.number => {
                *writes_into = Some(file);
                Arc::clone(written_up_to)
            }
            // Abandoned or aborted meanwhile: nobody reads what it writes.
            _ => Arc::default(),
        }
    }

    /// The file of the download `run` holds the whole content, checked: it goes to its
    /// landing, where it may be given a name — and a file that had a name and lost it can
    /// never be named again. However the download ends from here on, its file is not
    /// kept to be gone on from: the next download of the key starts with a new one. A
    /// read is still answered from it while the download runs.
    pub(super) fn end_writing(&self, run: &DownloadRun) {
        if let Some(State::Running { number, is_file_whole, .. }) = crate::panic::lock(&self.states).by_key.get_mut(&run.key) {
            if *number == run.number {
                *is_file_whole = true;
            }
        }
    }

    /// The file and the watermark of the running download of `key`: a read of a range it
    /// has written already is answered from it. Called by read.
    ///
    /// The watermark is raised by the downloader's source alone, and only for bytes of
    /// an answer it has told to be of the key's content
    /// (`item_downloader::download_source`): what is below it is of that content.
    pub(super) fn find_running_download(&self, key: &DownloadKey) -> Option<RunningDownloadFile> {
        match crate::panic::lock(&self.states).by_key.get(key) {
            Some(State::Running { written_up_to, file: Some(file), .. }) => Some(RunningDownloadFile { file: Arc::clone(file), written_up_to: written_up_to.load(Ordering::SeqCst) }),
            _ => None,
        }
    }

    /// The download `run` ended: from here on it runs no more
    /// ([`is_downloading`](Self::is_downloading) says so), and its waiters are to hear
    /// `outcome` (the errno of a failure) — answered by the caller once it told the end
    /// to whoever watches the folder ([`WaitersToAnswer::answer`]). A failure keeps the
    /// unfinished file, unless it is whole ([`end_writing`](Self::end_writing)) — or,
    /// where the download accepted no answer of the cloud, what was remembered of the key
    /// before it ([`is_another_content`](Self::is_another_content)), with this failure's
    /// errno as the failure that stands for the key
    /// ([`find_another_content`](Self::find_another_content)). Nothing for a download
    /// that runs no more — it was aborted, or this is said twice: no waiter to answer.
    pub(super) fn finish(&self, run: &DownloadRun, outcome: Result<(), i32>) -> WaitersToAnswer {
        let key = &run.key;
        let nobody = WaitersToAnswer { waiters: Vec::new(), outcome };
        let waiters = {
            let mut states = crate::panic::lock(&self.states);
            if !is_running(&states.by_key, run) {
                return nobody;
            }
            let Some(taken) = take_running(&mut states.by_key, key) else { return nobody };
            if let Err(errno) = outcome {
                keep_left_by_download(&mut states.by_key, key, &taken, Some(errno));
            }
            taken.waiters
        };
        WaitersToAnswer { waiters, outcome }
    }

    /// The download `run` ended because the cloud stated another content of the item than
    /// the key's in an answer to it: from here on it runs no more, its waiters are to
    /// hear `ESTALE` ([`WaitersToAnswer::answer`], as for [`finish`](Self::finish)),
    /// nothing of its file is kept, and the key is remembered as such
    /// ([`is_another_content`](Self::is_another_content)), among the latest
    /// [`ANOTHER_CONTENTS_REMEMBERED`]. Nothing for a download that runs no more. A
    /// download the cloud answered with no such file, or with nothing to tell the content
    /// by, did not end so: it failed ([`finish`](Self::finish)).
    pub(super) fn finish_as_another_content(&self, run: &DownloadRun) -> WaitersToAnswer {
        let nobody = WaitersToAnswer { waiters: Vec::new(), outcome: Err(libc::ESTALE) };
        let mut states = crate::panic::lock(&self.states);
        if !is_running(&states.by_key, run) {
            return nobody;
        }
        let Some(taken) = take_running(&mut states.by_key, &run.key) else { return nobody };
        remember_another_content(&mut states.by_key, &run.key, AnotherContentFact { number: run.number, failed_asking: None });
        WaitersToAnswer { waiters: taken.waiters, ..nobody }
    }

    /// Whether the cloud stated another content than the key's in the last answer it
    /// gave to a download of `key`, and has given none since: also while the next
    /// download of the key runs and its source has accepted no answer. A read through a
    /// handle opened as that content asks for the whole download then, or joins the one
    /// that runs, which asks the cloud anew; what reads it decides what else is asked
    /// (`item_kernel_requests`). Forgotten when a download of the key accepts an answer
    /// ([`forget_another_content`](Self::forget_another_content)), and with the item
    /// ([`forget_item`](Self::forget_item)); a key beyond the latest
    /// [`ANOTHER_CONTENTS_REMEMBERED`] is remembered no more. Called by read, and by the
    /// downloader for what it tells of a download.
    pub(crate) fn is_another_content(&self, key: &DownloadKey) -> bool {
        self.find_another_content(key).is_some()
    }

    /// What is remembered of `key` when the cloud stated another content for it
    /// ([`is_another_content`](Self::is_another_content)): with the failure that stands
    /// for the key since, when its last download got no answer of the cloud. Called by
    /// the downloader, before it tells the states of a download's end, for whether
    /// that end is news (`item_downloader::decide_end_news`).
    pub(super) fn find_another_content(&self, key: &DownloadKey) -> Option<AnotherContentFact> {
        match crate::panic::lock(&self.states).by_key.get(key) {
            Some(State::AnotherContent { fact }) => Some(*fact),
            Some(State::Running { another_content, .. }) => *another_content,
            Some(State::Failed { .. }) | None => None,
        }
    }

    /// The cloud answered the download `run` with the content of its key: what was
    /// remembered of the key from the answer to the download before it
    /// ([`is_another_content`](Self::is_another_content)) is void from here on. Called
    /// by the download's source for every answer it accepts
    /// (`item_downloader::download_source`). Nothing for a download that runs no more,
    /// whatever runs for the key since.
    pub(super) fn forget_another_content(&self, run: &DownloadRun) {
        if let Some(State::Running { number, another_content, .. }) = crate::panic::lock(&self.states).by_key.get_mut(&run.key) {
            if *number == run.number {
                *another_content = None;
            }
        }
    }

    /// The download `run` was dropped without an end — a panic, an abort of its task from
    /// outside the states: its waiters get `EIO`, and nothing of it is kept; the key is
    /// remembered as before it where it accepted no answer. What a guard
    /// the task holds calls when it is dropped, whatever dropped it: for a download that
    /// ended or was aborted here it changes nothing.
    pub(super) fn abandon(&self, run: &DownloadRun) {
        let taken = {
            let mut states = crate::panic::lock(&self.states);
            if !is_running(&states.by_key, run) {
                return;
            }
            let taken = take_running(&mut states.by_key, &run.key);
            if let Some(fact) = taken.as_ref().and_then(|taken| taken.another_content) {
                remember_another_content(&mut states.by_key, &run.key, fact);
            }
            taken
        };
        for waiter in taken.into_iter().flat_map(|taken| taken.waiters) {
            let _ = waiter.send(Err(libc::EIO));
        }
    }

    /// The files of the downloads that began and did not land, each with its item: the
    /// file a running download writes into, unless it is whole already and on its way to
    /// its landing ([`end_writing`](Self::end_writing)), and the unfinished file kept of
    /// a download that failed, to be gone on from. None has a name in the backing
    /// directory: they are held here alone. In no order. For the test support of the
    /// daemon (`ItemFilesInterface::list_unfinished_downloads`).
    #[cfg(any(test, feature = "fault-injection"))]
    pub(super) fn list_unfinished_files(&self) -> Vec<(LocalItemId, Arc<File>)> {
        let states = crate::panic::lock(&self.states);
        states
            .by_key
            .iter()
            .filter_map(|(key, state)| match state {
                State::Running { file: Some(file), is_file_whole: false, .. } => Some((key.item, Arc::clone(file))),
                State::Running { file: None, .. } | State::Running { is_file_whole: true, .. } => None,
                State::Failed { unfinished_file, .. } => Some((key.item, Arc::clone(unfinished_file))),
                State::AnotherContent { .. } => None,
            })
            .collect()
    }

    /// Whether a download of `item` runs, of any content: the state attribute, free-up.
    pub(super) fn is_downloading(&self, item: LocalItemId) -> bool {
        crate::panic::lock(&self.states).by_key.iter().any(|(key, state)| key.item == item && matches!(state, State::Running { .. }))
    }

    /// Nothing is kept of `item` any more: its row is gone, or it shows another content.
    /// Called by the steps towards the folder that remove an item or take the cloud's
    /// content.
    pub(crate) fn forget_item(&self, item: LocalItemId) {
        // The unfinished files of every content of it, and what was remembered of each; a
        // download of it that runs is left to its landing, which finds the row changed.
        crate::panic::lock(&self.states).by_key.retain(|key, state| match state {
            State::Running { another_content, .. } => {
                if key.item == item {
                    *another_content = None;
                }
                true
            }
            State::Failed { .. } | State::AnotherContent { .. } => key.item != item,
        });
    }

    /// The items of the unfinished files kept that the plan alone left: by a download the
    /// plan gave up ([`withdraw_plan`](Self::withdraw_plan)), or one nothing else asked
    /// for that failed. Each is kept, to be gone on from, while a pin holds for its file.
    pub(crate) fn list_plan_unfinished_items(&self) -> BTreeSet<LocalItemId> {
        let states = crate::panic::lock(&self.states);
        states.by_key.iter().filter(|(_, state)| matches!(state, State::Failed { is_left_by_plan: true, .. })).map(|(key, _)| key.item).collect()
    }

    /// The unfinished files the plan alone left of each of `items` are let go: no pin
    /// holds for their file any more. What a read, an open for writing or `Files.Hydrate`
    /// left is kept, as everything else of the items. Called for the plan's round
    /// (`FolderSteps::forget_unpinned_unfinished_files`).
    pub(crate) fn forget_plan_unfinished_files(&self, items: &BTreeSet<LocalItemId>) {
        crate::panic::lock(&self.states).by_key.retain(|key, state| !(matches!(state, State::Failed { is_left_by_plan: true, .. }) && items.contains(&key.item)));
    }

    /// How many wait for the running download of `key`: for a test that must know an
    /// asking has joined before it goes on.
    #[cfg(test)]
    pub(crate) fn count_waiters(&self, key: &DownloadKey) -> usize {
        match crate::panic::lock(&self.states).by_key.get(key) {
            Some(State::Running { waiters, .. }) => waiters.len(),
            _ => 0,
        }
    }
}

/// A caller in the daemon that waits for a download to end: told that it ended well, or the
/// errno it failed with.
pub(super) type Waiter = oneshot::Sender<Result<(), i32>>;

/// The waiters of a download that ended, with what they hear: answered by
/// [`answer`](Self::answer), which the downloader calls once it told the end to whoever
/// watches the folder — a waiter hears the end after everything else was told of it.
/// Made by [`ItemDownloadStates::finish`] and
/// [`ItemDownloadStates::finish_as_another_content`].
#[must_use = "the waiters hear nothing until `answer` is called"]
pub(super) struct WaitersToAnswer {
    waiters: Vec<Waiter>,
    outcome: Result<(), i32>,
}

impl WaitersToAnswer {
    /// Each waiter hears the download's end.
    pub(super) fn answer(self) {
        for waiter in self.waiters {
            let _ = waiter.send(self.outcome);
        }
    }
}

/// The file a running download writes into, and how far it is written in order.
#[derive(Debug, Clone)]
pub(super) struct RunningDownloadFile {
    pub(super) file: Arc<File>,
    pub(super) written_up_to: u64,
}

/// What a program did with a file that is not on disk, as the rule of its whole download
/// counts it (`docs/design/mount.md` §5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FileReading {
    /// The file was opened to be read.
    Opened,
    /// `bytes` of it were read as ranges.
    Read { bytes: u64 },
}

/// Whether the whole of a file `file_size` long is to be downloaded after `reading`,
/// `bytes_read` bytes of it having been read as ranges through the open by then, this
/// reading's counted in (`item_handles::BytesReadAsRanges`). Pure.
///
/// - At a read: once the bytes read reach `download_after`, or the whole file when it is
///   smaller — it would be fetched again at every read otherwise. `download_after` 0
///   downloads at the first read.
/// - At an open, through which nothing was read yet: once the whole file was read, which
///   is so of an empty file alone, whose reads never ask for a byte: its open is all a
///   program does with it. An open reads nothing, so `download_after` 0 does not download
///   at it: a program that opens a file and reads none of it downloads nothing.
pub(super) fn is_whole_download_due(reading: FileReading, bytes_read: u64, file_size: u64, download_after: u64) -> bool {
    match reading {
        FileReading::Opened => bytes_read >= file_size,
        FileReading::Read { .. } => bytes_read >= download_after.min(file_size),
    }
}

#[cfg(test)]
mod tests;
