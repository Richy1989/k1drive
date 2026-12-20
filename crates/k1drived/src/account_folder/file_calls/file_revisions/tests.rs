use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use k1drive_onedrive::drive::DriveClient;
use k1drive_oauth::token::StaticToken;
use serde_json::json;
use wiremock::matchers::{body_bytes, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;
use crate::account::state::WritesRefusal;
use crate::account_folder::folder_lifecycle::staged_folder::{end_published_folder, end_running_sync, make_kept_parts, make_service_with_drive, publish_running_view, stage_running_sync, START};
use crate::account_folder::testing::{make_file_calls, FolderFixture};
use crate::mount::item_fixture::ItemFixture;
use crate::sync_parts::running_steps::StepClass;
use crate::sync_parts::sending_holds::SendingHolds;

const NOW: i64 = 1_700_000_000;

/// A file the two sides agree on, closed, in a folder that takes changes, with nothing
/// holding the sending.
fn agreed() -> RestoreCase {
    RestoreCase { access_mode: AccessMode::ReadWrite, is_in_unwritable_share: false, sending_hold: None, sync_state: FileSyncState::Synced, is_open_for_writing: false, now: NOW }
}

#[test]
fn nothing_holds_a_restore_of_a_file_the_two_sides_agree_on_or_that_is_not_downloaded() {
    assert_eq!(decide_restore(&agreed()), Ok(()));
    assert_eq!(decide_restore(&RestoreCase { sync_state: FileSyncState::RemoteOnly, ..agreed() }), Ok(()));
}

#[test]
fn what_holds_all_sending_holds_a_restore_too() {
    let held = |hold| decide_restore(&RestoreCase { sending_hold: Some(hold), ..agreed() });
    assert_eq!(held(SendingHold::Stopping), Err(RestoreRefusal::Stopping));
    assert_eq!(held(SendingHold::SignedOut), Err(RestoreRefusal::SignedOut));
    assert_eq!(held(SendingHold::WritesNotAllowed { reason: WritesRefusal::ConfigUnreadable }), Err(RestoreRefusal::ReadOnly));
    assert_eq!(held(SendingHold::FolderReadOnly), Err(RestoreRefusal::ReadOnly));
    assert_eq!(held(SendingHold::Paused { until: None }), Err(RestoreRefusal::Paused));
    assert_eq!(held(SendingHold::Throttled { until: NOW + 30 }), Err(RestoreRefusal::Throttled { seconds_left: 30 }));
}

#[test]
fn a_restore_is_not_held_by_an_unanswering_microsoft_or_the_first_listing() {
    let held = |hold| decide_restore(&RestoreCase { sending_hold: Some(hold), ..agreed() });
    assert_eq!(held(SendingHold::Unreachable), Ok(()));
    assert_eq!(held(SendingHold::FirstListingNotEnded), Ok(()));
}

#[test]
fn a_read_only_folder_refuses_a_restore() {
    assert_eq!(decide_restore(&RestoreCase { access_mode: AccessMode::ReadOnly, ..agreed() }), Err(RestoreRefusal::ReadOnly));
}

#[test]
fn a_file_open_for_writing_refuses_a_restore() {
    assert_eq!(decide_restore(&RestoreCase { is_open_for_writing: true, ..agreed() }), Err(RestoreRefusal::OpenForWriting));
}

#[test]
fn a_file_in_a_folder_shared_to_view_only_refuses_a_restore() {
    assert_eq!(decide_restore(&RestoreCase { is_in_unwritable_share: true, ..agreed() }), Err(RestoreRefusal::SharedFolderReadOnly));
    let read_only_account = RestoreCase { access_mode: AccessMode::ReadOnly, is_in_unwritable_share: true, ..agreed() };
    assert_eq!(decide_restore(&read_only_account), Err(RestoreRefusal::ReadOnly), "the account's mode is said first");
}

#[test]
fn a_file_changed_here_refuses_a_restore() {
    assert_eq!(decide_restore(&RestoreCase { sync_state: FileSyncState::ModifiedHere, ..agreed() }), Err(RestoreRefusal::ModifiedHere));
    assert_eq!(decide_restore(&RestoreCase { sync_state: FileSyncState::LocalOnly, ..agreed() }), Err(RestoreRefusal::ModifiedHere));
}

fn client(server: &MockServer) -> DriveClient {
    DriveClient::new(url::Url::parse(&format!("{}/", server.uri())).unwrap(), Arc::new(StaticToken::new("T")), &k1drive_proxy::http_client::HttpClient::direct())
}

/// The calls over `fixture` with a sync that runs, as published, and the cloud at `drive`:
/// the folder takes changes when `read_write`. The count of the cycles the listing was asked
/// for.
fn stage(fixture: &ItemFixture, drive: DriveClient, read_write: bool) -> (FolderFixture<FileCalls>, Arc<AtomicUsize>) {
    let calls = make_file_calls(Some(drive));
    let kept = make_kept_parts(fixture);
    if read_write {
        kept.mount.switch_to_read_write().unwrap();
    }
    let cycles = publish_running_view(&calls.published_folder, fixture, kept);
    (calls, cycles)
}

async fn end(calls: &FolderFixture<FileCalls>) {
    end_published_folder(&calls.published_folder, ()).await;
}

fn item_route(fixture_item: &k1drive_tree::Item) -> String {
    format!("/me/drive/items/{}", fixture_item.cloud_item.as_ref().unwrap().item_id.as_str())
}

#[test]
fn a_file_only_in_cloud_lists_its_revisions_without_being_downloaded() {
    let fixture = ItemFixture::new();
    let file = fixture.show_cloud_file("notes.txt", b"cloud");
    let route = item_route(&file);
    fixture.runtime().block_on(async {
        let graph = MockServer::start().await;
        Mock::given(method("GET")).and(path(&route))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "x", "eTag": "current", "parentReference": {"driveId": "d1"}})))
            .expect(1).mount(&graph).await;
        Mock::given(method("GET")).and(path(format!("{route}/versions")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"value": [
                {"id": "2.0", "size": 5, "lastModifiedBy": {"user": {"displayName": "Ada"}}},
                {"id": "1.0"}
            ]})))
            .expect(1).mount(&graph).await;
        let (calls, _) = stage(&fixture, client(&graph), false);
        let (item_tag, revisions) = calls.part.list_revisions(&fixture.disk_path("notes.txt")).await.unwrap();
        assert_eq!(item_tag, "current");
        assert_eq!(revisions.iter().map(|revision| revision.id.as_str()).collect::<Vec<_>>(), ["2.0", "1.0"]);
        assert_eq!(revisions[0].modified_by.as_deref(), Some("Ada"));
        assert!(!fixture.disk_path("notes.txt").exists(), "nothing was downloaded");
        end(&calls).await;
    });
}

