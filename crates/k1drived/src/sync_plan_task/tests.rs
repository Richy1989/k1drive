//! What the plan's task publishes and announces, over the mount's fixture with its
//! stand-in for the runners, its poll handle and its clock: the queue's status after a
//! plan, after a settled round and at the tick, and what a settlement wrote and changed.

use std::sync::Mutex;

use k1drive_tree::{ActivityKind, ActivityRow, ConflictRow, LocalItemId, PinnedFilesToDownload};

use super::*;
use crate::mount::item_fixture::ItemFixture;
use crate::cloud_steps::lost_answers::LostAnswers;
use crate::status::snapshot::{DiskSpaceShortage, UploadQueueStatus, SyncSnapshot};

/// A call of the task's announcer of marks: the items, and whether a step ran for any of
/// them when it was called.
type MarksCall = (Vec<LocalItemId>, bool);

/// A plan's task over the fixture, and what it tells that a test reads.
struct TaskFixture {
    fixture: ItemFixture,
    task: Arc<SyncPlanTask>,
    state: SyncStateHandle,
    marks_calls: Arc<Mutex<Vec<MarksCall>>>,
    /// The unsent counts the task told, in order; the last is watched.
    unsent_counts: Arc<Mutex<Vec<u64>>>,
    last_unsent_count: tokio::sync::watch::Sender<Option<u64>>,
    after_folder_steps: Arc<tokio::sync::Notify>,
    /// How often the task asked for `LocalBytes` to be measured again.
    local_space_kicks: Arc<AtomicU64>,
    /// How often the task asked its reader of the quota.
    quota_read_count: Arc<AtomicUsize>,
    /// What the task's reader of the free space answers, in bytes: plenty, until a test
    /// says otherwise.
    free_space: Arc<Mutex<Option<u64>>>,
    /// What the task tells of the uploads that ended.
    transfer_ends: TransferEnds,
    /// Kept for as long as the task: the fake OneDrive the cancellations of sessions ask.
    _fake_onedrive: crate::fake_onedrive::FakeGraph,
}

