use super::*;

// --- `sync skipped`, `sync refresh`, and OneDrive-folder `sync status` ---

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "mounts a filesystem: run in the VM"]
async fn binary_skipped_lists_what_is_not_in_the_folder_and_why() {
    let (f, _graph) = harness_onedrive().await;
    let root = f.dir.path().join("OneDrive");
    std::fs::create_dir(&root).unwrap();
    f.proxy.folder.register(root.to_str().unwrap()).await.unwrap();
    wait_for(|| root.join("docs/f.txt").is_file()).await;

    let out = run(f._bus.address(), &["sync", "skipped"]);
    assert!(out.status.success(), "{out:?}");
    let text = out_text(&out);
    assert!(text.contains(&root.join("Personal Vault").display().to_string()), "{text}");
    assert!(text.contains("locked separately"), "says why: {text}");
}

/// The daemon's own wiring (`daemon/manager.rs`, `account_folder::folder_lifecycle::mode::watch_account`) makes a
/// registered OneDrive folder follow `Account.Mode`: read-write makes it take changes,
/// read-only makes it refuse them. (How `SetMode` turns `Mode` is `k1drived`'s `tests/mode.rs`.)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "mounts a filesystem: run in the VM"]
async fn the_folder_follows_the_accounts_mode() {
    use std::os::unix::fs::PermissionsExt;
    use k1drived::config::Mode;
    let (f, _graph) = harness_onedrive().await;
    let root = f.dir.path().join("OneDrive");
    std::fs::create_dir(&root).unwrap();
    f.proxy.folder.register(root.to_str().unwrap()).await.unwrap();
    let file = root.join("docs/f.txt");
    let modes = || {
        let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o7777;
        (mode(&file), mode(&root.join("docs")), mode(&root))
    };
    wait_for(|| file.is_file() && modes() == (0o444, 0o555, 0o555)).await;

    f.account.state().update(|s| s.mode = Mode::ReadWrite);
    wait_for(|| modes() == (0o644, 0o755, 0o755)).await;
    assert_eq!(f.service.folder_lifecycle().mode(), Mode::ReadWrite);
    // `Folder.Writable`, and `sync status`'s `Mode:` line with it.
    wait_for(|| f.service.folder_lifecycle().writable()).await;
    assert!(f.proxy.folder.writable().await.unwrap());
    let text = out_text(&run(f._bus.address(), &["sync", "status"]));
    assert!(text.lines().any(|l| l.starts_with("Mode:") && l.contains("changes made here are uploaded")), "{text}");
    f.account.state().update(|s| s.mode = Mode::ReadOnly);
    wait_for(|| modes() == (0o444, 0o555, 0o555)).await;
    assert_eq!(f.service.folder_lifecycle().mode(), Mode::ReadOnly);
    assert!(!f.proxy.folder.writable().await.unwrap());
}

/// `sync status` says how the local scan goes: for a read-only folder too it is the check at
/// start, which every start of a sync runs (`sync_tasks::start_order`, stage 3).
/// (How each state of it reads is `text::status::local_scan_text`'s test.)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "mounts a filesystem: run in the VM"]
async fn binary_status_says_when_the_check_at_start_of_a_read_only_folder_finished() {
    let (f, _graph) = harness_onedrive().await;
    let root = f.dir.path().join("OneDrive");
    std::fs::create_dir(&root).unwrap();
    f.proxy.folder.register(root.to_str().unwrap()).await.unwrap();
    wait_for(|| root.join("docs/f.txt").is_file()).await;
    let text = out_text(&run(f._bus.address(), &["sync", "status"]));
    let line = text.lines().find(|l| l.starts_with("Local scan:")).unwrap_or_else(|| panic!("{text}"));
    assert!(line.starts_with("Local scan:             last finished ") && line.contains(" ago (took "), "{line}");
}

/// `sync skipped` with no folder registered at all: there is nothing to be
/// signed in about, and nothing OneDrive-related to say either — a plain
/// statement of the actual reason, not the empty "Nothing is skipped."
/// that would otherwise print (the silent-looking kind of success of `docs/design/desktop.md`
/// §11.1, where an unrecognised state shows no emblem).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn binary_skipped_with_no_folder_registered_says_so() {
    let f = harness().await;
    let out = run(f._bus.address(), &["sync", "skipped"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out_text(&out), "No folder is registered.\n");
}

/// `sync skipped` asked for while the initial listing is still running: the
/// list `Skipped()` can return at that moment is not wrong, only
/// incomplete — pages not listed yet have not reported what they skip — so
/// the output has to say that rather than let the (possibly empty) list
/// read as final. The delta response is delayed well past the time the
/// subprocess needs to start and call `sync skipped`, so `Folder.State` is
/// still `listing` for the whole call.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "mounts a filesystem: run in the VM"]
async fn binary_skipped_of_a_onedrive_folder_still_listing_says_the_list_may_be_partial() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let graph = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/drive"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"id": "D1"})))
        .mount(&graph)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/drive/root/delta"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(std::time::Duration::from_secs(2))
                .set_body_json(serde_json::json!({
                    "value": [{"id": "R", "root": {}, "folder": {}}],
                    "@odata.deltaLink": format!("{}/me/drive/root/delta?token=L1", graph.uri())
                })),
        )
        .mount(&graph)
        .await;
    let f = harness_showing(&graph).await;
    let root = f.dir.path().join("OneDrive");
    std::fs::create_dir(&root).unwrap();
    f.proxy.folder.register(root.to_str().unwrap()).await.unwrap();
    for _ in 0..250 {
        if f.proxy.folder.state().await.unwrap() == "listing" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(f.proxy.folder.state().await.unwrap(), "listing", "the delay must still be in effect");

    let out = run(f._bus.address(), &["sync", "skipped"]);
    assert!(out.status.success(), "{out:?}");
    assert!(out_text(&out).contains("may be partial"), "{}", out_text(&out));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "mounts a filesystem: run in the VM"]
async fn binary_status_of_a_onedrive_folder_counts_its_items_and_says_it_is_read_only() {
    let (f, _graph) = harness_onedrive().await;
    let root = f.dir.path().join("OneDrive");
    std::fs::create_dir(&root).unwrap();
    f.proxy.folder.register(root.to_str().unwrap()).await.unwrap();
    wait_for(|| root.join("docs/f.txt").is_file()).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await; // counters are coalesced

    let text = out_text(&run(f._bus.address(), &["sync", "status"]));
    assert!(
        text.lines().any(|l| l.starts_with("Items:") && l.contains("3 in OneDrive") && l.contains("2 in the folder")),
        "{text}"
    );
    assert!(
        text.lines().any(|l| l == "Skipped:                1 (see `k1drivectl sync skipped`)"),
        "{text}"
    );
    assert!(text.lines().any(|l| l.starts_with("Mode:") && l.contains("read-only")), "{text}");
    assert!(!text.lines().any(|l| l.starts_with("Waiting to upload:")), "nothing uploads from a read-only folder: {text}");
}