#[test]
fn a_folder_and_a_file_cloud_does_not_have_have_no_revisions() {
    let fixture = ItemFixture::new();
    fixture.show_cloud_directory("Photos");
    fixture.runtime().block_on(async {
        let graph = MockServer::start().await;
        let (calls, _) = stage(&fixture, client(&graph), true);
        let folder = calls.part.list_revisions(&fixture.disk_path("Photos")).await.unwrap_err();
        assert!(matches!(folder, SyncError::Unsupported { .. }), "{folder:?}");
        let unknown = calls.part.list_revisions(&fixture.disk_path("never-there.txt")).await.unwrap_err();
        assert!(matches!(unknown, SyncError::NotInCloud(_)), "{unknown:?}");
        assert!(graph.received_requests().await.unwrap().is_empty());
        end(&calls).await;
    });
}

#[test]
fn a_restore_is_refused_before_anything_is_sent_when_the_case_says_so() {
    let fixture = ItemFixture::new();
    fixture.show_cloud_file("notes.txt", b"cloud");
    let changed = fixture.show_cloud_file("draft.txt", b"cloud");
    fixture.land_copy(changed.local_item_id, b"cloud");
    fixture.change_file_here(changed.local_item_id, b"unsent");
    fixture.runtime().block_on(async {
        let graph = MockServer::start().await;
        let (calls, _) = stage(&fixture, client(&graph), true);
        fixture.sending_holds.set_folder_read_only(true);
        let read_only = calls.part.restore_revision(&fixture.disk_path("notes.txt"), "current", "1.0").await.unwrap_err();
        assert!(matches!(read_only, SyncError::RestoreRefused(RestoreRefusal::ReadOnly)), "{read_only:?}");
        fixture.sending_holds.set_folder_read_only(false);
        let draft = fixture.disk_path("draft.txt");
        let unsent = calls.part.restore_revision(&draft, "current", "1.0").await.unwrap_err();
        assert!(matches!(unsent, SyncError::RestoreRefused(RestoreRefusal::ModifiedHere)), "{unsent:?}");
        assert!(graph.received_requests().await.unwrap().is_empty());
        assert_eq!(std::fs::read(&draft).unwrap(), b"unsent");
        end(&calls).await;
    });
}