impl TaskFixture {
    /// The task, not running: a test calls what it publishes by, or runs its loop.
    fn new() -> Self {
        let fixture = ItemFixture::new();
        let fake_onedrive = fixture.runtime().block_on(fixture.start_fake_onedrive());
        let graph = fixture.cloud_access(&fake_onedrive);
        let drive = Arc::clone(graph.own_drive());
        let mut snapshot = SyncSnapshot::default();
        snapshot.folder.root_path = fixture.folder().display().to_string();
        let state = SyncStateHandle::new(snapshot);
        let (marks_calls, unsent_counts, after_folder_steps) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())), Arc::new(tokio::sync::Notify::new()));
        let marks_announcer = {
            let (marks_calls, running_steps) = (Arc::clone(&marks_calls), Arc::clone(&fixture.running_steps));
            Arc::new(move |items: Vec<LocalItemId>| {
                let is_step_running = items.iter().any(|item| running_steps.has_running_step(*item));
                marks_calls.lock().unwrap().push((items, is_step_running));
            })
        };
        let last_unsent_count = tokio::sync::watch::Sender::new(None);
        let quota_read_count = Arc::new(AtomicUsize::new(0));
        let local_space_kicks = Arc::new(AtomicU64::new(0));
        let transfer_ends = TransferEnds::default();
        let unsent_count_report = {
            let (unsent_counts, last_unsent_count) = (Arc::clone(&unsent_counts), last_unsent_count.clone());
            Arc::new(move |unsent| {
                unsent_counts.lock().unwrap().push(unsent);
                last_unsent_count.send_replace(Some(unsent));
            })
        };
        let free_space = Arc::new(Mutex::new(Some(u64::MAX)));
        let task = SyncPlanTask::new(SyncPlanTaskParts {
            store: fixture.store.clone(),
            sync_plan_wake: Arc::clone(&fixture.sync_plan_wake),
            shared_folder_states: Arc::clone(&fixture.shared_folder_states),
            step_runners: fixture.step_runners_stand_in(),
            session_cancellations: SessionCancellations::new(graph.clone(), LostAnswers::new(graph, Arc::clone(&fixture.tree_lock)), Arc::clone(&fixture.running_steps)),
            running_steps: Arc::clone(&fixture.running_steps),
            sending_holds: Arc::clone(&fixture.sending_holds),
            cloud_space: Arc::clone(&fixture.cloud_space),
            published_plan: Arc::clone(&fixture.published_plan),
            poll: fixture.poll_handle().0,
            pool: Arc::clone(&fixture.pool),
            state: state.clone(),
            settings: PlanSettings { computer_name: "here".into(), quiet_time: 0, items_read_at_once: 100 },
            start_check: StartCheckFindings { held_items: BTreeSet::new(), has_unread_part: false, unresolved_path_count: 0, bound_by_mark_in: BTreeSet::new() },
            folder: fixture.folder(),
            clock: fixture.clock(),
            quota_reader: {
                let quota_read_count = Arc::clone(&quota_read_count);
                Arc::new(move || {
                    quota_read_count.fetch_add(1, Ordering::SeqCst);
                    Box::pin(async { None })
                })
            },
            drive: Arc::clone(&drive),
            activity: Arc::new(Activity::new(state.clone())),
            transfer_ends: transfer_ends.clone(),
            marks_announcer,
            after_folder_steps: Some(Arc::clone(&after_folder_steps)),
            unsent_count_report,
            local_space_kick: {
                let local_space_kicks = Arc::clone(&local_space_kicks);
                Arc::new(move || {
                    local_space_kicks.fetch_add(1, Ordering::SeqCst);
                })
            },
            free_space_reader: {
                let free_space = Arc::clone(&free_space);
                Arc::new(move || *free_space.lock().unwrap())
            },
            free_space_reserve_reader: Arc::new(|| disk_space::count_reserve_bytes(10)),
        });
        TaskFixture { fixture, task, state, marks_calls, unsent_counts, last_unsent_count, after_folder_steps, local_space_kicks, quota_read_count, free_space, transfer_ends, _fake_onedrive: fake_onedrive }
    }

    fn upload_queue(&self) -> UploadQueueStatus {
        self.state.get().upload_queue
    }

    /// Publishes the queue's status as the loop does, with the task's parts.
    fn publish_queue_status(&self, is_counts_read: bool) {
        self.fixture.runtime().block_on(crate::upload_queue::publish_queue_status(&self.task.upload_queue_parts(), &self.task.listed_uploads, is_counts_read));
    }

    /// Waits until what the task published says `is_reached`: the state is watched, no
    /// time is waited for. A minute bounds a test that would hang.
    async fn wait_for_state(&self, what: &str, is_reached: impl Fn(&SyncSnapshot) -> bool) {
        let mut published = self.state.subscribe();
        let reached = tokio::time::timeout(Duration::from_secs(60), published.wait_for(|snapshot| is_reached(snapshot))).await;
        assert!(reached.is_ok_and(|reached| reached.is_ok()), "the task never published {what}: {:?}", self.state.get());
    }

    fn running_step(item: LocalItemId, class: StepClass, sent: u64, total: u64) -> RunningStep {
        RunningStep { id: 0, class, item, other_items: Vec::new(), destination: None, sent, total }
    }
}

/// A folder's mark says "blocked" by the items below it that show it: an item left here
/// shows no mark, so a refusal it still holds puts none on the folders above it.
#[test]
fn the_folders_above_a_blocked_item_with_a_mark_are_blocked_and_none_above_one_left_here() {
    let fixture = ItemFixture::new();
    let docs = fixture.make_own_directory("docs").local_item_id;
    let blocked = fixture.make_own_file("docs/a.txt", b"a").local_item_id;
    let other = fixture.make_own_directory("other").local_item_id;
    let left_here = fixture.make_own_file("other/notes.tmp", b"ignored by *.tmp").local_item_id;
    let found = fixture.runtime().block_on(find_directories_above_blocked(&fixture.store, vec![blocked, left_here])).expect("the rows are read");
    assert!(found.contains(&docs) && !found.contains(&other), "{found:?}");
}

#[test]
fn the_progress_tick_comes_a_second_on_while_a_step_sends_content_and_at_no_other_time() {
    let step = |class| TaskFixture::running_step(LocalItemId::new(5), class, 0, 0);
    assert_eq!(decide_progress_tick(&[], 100), None, "nothing runs");
    assert_eq!(decide_progress_tick(&[step(StepClass::Content)], 100), Some(101));
    for class in [StepClass::Metadata, StepClass::Download, StepClass::Folder, StepClass::Hash, StepClass::Row] {
        assert_eq!(decide_progress_tick(&[step(class)], 100), None, "{class:?} has no bytes to publish");
        assert_eq!(decide_progress_tick(&[step(class), step(StepClass::Content)], 100), Some(101), "{class:?} beside an upload");
    }
    assert_eq!(decide_progress_tick(&[step(StepClass::Content)], i64::MAX), Some(i64::MAX), "the last second there is");
}

