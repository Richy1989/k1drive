use std::sync::Arc;

use konedrive_cloud::{Quota as CloudQuota, QuotaState};

use super::*;
use crate::account::state::WritesRefusal;
use crate::account::AccountFolder;
use crate::account_folder::staged_folder::{make_kept_parts, make_service, publish_running_view, read_sync, stage_folder};
use crate::account_folder::testing::parts;
use crate::mount::item_fixture::ItemFixture;
use crate::sync_parts::running_steps::RunningStep;

/// What of the account holds the folder's sending: signed out for any state but signed in,
/// and why it may not write by the account's own rule, with `config.toml` as the folder reads
/// it and the grant and drive of the account's state. A hand edit since the account last
/// looked counts, and a file that cannot be read fails closed.
#[test]
fn what_of_the_account_holds_the_sending_is_its_sign_in_and_the_accounts_rule() {
    // A read-write account of drive d1 that may write, as its state says.
    let state = |sign_in: SignInState| AccountSnapshot {
        state: sign_in,
        granted_scopes: "Files.ReadWrite User.Read offline_access".into(),
        live_drive: "d1".into(),
        ..AccountSnapshot::default()
    };
    let standing = |mode: Mode, drive: Option<&str>| WriteStanding { mode, recorded_drive: drive.and_then(crate::config::DriveId::new), service: crate::cloud_service::CloudService::OneDrive };
    let (read_write, no_drive, other_drive, read_only) =
        (standing(Mode::ReadWrite, Some("d1")), standing(Mode::ReadWrite, None), standing(Mode::ReadWrite, Some("d2")), standing(Mode::ReadOnly, None));
    let not_seen_without_writes = AccountSnapshot { granted_scopes: "Files.Read User.Read offline_access".into(), live_drive: String::new(), ..state(SignInState::SignedIn) };
    // (the state, `config.toml` as the folder reads it, signed out, the refusal)
    let cases = [
        (state(SignInState::SignedIn), Some(&read_write), false, None),
        (state(SignInState::SignedOut), Some(&read_write), true, None),
        (state(SignInState::SigningIn), Some(&read_write), true, None),
        (state(SignInState::SignedIn), Some(&read_only), false, None),
        (state(SignInState::SignedIn), Some(&no_drive), false, Some(WritesRefusal::NoDriveRecorded)),
        (state(SignInState::SignedIn), Some(&other_drive), false, Some(WritesRefusal::DriveMismatch { live: "d1".into(), recorded: "d2".into() })),
        (state(SignInState::SignedIn), None, false, Some(WritesRefusal::ConfigUnreadable)),
        // The account's order: a grant that cannot write is said before a drive not seen yet.
        (not_seen_without_writes, Some(&read_write), false, Some(WritesRefusal::SignInToWrite)),
    ];
    for (snapshot, standing, is_signed_out, refusal) in cases {
        let holds = decide_account_holds(&snapshot, standing);
        assert_eq!(holds, AccountHolds { is_signed_out, writes_refusal: refusal }, "{:?} {:?} {:?} {standing:?}", snapshot.state, snapshot.granted_scopes, snapshot.live_drive);
    }
}

/// The account switches to read-only while the folder's sync does not run but its mount is
/// still served: the folder takes the mode, the kept mount takes no change from then on,
/// and what is unsent is counted and stays.
#[test]
fn a_folder_whose_sync_does_not_run_holds_what_is_unsent_by_switching_its_kept_mount() {
    let fixture = ItemFixture::new();
    fixture.make_own_file("a.txt", b"one");
    fixture.make_own_file("b.txt", b"two");
    fixture.runtime().block_on(async {
        let (service, _clock) = make_service();
        let kept = make_kept_parts(&fixture);
        let mount = Arc::clone(&kept.mount);
        mount.switch_to_read_write().expect("the mount takes changes");
        stage_folder(&service, &fixture.folder(), Sync::Stopped(Why::NotStarted), Some(kept)).await;
        service.hold_folder().await.set_wanted(Mode::ReadWrite);
        assert!(service.writable());

        let held = service.hold_unsent_changes().await;
        assert_eq!((held.unsent, held.is_request_in_flight), (2, false), "nothing is dropped, and no sync runs to send");
        assert_eq!(service.mode(), Mode::ReadOnly);
        assert!(!mount.access_mode_switch().is_read_write(), "the kept mount refuses new writes");
        assert!(!service.writable(), "and the bus says so");
        assert_eq!(service.count_unsent_to_send().await, 2);
        // What the last plan answered will not be sent by itself is left out, as in the count the plan reports.
        service.view().parts.expect("the kept parts").published_plan.publish_unsent_not_to_send_count(1);
        assert_eq!(service.count_unsent_to_send().await, 1);
        service.view().parts.expect("the kept parts").published_plan.publish_unsent_not_to_send_count(5);
        assert_eq!(service.count_unsent_to_send().await, 0, "never below nothing");
        end_scene(&service, mount).await;
    });
}

/// A restore's request sent before the folder's mount was taken down is still in flight:
/// the take-down took the parts the sync kept, not the service's count, so the switch to
/// read-only of the folder says so, and the account keeps its token until the cloud answered.
#[test]
fn a_folder_taken_down_under_a_restore_says_its_request_is_in_flight() {
    let fixture = ItemFixture::new();
    fixture.runtime().block_on(async {
        let (service, _clock) = make_service();
        let restore = service.restore_requests.begin();
        // As a take-down leaves it: the folder recorded, its sync stopped, no parts kept.
        stage_folder(&service, &fixture.folder(), Sync::Stopped(Why::NotStarted), None).await;
        service.hold_folder().await.set_wanted(Mode::ReadWrite);
        assert!(service.view().parts.is_none());

        assert!(service.hold_unsent_changes().await.is_request_in_flight, "the restore's request");
        assert!(service.has_request_in_flight(), "asked again, as the account does");
        drop(restore);
        assert!(!service.has_request_in_flight(), "after OneDrive answered");
        assert!(!service.hold_unsent_changes().await.is_request_in_flight);
    });
}