#[test]
fn a_restore_of_a_file_changed_in_cloud_since_its_revisions_were_read_is_never_sent() {
    let fixture = ItemFixture::new();
    let file = fixture.show_cloud_file("notes.txt", b"cloud");
    let route = item_route(&file);
    fixture.runtime().block_on(async {
        let graph = MockServer::start().await;
        Mock::given(method("GET")).and(path(&route))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "x", "eTag": "newer", "parentReference": {"driveId": "d1"}})))
            .expect(1).mount(&graph).await;
        let (calls, cycles) = stage(&fixture, client(&graph), true);
        let refused = calls.part.restore_revision(&fixture.disk_path("notes.txt"), "current", "1.0").await.unwrap_err();
        assert!(matches!(refused, SyncError::ItemChanged(_)), "{refused:?}");
        assert_eq!(graph.received_requests().await.unwrap().len(), 1, "only the read");
        assert_eq!(cycles.load(Ordering::SeqCst), 0);
        end(&calls).await;
    });
}

#[test]
fn a_restore_is_sent_guarded_by_the_item_tag_read_and_asks_for_a_sync() {
    let fixture = ItemFixture::new();
    let file = fixture.show_cloud_file("notes.txt", b"cloud");
    let route = item_route(&file);
    fixture.runtime().block_on(async {
        let graph = MockServer::start().await;
        Mock::given(method("GET")).and(path(&route))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "x", "eTag": "current", "parentReference": {"driveId": "d1"}})))
            .expect(1).mount(&graph).await;
        let (calls, cycles) = stage(&fixture, client(&graph), true);
        // The request is counted while the cloud has it, for a switch to read-only to wait for;
        // the folder's mount (and its store with it) is not held meanwhile, for a take-down.
        let restore_requests = Arc::clone(&calls.part.restore_requests);
        let mount = Arc::clone(&calls.published_folder.borrow().parts.clone().unwrap().mount);
        let mount_holders = Arc::strong_count(&mount);
        let (requests, held_mount) = (Arc::clone(&restore_requests), Arc::clone(&mount));
        let seen = Arc::new(std::sync::Mutex::new(None));
        let seen_then = Arc::clone(&seen);
        Mock::given(method("POST")).and(path(format!("{route}/versions/1.0/restoreVersion"))).and(header("if-match", "current"))
            .and(body_bytes(Vec::new()))
            .respond_with(move |_: &wiremock::Request| {
                // Less the one this closure holds.
                *seen_then.lock().unwrap() = Some((requests.has_request_in_flight(), Arc::strong_count(&held_mount) - 1));
                ResponseTemplate::new(204)
            })
            .expect(1).mount(&graph).await;
        calls.part.restore_revision(&fixture.disk_path("notes.txt"), "current", "1.0").await.unwrap();
        assert_eq!(cycles.load(Ordering::SeqCst), 1);
        assert_eq!(*seen.lock().unwrap(), Some((true, mount_holders)), "counted while in flight, and the mount is not held");
        assert!(!restore_requests.has_request_in_flight(), "and no more once answered");
        end(&calls).await;
    });
}

#[test]
fn a_throttled_restore_holds_the_folders_sending_and_is_refused_by_name() {
    let fixture = ItemFixture::new();
    let file = fixture.show_cloud_file("notes.txt", b"cloud");
    let route = item_route(&file);
    fixture.runtime().block_on(async {
        let graph = MockServer::start().await;
        Mock::given(method("GET")).and(path(&route))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "x", "eTag": "current", "parentReference": {"driveId": "d1"}})))
            .expect(1).mount(&graph).await;
        Mock::given(method("POST")).and(path(format!("{route}/versions/1.0/restoreVersion")))
            .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "30")).expect(1).mount(&graph).await;
        let (calls, cycles) = stage(&fixture, client(&graph), true);
        let path = fixture.disk_path("notes.txt");
        let throttled = calls.part.restore_revision(&path, "current", "1.0").await.unwrap_err();
        assert!(matches!(throttled, SyncError::Throttled(_)), "{throttled:?}");
        assert_eq!(fixture.sending_holds.find(START), Some(SendingHold::Throttled { until: START + 30 }));
        // The next one waits too, and nothing is sent for it.
        let held = calls.part.restore_revision(&path, "current", "1.0").await.unwrap_err();
        assert!(matches!(held, SyncError::RestoreRefused(RestoreRefusal::Throttled { seconds_left: 30 })), "{held:?}");
        assert_eq!(graph.received_requests().await.unwrap().len(), 2);
        assert_eq!(cycles.load(Ordering::SeqCst), 0);
        end(&calls).await;
    });
}