/// An upload `Transfers.Uploads` listed is told ended, as its step is settled, under the
/// number and the path it was listed with last — also when its file went meanwhile, which
/// drops it from the list; a step that was never listed ends unsaid.
#[test]
fn an_upload_that_was_listed_is_told_ended_as_its_step_is_settled() {
    let task_fixture = TaskFixture::new();
    let (fixture, task) = (&task_fixture.fixture, &task_fixture.task);
    let run = fixture.runtime();
    let file = fixture.make_own_file("first.txt", b"12345").local_item_id;
    let mut ends = task_fixture.transfer_ends.subscribe();
    let settle_as = |item, outcome| {
        let ended = EndedStep { step: SyncStep::Cloud(k1drive_tree::CloudStep::SendContent { item }), outcome, plan_count_at_start: 0 };
        run.block_on(task.settle_steps(vec![ended]));
    };
    let settle = |outcome| settle_as(fixture.versions_of(file), outcome);

    assert!(fixture.running_steps.begin(TaskFixture::running_step(file, StepClass::Content, 2, 5)));
    task_fixture.publish_queue_status(true);
    let listed = task_fixture.upload_queue().uploads;
    settle(StepOutcome::NotRun(StepObstacle::OpenForWriting));
    let told = TransferEnd { direction: Direction::Upload, id: listed[0].id, path: listed[0].path.clone(), outcome: k1drive_dbus::TransferOutcome::Retry, reason: Reason::OpenForWriting.to_string() };
    assert_eq!(ends.try_recv().ok(), Some(told));
    assert!(!fixture.running_steps.has_running_step(file), "settled");

    // Begun and settled with no publish between: another number than the one listed.
    assert!(fixture.running_steps.begin(TaskFixture::running_step(file, StepClass::Content, 0, 5)));
    settle(StepOutcome::NotRun(StepObstacle::SendingStopped));
    assert!(ends.try_recv().is_err(), "never listed, nothing to end");

    // Listed, renamed, then removed while it is sent: the list drops it, its end still comes.
    assert!(fixture.running_steps.begin(TaskFixture::running_step(file, StepClass::Content, 1, 5)));
    task_fixture.publish_queue_status(true);
    fixture.move_here(file, "renamed.txt");
    task_fixture.publish_queue_status(true);
    let renamed = task_fixture.upload_queue().uploads;
    assert_eq!(renamed.iter().map(|upload| upload.path.clone()).collect::<Vec<_>>(), [fixture.disk_path("renamed.txt").display().to_string()]);
    let versions = fixture.versions_of(file);
    fixture.remove_here(file);
    task_fixture.publish_queue_status(true);
    assert_eq!(task_fixture.upload_queue().uploads, [], "a file gone has no path to list");
    settle_as(versions, StepOutcome::NotRun(StepObstacle::SendingStopped));
    let told = ends.try_recv().expect("the end of what was listed");
    assert_eq!((told.id, told.path, told.outcome), (renamed[0].id, renamed[0].path.clone(), k1drive_dbus::TransferOutcome::Stopped));
    assert!(ends.try_recv().is_err(), "told once");
}

/// A stop aborts the step of a listed upload: its end is told `stopped` there, once, though
/// no outcome of the step is settled — and one settled after all finds it told.
#[test]
fn the_upload_of_a_listed_step_a_stop_aborts_is_told_stopped_once() {
    let task_fixture = TaskFixture::new();
    let (fixture, task) = (&task_fixture.fixture, &task_fixture.task);
    let run = fixture.runtime();
    let (listed, unlisted) = (fixture.make_own_file("listed.txt", b"12345").local_item_id, fixture.make_own_file("unlisted.txt", b"12").local_item_id);
    let mut ends = task_fixture.transfer_ends.subscribe();
    assert!(fixture.running_steps.begin(TaskFixture::running_step(listed, StepClass::Content, 2, 5)));
    task_fixture.publish_queue_status(true);
    let upload = task_fixture.upload_queue().uploads[0].clone();
    assert!(fixture.running_steps.begin(TaskFixture::running_step(unlisted, StepClass::Content, 0, 2)));

    task.abort_steps();
    assert!(!fixture.running_steps.has_running_step(listed) && !fixture.running_steps.has_running_step(unlisted), "both aborted");
    let told = TransferEnd { direction: Direction::Upload, id: upload.id, path: upload.path, outcome: k1drive_dbus::TransferOutcome::Stopped, reason: String::new() };
    assert_eq!(ends.try_recv().ok(), Some(told));
    assert!(ends.try_recv().is_err(), "the step never listed ends unsaid");
    // An outcome its task sent before the abort is settled with no running step: nothing more.
    let ended = EndedStep { step: SyncStep::Cloud(k1drive_tree::CloudStep::SendContent { item: fixture.versions_of(listed) }), outcome: StepOutcome::NotRun(StepObstacle::SendingStopped), plan_count_at_start: 0 };
    run.block_on(task.settle_steps(vec![ended]));
    assert!(ends.try_recv().is_err(), "told once");
}