/// The folder follows the mode the ACCOUNT says when the folder's lock is held, not the one
/// its caller woke with: an older snapshot never turns a switch back.
#[test]
fn the_mode_followed_is_the_accounts_own_whatever_the_caller_woke_with() {
    let fixture = ItemFixture::new();
    fixture.runtime().block_on(async {
        let (service, _clock) = make_service();
        let kept = make_kept_parts(&fixture);
        let mount = Arc::clone(&kept.mount);
        stage_folder(&service, &fixture.folder(), Sync::Stopped(Why::NotStarted), Some(kept)).await;
        parts(&service).account.state().update(|s| s.mode = Mode::ReadWrite);

        // Woken with read-only, an older snapshot: the account says read-write by now.
        service.follow_mode(Mode::ReadOnly).await;
        assert_eq!(service.mode(), Mode::ReadWrite);
        assert!(mount.access_mode_switch().is_read_write(), "the kept mount takes changes");

        parts(&service).account.state().update(|s| s.mode = Mode::ReadOnly);
        service.follow_mode(Mode::ReadWrite).await;
        assert_eq!(service.mode(), Mode::ReadOnly);
        assert!(!mount.access_mode_switch().is_read_write());
        end_scene(&service, mount).await;
    });
}

/// A folder that is not up only takes the mode, which its next start applies.
#[tokio::test]
async fn a_folder_that_is_not_up_only_takes_the_mode() {
    let (service, _clock) = make_service();
    parts(&service).account.state().update(|s| s.mode = Mode::ReadWrite);
    service.follow_mode(Mode::ReadWrite).await;
    assert_eq!(service.mode(), Mode::ReadWrite);
    let held = service.hold_unsent_changes().await;
    assert_eq!((held.unsent, held.is_request_in_flight), (0, false));
    assert_eq!(service.mode(), Mode::ReadOnly);
    assert_eq!(service.count_unsent_to_send().await, 0);
    assert!(!service.has_request_in_flight());
}

/// Whether a request that changes the cloud is in flight is read from the running steps of
/// the view: a step that sends content or metadata is one, a download or a step towards the
/// folder is none; and from its restore requests: a restore's request is one. It takes no
/// lock of the folder: asked here while the folder is held.
#[test]
fn a_request_is_in_flight_while_a_step_towards_cloud_runs() {
    let fixture = ItemFixture::new();
    let file = fixture.show_cloud_file("a.txt", b"content");
    fixture.runtime().block_on(async {
        let (service, _clock) = make_service();
        let kept = make_kept_parts(&fixture);
        let mount = Arc::clone(&kept.mount);
        publish_running_view(&service, &fixture, kept);
        let _door = service.folder.write().await;
        let restore = service.restore_requests.begin();
        assert!(service.has_request_in_flight(), "a restore's request");
        drop(restore);
        assert!(!service.has_request_in_flight(), "after OneDrive answered the restore");
        let step = |class| RunningStep { id: 0, class, item: file.local_item_id, other_items: Vec::new(), destination: None, sent: 0, total: 7 };
        for (class, is_in_flight) in [(StepClass::Content, true), (StepClass::Metadata, true), (StepClass::Download, false), (StepClass::Folder, false), (StepClass::Row, false)] {
            assert!(fixture.running_steps.begin(step(class)));
            assert_eq!(service.has_request_in_flight(), is_in_flight, "{class:?}");
            fixture.running_steps.end(file.local_item_id);
            assert!(!service.has_request_in_flight(), "after {class:?} ended");
        }
        drop(_door);
        end_scene(&service, mount).await;
    });
}

/// `RefreshInfo` read the quota: it is applied to the running sync's space, and the plan's
/// task is woken for it.
#[test]
fn a_quota_the_account_read_is_applied_to_the_running_sync_and_wakes_the_plan() {
    let fixture = ItemFixture::new();
    fixture.runtime().block_on(async {
        let (service, _clock) = make_service();
        let kept = make_kept_parts(&fixture);
        let mount = Arc::clone(&kept.mount);
        publish_running_view(&service, &fixture, kept);
        assert!(!fixture.cloud_space.is_full());
        service.quota_read(&CloudQuota { total: 100, used: 100, remaining: Some(0), state: QuotaState::Exceeded });
        assert!(fixture.cloud_space.is_full(), "who reads the quota applies it");
        assert!(fixture.sync_plan_wake.wait().await.contains(&WakeCause::QuotaRead));
        end_scene(&service, mount).await;
    });
}

/// The scene's end: the view and the folder let go of the mount, which is dropped where a
/// thread may be joined.
async fn end_scene(service: &SyncService, mount: Arc<crate::mount::ItemMount>) {
    let kept = service.folder.write().await.record_mut().and_then(|record| record.kept.parts.take());
    service.view.send_replace(crate::account_folder::folder::View::default());
    assert!(read_sync(service, |folder| folder.parts().is_none()).await);
    tokio::task::spawn_blocking(move || drop((kept, mount))).await.unwrap();
}