/// A `429` holds the sending of the sync that runs when the cloud answers: one that replaced
/// the sync the restore began under, over the same registration of the folder, keeps the
/// wait, and the replaced one is not told.
#[test]
fn a_throttle_answered_after_the_sync_was_replaced_holds_the_sync_that_runs_then() {
    let fixture = ItemFixture::new();
    let file = fixture.show_cloud_file("notes.txt", b"cloud");
    let route = item_route(&file);
    fixture.runtime().block_on(async {
        let graph = MockServer::start().await;
        Mock::given(method("GET")).and(path(&route))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "x", "eTag": "current", "parentReference": {"driveId": "d1"}})))
            .expect(1).mount(&graph).await;
        let (calls, _) = stage(&fixture, client(&graph), true);
        let replacing = Arc::new(SendingHolds::new(Arc::new(crate::sync_parts::sync_plan_wake::SyncPlanWake::new())));
        let (replaced, holds) = (calls.published_folder.clone(), Arc::clone(&replacing));
        Mock::given(method("POST")).and(path(format!("{route}/versions/1.0/restoreVersion")))
            .respond_with(move |_: &wiremock::Request| {
                // The sync is replaced while the restore waits for its answer.
                replaced.send_modify(|published| published.sending_holds = Some(Arc::clone(&holds)));
                ResponseTemplate::new(429).insert_header("retry-after", "30")
            })
            .expect(1).mount(&graph).await;
        let throttled = calls.part.restore_revision(&fixture.disk_path("notes.txt"), "current", "1.0").await.unwrap_err();
        assert!(matches!(throttled, SyncError::Throttled(_)), "{throttled:?}");
        assert_eq!(replacing.find(START), Some(SendingHold::Throttled { until: START + 30 }));
        assert!(!matches!(fixture.sending_holds.find(START), Some(SendingHold::Throttled { .. })), "the replaced sync is not told");
        end(&calls).await;
    });
}

/// The mount made again while the restore waited for the cloud is the same registration of
/// the folder: the sync that runs on it then is asked for the cycle that brings the restored
/// content, and the one the restore began under is not.
#[test]
fn an_answer_after_the_mount_was_made_again_asks_the_sync_that_runs_then_for_a_cycle() {
    let fixture = ItemFixture::new();
    let file = fixture.show_cloud_file("notes.txt", b"cloud");
    let route = item_route(&file);
    fixture.runtime().block_on(async {
        let graph = MockServer::start().await;
        Mock::given(method("GET")).and(path(&route))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "x", "eTag": "current", "parentReference": {"driveId": "d1"}})))
            .expect(1).mount(&graph).await;
        let (calls, cycles) = stage(&fixture, client(&graph), true);
        let (poll, remounted_cycles) = fixture.poll_handle();
        let remade = std::sync::Mutex::new(Some((poll, make_kept_parts(&fixture))));
        let remounted = calls.published_folder.clone();
        Mock::given(method("POST")).and(path(format!("{route}/versions/1.0/restoreVersion")))
            .respond_with(move |_: &wiremock::Request| {
                // Taken down and mounted again, the folder recorded as it was: parts and a sync of its own.
                if let Some((poll, parts)) = remade.lock().unwrap().take() {
                    remounted.send_modify(|published| {
                        published.poll = Some(poll);
                        published.parts = Some(parts);
                    });
                }
                ResponseTemplate::new(204)
            })
            .expect(1).mount(&graph).await;
        calls.part.restore_revision(&fixture.disk_path("notes.txt"), "current", "1.0").await.unwrap();
        assert_eq!(remounted_cycles.load(Ordering::SeqCst), 1, "the sync that runs now");
        assert_eq!(cycles.load(Ordering::SeqCst), 0, "not the one the restore began under");
        end(&calls).await;
    });
}