#[test]
fn the_status_is_published_after_a_plan_and_after_a_settled_round_and_the_marks_once_the_step_is_ended() {
    let task_fixture = TaskFixture::new();
    let (fixture, task) = (&task_fixture.fixture, &task_fixture.task);
    let own = fixture.make_own_file("own.txt", b"12345").local_item_id;
    let listed = fixture.list_cloud_file("listed.txt", b"in OneDrive").local_item_id;
    let stop = CancellationToken::new();
    fixture.runtime().block_on(async {
        let running = tokio::spawn(Arc::clone(task).run(stop.clone()));
        // The first listing of this run has not ended: the plan is made and published, and nothing is sent.
        task_fixture.wait_for_state("the unsent file after the first plan", |snapshot| snapshot.upload_queue.pending_count == 1 && snapshot.upload_queue.pending_bytes == 5).await;
        assert_eq!(fixture.find_item(own).unwrap().cloud_item, None, "sending is held: the file is not sent");
        assert_eq!(task_fixture.unsent_counts.lock().unwrap().first(), Some(&1), "the unsent count of the plan's reading is told with every plan");
        // The listing ended: the file is sent, its step settled, and the round's status says nothing is unsent.
        fixture.sending_holds.set_listing_ended();
        task_fixture.wait_for_state("an empty queue after the settled round", |snapshot| snapshot.upload_queue.pending_count == 0 && snapshot.cycle.items_placed == 2).await;
        // And the plan made after that round tells that nothing is unsent.
        let mut told = task_fixture.last_unsent_count.subscribe();
        let told_nothing_unsent = tokio::time::timeout(Duration::from_secs(60), told.wait_for(|unsent| *unsent == Some(0))).await;
        assert!(told_nothing_unsent.is_ok_and(|told| told.is_ok()), "the task never told that nothing is unsent: {:?}", task_fixture.unsent_counts.lock().unwrap());
        stop.cancel();
        running.await.expect("the loop returns at the stop");
    });
    assert!(fixture.find_item(own).unwrap().cloud_item.is_some(), "the file was sent");
    assert!(fixture.find_item(listed).unwrap().local.is_some(), "the listed file is shown");
    assert_eq!(task_fixture.upload_queue(), UploadQueueStatus::default(), "a stopped sync shows no count of its own");
    assert_eq!(task_fixture.unsent_counts.lock().unwrap().last(), Some(&0));

    // The marks of the sent file were announced when its step towards the cloud began, while it ran, and when it was settled, once it ran no more.
    let marks_calls: Vec<MarksCall> = task_fixture.marks_calls.lock().unwrap().iter().filter(|(items, _)| items.contains(&own)).cloned().collect();
    assert_eq!(marks_calls.first(), Some(&(vec![own], true)), "at its start the step runs: {marks_calls:?}");
    assert_eq!(marks_calls.last(), Some(&(vec![own], false)), "at its settlement the step is ended: {marks_calls:?}");
    assert!(task_fixture.marks_calls.lock().unwrap().iter().all(|(items, _)| !items.contains(&listed)), "a step towards the folder changes no sync mark");
    // The step towards the folder that showed the listed file nudged the thumbnail filler.
    assert!(futures_util::FutureExt::now_or_never(task_fixture.after_folder_steps.notified()).is_some());
    // Every plan asked for `LocalBytes` to be measured again.
    let (kicks, plans) = (task_fixture.local_space_kicks.load(Ordering::SeqCst), task.plan_count.load(Ordering::SeqCst));
    assert!(plans > 0 && kicks >= plans, "{kicks} kicks for {plans} plans");
}

