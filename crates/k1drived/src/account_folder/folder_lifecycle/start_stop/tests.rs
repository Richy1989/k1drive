use crate::cloud_service::ForService;
use crate::cloud_service::CloudService;
use std::path::Path;


use super::*;
use crate::account_folder::folder_lifecycle::staged_folder::{make_folder_lifecycle, read_sync, stage_folder, START, the_cause};
use crate::account_folder::testing::read_last_error;
use crate::account_folder::SyncError;

const FOLDER: &str = "/home/u/OneDrive";

fn taken_down(attempt: u32, next_try_at: Option<i64>) -> Sync {
    Sync::Stopped(Why::TakenDown { cause: the_cause(), attempt, next_try_at })
}

fn refusals() -> [StartRefusal; 3] {
    [StartRefusal::Store("the store".into()), StartRefusal::DriveNotKnown, StartRefusal::Mount("the mount".into())]
}

#[test]
fn a_refused_try_after_a_take_down_keeps_the_cause_and_counts_the_try() {
    // The owner's own try: one more than the starts tried before. The next is due after the pause of the new count.
    for (tried_before, wait) in [(0, 5 * 60), (1, 30 * 60), (2, 3600), (7, 3600)] {
        for refusal in refusals() {
            let own_try = TakeDownTry { attempt: tried_before + 1, started_at: START };
            let why = decide_refused_sync(&taken_down(tried_before, Some(START)), Some(own_try), &refusal, Path::new(FOLDER), START + 2);
            assert_eq!(why, Why::TakenDown { cause: the_cause(), attempt: tried_before + 1, next_try_at: Some(START + 2 + wait) }, "{refusal:?}");
        }
    }
}

#[test]
fn a_refused_refresh_of_a_taken_down_folder_leaves_its_count_and_its_next_try() {
    for next_try_at in [Some(START + 40), None] {
        for refusal in refusals() {
            // The user's try carries the count as it was; a start that is no try at all changes nothing either.
            for user_try in [Some(TakeDownTry { attempt: 2, started_at: START + 10 }), None] {
                let why = decide_refused_sync(&taken_down(2, next_try_at), user_try, &refusal, Path::new(FOLDER), START + 10);
                assert_eq!(why, Why::TakenDown { cause: the_cause(), attempt: 2, next_try_at }, "{refusal:?}");
            }
        }
    }
}

#[test]
fn a_start_refused_for_no_drive_waits_for_the_account() {
    for before in [Sync::Stopped(Why::NotStarted), Sync::Stopped(Why::Interrupted), Sync::Stopped(Why::CannotStart(the_cause())), Sync::Stopped(Why::DriveNotKnown(the_cause()))] {
        let why = decide_refused_sync(&before, None, &StartRefusal::DriveNotKnown, Path::new(FOLDER), START);
        assert!(matches!(&why, Why::DriveNotKnown(said) if said.said(CloudService::OneDrive).to_string().contains(FOLDER)), "{why:?}");
    }
}

#[test]
fn any_other_refusal_of_a_folder_that_was_not_taken_down_is_said_with_its_cause() {
    let path = || std::path::PathBuf::from(FOLDER);
    let cases = [
        (StartRefusal::Store("the store is locked".into()), FolderTrouble::StoreFailed { path: path(), detail: "the store is locked".into() }),
        (StartRefusal::Mount("no fuse".into()), FolderTrouble::MountFailed { path: path(), detail: "no fuse".into() }),
    ];
    for (refusal, trouble) in cases {
        let why = decide_refused_sync(&Sync::Stopped(Why::NotStarted), None, &refusal, Path::new(FOLDER), START);
        assert_eq!(why, Why::CannotStart(trouble), "{refusal:?}");
    }
}