/// A folder registered while the restore waited for the cloud is another folder: its sync
/// is neither held by the restore's `429` nor asked for anything by its answer.
#[test]
fn an_answer_after_another_folder_was_registered_tells_it_nothing() {
    let fixture = ItemFixture::new();
    let file = fixture.show_cloud_file("notes.txt", b"cloud");
    let route = item_route(&file);
    fixture.runtime().block_on(async {
        let graph = MockServer::start().await;
        Mock::given(method("GET")).and(path(&route))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "x", "eTag": "current", "parentReference": {"driveId": "d1"}})))
            .expect(1).mount(&graph).await;
        let (calls, _) = stage(&fixture, client(&graph), true);
        let other_holds = Arc::new(SendingHolds::new(Arc::new(crate::sync_parts::sync_plan_wake::SyncPlanWake::new())));
        let (registered, holds) = (calls.published_folder.clone(), Arc::clone(&other_holds));
        Mock::given(method("POST")).and(path(format!("{route}/versions/1.0/restoreVersion")))
            .respond_with(move |_: &wiremock::Request| {
                // The folder is forgotten and another registered, at another place.
                registered.send_modify(|published| {
                    published.record = Some(crate::account_folder::folder_lifecycle::staged_folder::make_record(std::path::Path::new("/elsewhere"), None));
                    published.sending_holds = Some(Arc::clone(&holds));
                });
                ResponseTemplate::new(429).insert_header("retry-after", "30")
            })
            .expect(1).mount(&graph).await;
        let throttled = calls.part.restore_revision(&fixture.disk_path("notes.txt"), "current", "1.0").await.unwrap_err();
        assert!(matches!(throttled, SyncError::Throttled(_)), "{throttled:?}");
        assert!(!matches!(other_holds.find(START), Some(SendingHold::Throttled { .. })), "the other folder is not held");
        assert!(!matches!(fixture.sending_holds.find(START), Some(SendingHold::Throttled { .. })), "nor the forgotten one");
        end(&calls).await;
    });
}

/// The whole way, over the fake OneDrive: the restore is an edit in the cloud, which the
/// next sync brings to the folder as any other.
#[test]
fn a_restored_revision_reaches_the_folder_through_the_next_sync() {
    let fixture = ItemFixture::new();
    let file = fixture.show_cloud_file("notes.txt", b"before");
    let local_id = file.local_item_id;
    fixture.land_copy(local_id, b"before");
    let item_id = file.cloud_item.unwrap().item_id.as_str().to_owned();
    fixture.runtime().block_on(async {
        let graph = fixture.start_fake_onedrive().await;
        let item_tag = graph.with(|cloud| cloud.item(&item_id).unwrap().item_tag.clone());
        let cloud = Arc::clone(&graph.cloud);
        let restored = item_id.clone();
        Mock::given(method("POST")).and(path(format!("/me/drive/items/{item_id}/versions/1.0/restoreVersion"))).and(header("if-match", item_tag.as_str()))
            .respond_with(move |_: &wiremock::Request| {
                cloud.lock().unwrap().edit(&restored, b"restored content");
                ResponseTemplate::new(204)
            })
            .expect(1).mount(&graph.server).await;
        let (service, _clock) = make_service_with_drive(&fixture, graph.client());
        stage_running_sync(service.folder_lifecycle(), &fixture, graph.client()).await;
        let parts = service.folder_lifecycle().published_folder().parts.unwrap();
        let holds = service.folder_lifecycle().published_folder().sending_holds.unwrap();
        crate::sync_tasks::tests::wait_until("the folder takes changes and sends them", || {
            parts.mount.access_mode_switch().is_read_write() && !holds.is_held(StepClass::Content, START)
        })
        .await;
        let file_path = fixture.disk_path("notes.txt");
        assert_eq!(std::fs::read(&file_path).unwrap(), b"before");
        service.file_calls().restore_revision(&file_path, &item_tag, "1.0").await.unwrap();

        let new_item_tag = graph.with(|cloud| cloud.item(&item_id).unwrap().item_tag.clone());
        crate::sync_tasks::tests::wait_until("the folder has the restored version and lets go of the old copy", || {
            fixture.find_item(local_id).is_some_and(|item| {
                item.cloud_item_tag.as_ref().map(|tag| tag.as_str()) == Some(new_item_tag.as_str()) && item.file_sync_state() == Some(FileSyncState::RemoteOnly)
            })
        })
        .await;
        assert!(!file_path.exists());
        end_running_sync(service.folder_lifecycle()).await;
    });
}