/// What is left to download of the pinned files is published with the plan whose reading
/// counted them: all of them as soon as they are pinned, before any step ran, and none
/// once the content landed. A stopped sync shows none.
#[test]
fn the_pinned_files_to_download_are_published_with_the_plan_that_counted_them() {
    let task_fixture = TaskFixture::new();
    let (fixture, task) = (&task_fixture.fixture, &task_fixture.task);
    let published = || task_fixture.state.get().transfers.pinned_files_to_download;
    let files = |items: &[LocalItemId], bytes: u64| PinnedFilesToDownload { items: Arc::new(items.iter().copied().collect()), bytes };
    // As a round does with the causes it was woken by: noted, then the plan made and published.
    let plan_and_publish_for = |causes: &[WakeCause]| {
        task.missing_pinned_files.note_wake_causes(&causes.iter().copied().collect());
        fixture.runtime().block_on(async {
            let round = task.make_plan(task.gather_daemon_facts()).await.expect("the store is read");
            task.publish_round(&round, None).await;
        })
    };
    let plan_and_publish = || plan_and_publish_for(&[]);
    let directory = fixture.show_cloud_directory("kept");
    let first = fixture.show_cloud_file("kept/a.txt", b"theirs").local_item_id;
    let second = fixture.show_cloud_file("kept/b.txt", b"theirs too").local_item_id;
    plan_and_publish();
    assert_eq!(published(), PinnedFilesToDownload::default(), "nothing is pinned");

    let cloud_item = directory.cloud_item.clone().expect("bound");
    fixture.write_rows(move |store| store.set_pin(&cloud_item, true));
    plan_and_publish_for(&[WakeCause::UserAnswered]);
    assert_eq!(published(), files(&[first, second], 16), "both, though no step ran");

    // During a pause a program read the first, and it landed: the plan it woke finds it on the disk.
    fixture.sending_holds.set_paused(Some(None));
    fixture.write_rows(move |store| store.item_store().set_content_presence(first, k1drive_tree::ContentPresence::OnDisk));
    plan_and_publish_for(&[WakeCause::PinnedFileLanded]);
    assert_eq!(published(), files(&[second], 10), "one landed");
    fixture.write_rows(move |store| store.item_store().set_content_presence(second, k1drive_tree::ContentPresence::OnDisk));
    plan_and_publish_for(&[WakeCause::PinnedFileLanded]);
    assert_eq!(published(), PinnedFilesToDownload::default());
    assert!(!task.missing_pinned_files.is_reader_asked(), "and the reader is asked no more");
}

fn event(fixture: &ItemFixture, kind: ActivityKind, path: &str) -> ActivityRow {
    ActivityRow { at: 1_700_000_000, kind, path: fixture.disk_path(path).display().to_string(), detail: String::new() }
}

#[test]
fn what_a_settlement_wrote_is_announced_and_the_conflicts_counted_again_unless_the_loop_is_stopping() {
    let task_fixture = TaskFixture::new();
    let (fixture, task) = (&task_fixture.fixture, &task_fixture.task);
    let run = fixture.runtime();
    let activity = Arc::clone(&task.parts.activity);
    activity.attach(fixture.store.clone(), &fixture.folder());
    let mut announced = activity.subscribe();
    // A conflict on record whose copy is there; the count on the bus is as it was at the attach.
    let add_conflict = |name: &str| {
        fixture.write_disk_file(name, b"the copy");
        let row = ConflictRow { at: 1_700_000_000, original: fixture.disk_path("report.txt").display().to_string(), kept_copy: fixture.disk_path(name).display().to_string() };
        fixture.write_rows(move |store| store.add_conflicts(&[row]));
    };
    add_conflict("report (copy 1).txt");
    let conflict_count = || task_fixture.state.get().local.conflict_count;
    assert_eq!(conflict_count(), 0);

    // No conflict among what was written: every event is announced, in the order written, and nothing is counted.
    let (uploaded, moved) = (event(fixture, ActivityKind::Uploaded, "a.txt"), event(fixture, ActivityKind::CloudMoved, "b.txt"));
    run.block_on(task.announce_settled_steps(&[], &[uploaded.clone(), moved.clone()]));
    assert_eq!([announced.try_recv().ok(), announced.try_recv().ok(), announced.try_recv().ok()], [Some(uploaded), Some(moved), None]);
    assert_eq!(conflict_count(), 0);
    assert!(futures_util::FutureExt::now_or_never(task_fixture.after_folder_steps.notified()).is_none() && task_fixture.marks_calls.lock().unwrap().is_empty(), "no step was settled: no mark, no nudge");

    // A conflict was written: `Conflicts.Count` says it when the call returns.
    let conflict = ActivityRow { detail: fixture.disk_path("report (copy 1).txt").display().to_string(), ..event(fixture, ActivityKind::Conflict, "report.txt") };
    run.block_on(task.announce_settled_steps(&[], &[conflict.clone()]));
    assert_eq!((announced.try_recv().ok(), conflict_count()), (Some(conflict.clone()), 1));

    // Once the loop is stopping the event is still announced, and the count is not asked: nothing waits for the disk at a stop.
    add_conflict("report (copy 2).txt");
    fixture.sending_holds.set_stopping();
    run.block_on(task.announce_settled_steps(&[], &[conflict.clone()]));
    assert_eq!((announced.try_recv().ok(), conflict_count()), (Some(conflict), 1));
}