/// `Refresh()` of a folder a fault took down tries at once; refused, the folder is taken
/// down still, with the cause, the count and the time of its next try as they were, and the
/// refusal says the cause.
#[tokio::test]
async fn a_refresh_of_a_taken_down_folder_that_is_refused_leaves_it_as_it_was() {
    let lifecycle = make_folder_lifecycle();
    let folder = tempfile::tempdir().unwrap();
    stage_folder(&lifecycle.part, folder.path(), taken_down(2, Some(START + 1800)), None).await;
    let refused = lifecycle.part.refresh().await.unwrap_err();
    assert!(matches!(&refused, SyncError::NotUp(why) if why.contains("the cause")), "{refused:?}");
    let (sync, take_down_try) = read_sync(&lifecycle.part, |folder| {
        let up = folder.up().expect("the folder is up");
        (matches!(&up.sync, Sync::Stopped(Why::TakenDown { cause, attempt: 2, next_try_at: Some(due) }) if *cause == the_cause() && *due == START + 1800), up.take_down_try)
    })
    .await;
    assert!(sync, "the count and the next try are as they were");
    assert_eq!(take_down_try, None, "the user's try is over");
    assert_eq!(read_last_error(&lifecycle.state), the_cause().said(CloudService::OneDrive).to_string(), "the trouble shown is the take-down's cause");
}

/// A start that is refused says why as the folder's blocking trouble, and `Refresh()`
/// answers it.
#[tokio::test]
async fn a_refused_start_is_the_folders_trouble_and_the_refusal_of_a_refresh() {
    let lifecycle = make_folder_lifecycle();
    let folder = tempfile::tempdir().unwrap();
    stage_folder(&lifecycle.part, folder.path(), Sync::Stopped(Why::NotStarted), None).await;
    let refused = lifecycle.part.refresh().await.unwrap_err();
    assert!(matches!(&refused, SyncError::NotUp(why) if why.contains("no drive is configured")), "{refused:?}");
    assert!(read_last_error(&lifecycle.state).contains("no drive is configured"), "{}", read_last_error(&lifecycle.state));
    assert!(read_sync(&lifecycle.part, |folder| matches!(folder.up().map(|up| &up.sync), Some(Sync::Stopped(Why::CannotStart(_))))).await);
}

#[tokio::test]
async fn a_refresh_with_no_folder_is_refused() {
    let lifecycle = make_folder_lifecycle();
    assert!(matches!(lifecycle.part.refresh().await, Err(SyncError::NoRoot)));
}

/// A `Refresh()` that waits for the folder's lock keeps no clone of the store meanwhile: a
/// take-down holding the lock waits for every clone of the store to go before it closes it,
/// and would wait out its bound for the refresh's.
#[test]
fn a_refresh_waiting_for_the_folders_lock_keeps_no_clone_of_the_store() {
    let fixture = crate::mount::item_fixture::ItemFixture::new();
    fixture.runtime().block_on(async {
        let lifecycle = make_folder_lifecycle();
        let kept = crate::account_folder::folder_lifecycle::staged_folder::make_kept_parts(&fixture);
        stage_folder(&lifecycle.part, &fixture.folder(), Sync::Stopped(Why::NotStarted), Some(kept)).await;
        let handles = fixture.store.count_handles();

        let door = lifecycle.part.folder.write().await;
        let mut refresh = std::pin::pin!(lifecycle.part.refresh());
        assert!(futures_util::poll!(&mut refresh).is_pending(), "the refresh waits for the lock");
        assert_eq!(fixture.store.count_handles(), handles, "and keeps no clone of the store while it waits");
        drop(door);
        assert!(matches!(refresh.await, Err(SyncError::NotUp(_))), "with no drive, no sync starts");

        // The scene's end: the published folder and the folder let go of the parts, which are
        // dropped where a thread may be joined.
        let kept = lifecycle.part.folder.write().await.record_mut().and_then(|record| record.kept.parts.take());
        lifecycle.part.published_folder.send_replace(crate::account_folder::folder_lifecycle::folder::PublishedFolder::default());
        tokio::task::spawn_blocking(move || drop(kept)).await.unwrap();
    });
}
