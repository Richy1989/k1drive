use std::path::Path;
use std::sync::Arc;

use super::*;
use crate::account_folder::folder::{Sync, View, Why};
use crate::account_folder::staged_folder::{end_running_sync, make_kept_parts, make_service, make_service_with_drive, stage_folder, stage_running_sync, the_cause, wait_for_download};
use crate::sync_tasks::tests::wait_until;
use crate::mount::DownloadKey;
use crate::mount::item_fixture::ItemFixture;

/// The scene's end: the view and the folder let go of the mount, which is dropped where a
/// thread may be joined.
async fn end_scene(service: &SyncService, mount: Arc<ItemMount>) {
    let kept = service.folder.write().await.record_mut().and_then(|record| record.kept.parts.take());
    service.view.send_replace(View::default());
    tokio::task::spawn_blocking(move || drop((kept, mount))).await.unwrap();
}

/// Pins through the folder's mount, kept by a sync that does not run: a path is counted
/// when a mark changed for it, `PinnedCount` follows, and a path a directory above pins is
/// left as it is by `Pin` and excepted by `Unpin`, the directory staying pinned.
#[test]
fn a_pin_is_put_on_once_counted_and_a_path_pinned_from_above_is_excepted_by_unpin() {
    let fixture = ItemFixture::new();
    fixture.show_onedrive_directory("docs");
    fixture.show_onedrive_file("docs/a.txt", b"content");
    fixture.show_onedrive_file("docs/c.txt", b"content");
    fixture.show_onedrive_file("b.txt", b"other");
    let (docs, a, c, b) = (fixture.disk_path("docs"), fixture.disk_path("docs/a.txt"), fixture.disk_path("docs/c.txt"), fixture.disk_path("b.txt"));
    fixture.runtime().block_on(async {
        let (service, _clock) = make_service();
        let kept = make_kept_parts(&fixture);
        let mount = Arc::clone(&kept.mount);
        stage_folder(&service, &fixture.folder(), Sync::Stopped(Why::NotStarted), Some(kept)).await;
        let is_pinned = |path: &Path| {
            let (mount, path) = (Arc::clone(&mount), path.to_owned());
            async move { mount.files_interface().find_path_status(&path).await.unwrap().is_pinned }
        };

        assert_eq!(service.pin(&[docs.clone(), b.clone()]).await.unwrap(), 2);
        assert_eq!(service.state().get().local.pinned_count, 2);
        assert_eq!(service.state().get().local.pinned_bytes, 19, "a.txt and c.txt, 7 bytes each, and b.txt's 5");
        assert_eq!(service.pin(&[docs.clone()]).await.unwrap(), 0, "pinned already");
        assert_eq!(service.pin(&[a.clone()]).await.unwrap(), 0, "a directory above pins it: left as it is");
        assert_eq!(service.state().get().local.pinned_count, 2);

        // Unpinned under the pinned directory: an exception, and the directory stays pinned.
        assert_eq!(service.unpin(&[b.clone(), a.clone()]).await.unwrap(), 2);
        assert_eq!([is_pinned(&docs).await, is_pinned(&a).await, is_pinned(&c).await, is_pinned(&b).await], [true, false, true, false]);
        assert_eq!(service.state().get().local.pinned_count, 1, "the directory's pin; an exception is no pin");
        assert_eq!(service.unpin(&[a.clone()]).await.unwrap(), 0, "excepted already");

        // The directory unpinned: all of it is let go, and the exception is gone with the pin.
        assert_eq!(service.unpin(&[docs.clone()]).await.unwrap(), 1);
        assert_eq!(service.state().get().local.pinned_count, 0);
        assert_eq!(service.unpin(&[docs.clone()]).await.unwrap(), 0, "no pin was there");
        assert_eq!(service.pin(&[docs.clone()]).await.unwrap(), 1);
        assert!(is_pinned(&a).await, "pinned again, the directory is kept whole");
        assert_eq!(service.unpin(&[docs.clone()]).await.unwrap(), 1);

        // A path the folder does not show refuses the whole call before any pin is put on,
        // and the refusal names it.
        let outside = fixture.directory.path().join("elsewhere.txt");
        let named = outside.display().to_string();
        assert!(matches!(service.pin(&[b.clone(), outside.clone()]).await, Err(SyncError::OutsideRoot(path)) if path == named));
        assert!(matches!(service.unpin(&[b.clone(), outside]).await, Err(SyncError::OutsideRoot(path)) if path == named));
        assert!(matches!(service.pin(&[b.clone(), fixture.disk_path("no such name")]).await, Err(SyncError::NotManaged)));
        assert_eq!(service.state().get().local.pinned_count, 0);
        end_scene(&service, mount).await;
    });
}