/// `Folder.Refresh()` on a running sync: the task it wakes is the one that reads the quota,
/// once; a quota somebody else read and applied is not read again.
#[test]
fn a_refresh_reads_the_quota_once_and_a_quota_read_by_another_is_not_read_again() {
    let task_fixture = TaskFixture::new();
    let (task, stop) = (Arc::clone(&task_fixture.task), CancellationToken::new());
    task_fixture.fixture.runtime().block_on(async {
        task.apply_wake_causes(&[WakeCause::QuotaRead, WakeCause::StepFinished].into(), &stop).await;
        assert_eq!(task_fixture.quota_read_count.load(Ordering::SeqCst), 0);
        task.apply_wake_causes(&[WakeCause::RefreshAsked].into(), &stop).await;
        assert_eq!(task_fixture.quota_read_count.load(Ordering::SeqCst), 1);
    });
}

/// A change the cloud refused as not allowed (`403`) is kept back through every wake but a
/// refresh: the refresh forgets the refusal, and the next plan sends the change again.
#[test]
fn a_refresh_forgets_what_was_not_allowed_and_another_wake_keeps_it() {
    use k1drive_tree::{FactStanding, Refusal, RefusedVersion};
    let task_fixture = TaskFixture::new();
    let (fixture, task, stop) = (&task_fixture.fixture, Arc::clone(&task_fixture.task), CancellationToken::new());
    let file = fixture.make_own_file("view-only.txt", b"mine");
    let (id, stamp, local) = (file.local_item_id, file.unsent_since, file.local.clone().expect("shown"));
    fixture.write_rows(move |store| {
        let refusal = Refusal { reason: Reason::Forbidden, version: RefusedVersion::Shown(local) };
        assert_eq!(store.step_memory().remember_refusal(id, stamp, &refusal)?, FactStanding::StillSaid);
        Ok(())
    });
    let other_causes = [
        WakeCause::LocalVersionWritten,
        WakeCause::ListingPageWritten,
        WakeCause::ListingEnded,
        WakeCause::StepFinished,
        WakeCause::UserAnswered,
        WakeCause::QuotaRead,
        WakeCause::SendingHoldChanged,
        WakeCause::RequestRecordSettled,
        WakeCause::NextCleaningTryChanged,
        WakeCause::PinnedFileLanded,
    ];
    fixture.runtime().block_on(async {
        // What the next plan has of the file: whether its step is planned, and what it waits for.
        let plan_file = async || {
            let round = task.make_plan(task.gather_daemon_facts()).await.expect("the store is read");
            let wait = round.plan.waits.iter().find(|wait| wait.item == id).map(|wait| wait.reason.clone());
            (round.plan.steps.iter().any(|step| step.local_item_id() == id), wait)
        };
        assert_eq!(plan_file().await, (false, Some(WaitReason::User(Reason::Forbidden))), "the refusal is remembered");

        task.apply_wake_causes(&other_causes.into(), &stop).await;
        assert_eq!(plan_file().await, (false, Some(WaitReason::User(Reason::Forbidden))), "no other cause forgets it");

        task.apply_wake_causes(&[WakeCause::RefreshAsked].into(), &stop).await;
        assert_eq!(plan_file().await, (true, None), "the change is sent again");
    });
}

/// The download of a pinned file of `size` bytes, of the item `number`.
fn download_step(number: i64, size: u64) -> SyncStep {
    use k1drive_tree::{ContentPresence, ContentVersion, DriveId, ItemPlace, ItemVersion, ItemVersions, CloudItemId, CloudItemReference};
    let place = ItemPlace { parent_local_item_id: LocalItemId::new(1), name: format!("file{number}").into() };
    let content = ContentVersion::Hashed { size, mtime: 0, mtime_nsec: 0, hash: Some("h".into()), content_tag: None };
    let version = ItemVersion { place: Some(place.clone()), content: Some(content.clone()) };
    SyncStep::Folder(FolderStep::DownloadContent {
        item: ItemVersions {
            local_item_id: LocalItemId::new(number),
            cloud_item: Some(CloudItemReference { drive_id: DriveId::new("d1").unwrap(), item_id: CloudItemId::new(format!("I{number}")) }),
            local: Some(version.clone()),
            cloud: Some(version),
            cloud_item_tag: Some("e1".into()),
            synced_place: Some(place),
            synced_content: Some(content),
            content_presence: ContentPresence::NotOnDisk,
            unsent_since: None,
        },
    })
}

/// 12 GiB free and 10 kept: of the downloads of a plan the ones that fit in the two
/// beyond are left to start, the others are held and said as a trouble of the folder;
/// a download that runs takes its size of the two; with space again nothing is held
/// and nothing said.
#[test]
fn a_download_that_would_not_leave_the_free_space_kept_is_held_and_said() {
    const GB: u64 = 1 << 30;
    let task_fixture = TaskFixture::new();
    let task = &task_fixture.task;
    let planned = || vec![download_step(5, GB), download_step(6, 5 * GB), download_step(7, GB)];
    let ids = |steps: &[SyncStep]| steps.iter().map(SyncStep::local_item_id).collect::<Vec<_>>();
    let id = LocalItemId::new;

    let (to_start, held) = task.hold_downloads_for_space(planned(), &[]);
    assert_eq!((ids(&to_start), ids(&held)), (vec![id(5), id(6), id(7)], vec![]), "plenty is free");
    assert_eq!(task_fixture.state.get().transfers.disk_space_shortage, None);

    *task_fixture.free_space.lock().unwrap() = Some(12 * GB);
    let (to_start, held) = task.hold_downloads_for_space(planned(), &[]);
    assert_eq!((ids(&to_start), ids(&held)), (vec![id(5), id(7)], vec![id(6)]));
    let snapshot = task_fixture.state.get();
    assert_eq!(snapshot.transfers.disk_space_shortage, Some(DiskSpaceShortage { count: 1, bytes: 5 * GB, free_space: 12 * GB, reserve: 10 * GB }));
    let (trouble, _) = crate::status::snapshot::running_trouble(&snapshot).expect("a trouble of the folder");
    assert_eq!(trouble, "1 file kept on this device waits for disk space: 5.0 GiB to download, 12.0 GiB free, 10 GiB stay free");

    let running = [TaskFixture::running_step(LocalItemId::new(5), StepClass::Download, 0, GB)];
    let (to_start, held) = task.hold_downloads_for_space(planned(), &running);
    assert_eq!((ids(&to_start), ids(&held)), (vec![id(5), id(7)], vec![id(6)]), "the one that runs is not asked, and the last still fits beside it");
    let running = [TaskFixture::running_step(LocalItemId::new(9), StepClass::Download, 0, 2 * GB)];
    let (_, held) = task.hold_downloads_for_space(planned(), &running);
    assert_eq!(ids(&held), vec![id(5), id(6), id(7)], "a download that runs takes the two");

    *task_fixture.free_space.lock().unwrap() = Some(40 * GB);
    let (_, held) = task.hold_downloads_for_space(planned(), &[]);
    assert_eq!(ids(&held), Vec::new());
    assert_eq!(task_fixture.state.get().transfers.disk_space_shortage, None);
}