/// The folder itself unpinned, which is what the window's Unpin All asks: every pin and
/// every exception in it comes off, and the files stay as they are.
#[test]
fn the_folder_unpinned_lets_every_pin_in_it_go() {
    let fixture = ItemFixture::new();
    fixture.show_onedrive_directory("docs");
    fixture.show_onedrive_file("docs/a.txt", b"content");
    fixture.show_onedrive_file("b.txt", b"other");
    let (docs, a, b) = (fixture.disk_path("docs"), fixture.disk_path("docs/a.txt"), fixture.disk_path("b.txt"));
    fixture.runtime().block_on(async {
        let (service, _clock) = make_service();
        let kept = make_kept_parts(&fixture);
        let mount = Arc::clone(&kept.mount);
        stage_folder(&service, &fixture.folder(), Sync::Stopped(Why::NotStarted), Some(kept)).await;
        let is_pinned = |path: &Path| {
            let (mount, path) = (Arc::clone(&mount), path.to_owned());
            async move { mount.files_interface().find_path_status(&path).await.unwrap().is_pinned }
        };
        assert_eq!(service.pin(&[docs.clone(), b.clone()]).await.unwrap(), 2);
        assert_eq!(service.unpin(&[a.clone()]).await.unwrap(), 1, "an exception under the pinned directory");

        assert_eq!(service.unpin(&[fixture.folder()]).await.unwrap(), 1);
        assert_eq!((service.state().get().local.pinned_count, service.state().get().local.pinned_bytes), (0, 0));
        assert_eq!([is_pinned(&docs).await, is_pinned(&a).await, is_pinned(&b).await], [false, false, false]);
        assert_eq!(service.pin(&[docs.clone()]).await.unwrap(), 1);
        assert!(is_pinned(&a).await, "the exception went with the rest");
        end_scene(&service, mount).await;
    });
}

#[tokio::test]
async fn a_pin_needs_a_folder_and_its_mount() {
    let (service, _clock) = make_service();
    assert!(matches!(service.pin(&["/f/a.txt".into()]).await, Err(SyncError::NoRoot)));
    let folder = tempfile::tempdir().unwrap();
    stage_folder(&service, folder.path(), Sync::Stopped(Why::CannotStart(the_cause())), None).await;
    let refused = service.pin(&[folder.path().join("a.txt")]).await.unwrap_err();
    assert!(matches!(&refused, SyncError::NotUp(why) if why.contains("the cause")), "{refused:?}");
}

/// An unpin while the plan downloads what the pins held: the download of the file the pin
/// alone asked for, waiting at the pool behind a program's, is given up and the file stays
/// not on disk; the one the program asked for too (`Files.Hydrate`, as a read or an open
/// for writing) goes on and lands for it.
#[test]
fn an_unpin_stops_the_pinned_download_and_a_download_a_program_asked_for_too_goes_on() {
    let fixture = ItemFixture::new();
    let alone = fixture.show_onedrive_file("alone.bin", b"downloaded for the pin alone");
    let asked = fixture.show_onedrive_file("asked.bin", b"downloaded for a program too");
    let onedrive_id = |row: &konedrive_tree::Item| row.onedrive_item.as_ref().expect("an item of OneDrive").item_id.as_str().to_owned();
    let source = fixture.fixture_content_source();
    let fetch_count = |row: &konedrive_tree::Item| source.list_fetches().iter().filter(|fetch| fetch.onedrive_item_id == onedrive_id(row)).count();
    for row in [&alone, &asked] {
        source.hold(&onedrive_id(row));
    }
    let (alone_path, asked_path) = (fixture.disk_path("alone.bin"), fixture.disk_path("asked.bin"));
    fixture.runtime().block_on(async {
        let graph = fixture.start_fake_onedrive().await;
        let (service, _clock) = make_service_with_drive(&fixture, graph.client());
        stage_running_sync(&service, &fixture, graph.client()).await;
        let mount = service.mount().expect("the folder is mounted");
        // A program asks for one of them first; the plan's download of it joins that one.
        let hydrate = {
            let (mount, path) = (Arc::clone(&mount), asked_path.clone());
            tokio::spawn(async move { mount.files_interface().download(&path).await })
        };
        // It holds its slot of the pool and fetches before anything is pinned.
        wait_until("the program's download fetches", || fetch_count(&asked) == 1).await;
        assert_eq!(service.pin(&[alone_path.clone(), asked_path.clone()]).await.unwrap(), 2);
        wait_until("both are downloaded for the pin", || [&alone, &asked].iter().all(|row| fixture.running_steps.has_running_step(row.local_item_id))).await;
        // While a program's download runs, no download of the plan takes a slot of the pool.
        wait_for_download(&service, &alone_path, true).await;
        let asked_key = DownloadKey { item: asked.local_item_id, content: asked.local.as_ref().and_then(|local| local.content.clone()).expect("a file the folder shows") };
        let download_states = mount.folder_step_parts().download_states;
        wait_until("the plan's asking joined the program's download", || download_states.count_waiters(&asked_key) == 2).await;

        assert_eq!(service.unpin(&[alone_path.clone(), asked_path.clone()]).await.unwrap(), 2);
        wait_until("the plan gave its downloads up", || [&alone, &asked].iter().all(|row| !fixture.running_steps.has_running_step(row.local_item_id))).await;
        wait_for_download(&service, &alone_path, false).await;
        assert!(mount.files_interface().find_path_status(&asked_path).await.unwrap().is_downloading, "a program asked for it too: it goes on");
        for row in [&alone, &asked] {
            source.let_go(&onedrive_id(row));
        }

        assert!(matches!(hydrate.await.expect("the program's call"), Ok(())), "the program has its file");
        assert_eq!(fixture.read_disk_file("asked.bin").as_deref(), Some(&b"downloaded for a program too"[..]));
        // An aborted download is dropped by the runtime in its own time: given that time, nothing of it lands.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(fixture.read_disk_file("alone.bin"), None);
        assert_eq!(fixture.find_item(alone.local_item_id).unwrap().content_presence, konedrive_tree::ContentPresence::NotOnDisk);
        assert_eq!(fetch_count(&alone), 0, "it waited at the pool, and nothing asks for it any more");
        end_running_sync(&service).await;
    });
}