/// Moves `file_count` files through `pool` as the plan's task has its downloads run: as
/// many at once as `decide_step_limits` allows for the pool's size at the time, each
/// waiting for its slot, taking its time (each file another, by the runtime's clock, as
/// files of many sizes do), succeeding and letting the slot go.
async fn download_files(pool: &Arc<TransferPool>, file_count: usize) {
    let mut left = file_count;
    let mut running = tokio::task::JoinSet::new();
    while left > 0 || !running.is_empty() {
        while left > 0 && running.len() < step_choice::decide_step_limits(pool.size()).download {
            left -= 1;
            let pool = Arc::clone(pool);
            running.spawn(async move {
                let mut slot = pool.acquire(k1drive_cloud::transfer_pool::Class::Download).await;
                tokio::time::sleep(Duration::from_millis(50 + (left as u64 * 37) % 100)).await;
                slot.succeeded();
            });
        }
        // A round of the plan: every download that ended is taken off before the next
        // ones are started.
        running.join_next().await;
        while running.try_join_next().is_some() {}
    }
}

/// With more files to download than the pool has slots, and no throttle, the pool grows
/// to its ceiling: the steps started beyond the slots wait at the pool, which is how it
/// learns of them. With no more files than slots it stays as it started.
#[tokio::test(start_paused = true)]
async fn the_pool_reaches_its_ceiling_while_there_is_work_beyond_its_slots_and_not_without() {
    use k1drive_cloud::transfer_pool::{DEFAULT_CEILING, START};
    let pool = TransferPool::new(DEFAULT_CEILING);
    download_files(&pool, 1329).await;
    assert_eq!(pool.size(), DEFAULT_CEILING);

    let pool = TransferPool::new(DEFAULT_CEILING);
    for _ in 0..10 {
        download_files(&pool, START).await;
    }
    assert_eq!(pool.size(), START, "nothing ever waited for a slot");
}

/// An item the plan answers more than once has the last answer: a fault over an
/// exclusion, an exclusion over a wait, a wait over a step; one with a step alone has its
/// step's class.
#[test]
fn an_item_the_plan_answers_more_than_once_has_its_fault_then_its_exclusion_then_its_wait() {
    let fixture = ItemFixture::new();
    let [stepped, waited, excluded, faulted] = ["a", "b", "c", "d"].map(|name| fixture.make_own_file(name, b"x").local_item_id);
    let step = |item| SyncStep::Cloud(k1drive_tree::CloudStep::SendContent { item: fixture.versions_of(item) });
    let wait = |item| k1drive_tree::ItemWait { item, reason: WaitReason::RunningStep };
    let exclusion = |item| k1drive_tree::ItemExclusion { item, reason: k1drive_tree::ExclusionReason::NameIgnored };
    let fault = k1drive_tree::PlanFault::RowAgainstRules(faulted);
    let plan = SyncPlan {
        steps: vec![step(stepped), step(waited), step(excluded), step(faulted)],
        waits: vec![wait(waited), wait(excluded), wait(faulted)],
        exclusions: vec![exclusion(excluded), exclusion(faulted)],
        faults: vec![fault.clone()],
    };
    let answers = BTreeMap::from([
        (stepped, ItemAnswer::Planned(StepClass::Content)),
        (waited, ItemAnswer::Waiting(WaitReason::RunningStep)),
        (excluded, ItemAnswer::Excluded(k1drive_tree::ExclusionReason::NameIgnored)),
        (faulted, ItemAnswer::Fault(fault)),
    ]);
    assert_eq!(describe_plan_answers(&plan), answers);
}

/// A round that makes a plan first gives up the downloads of the files no pin holds any
/// more; the download of a pinned file goes on.
#[test]
fn the_download_of_a_file_no_pin_holds_is_given_up_and_that_of_a_pinned_one_goes_on() {
    let task_fixture = TaskFixture::new();
    let (fixture, task) = (&task_fixture.fixture, &task_fixture.task);
    let directory = fixture.show_cloud_directory("kept");
    let pinned = fixture.show_cloud_file("kept/a.txt", b"theirs").local_item_id;
    let unpinned = fixture.show_cloud_file("b.txt", b"theirs too").local_item_id;
    let cloud_item = directory.cloud_item.clone().expect("bound");
    fixture.write_rows(move |store| store.set_pin(&cloud_item, true));
    for item in [pinned, unpinned] {
        assert!(fixture.running_steps.begin(TaskFixture::running_step(item, StepClass::Download, 0, 6)));
    }
    let withdrawal = |item| *fixture.running_steps.watch_withdrawal(item).expect("its step runs").borrow();
    fixture.runtime().block_on(task.give_up_unpinned_downloads());
    assert_eq!((withdrawal(unpinned), withdrawal(pinned)), (Some(WithdrawalCause::PinTakenOff), None));
}
