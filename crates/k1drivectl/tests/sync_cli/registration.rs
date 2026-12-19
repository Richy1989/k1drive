use super::*;

/// `absolute_str`'s error path: a path that does not exist must be caught
/// before any D-Bus call is made, with a message that names the path.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn binary_reports_a_bad_path_before_touching_the_daemon() {
    let f = harness().await;
    let addr = f._bus.address();

    let out = run(addr, &["sync", "hydrate", "/no/such/path/k1drivectl-test"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(err_text(&out).contains("no such path"), "{}", err_text(&out));
}

/// `absolute_str` canonicalised every
/// path, so `sync register <symlink>` resolved the link and registered its
/// target — silently, while says a symbolic link is refused as a
/// root. The link's own name has to reach the daemon, which refuses it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn binary_register_of_a_symlink_is_refused_not_resolved() {
    // Refused before anything is mounted.
    let (f, _graph) = harness_onedrive().await;
    let addr = f._bus.address();
    let target = f.dir.path().join("Target");
    std::fs::create_dir(&target).unwrap();
    let link = f.dir.path().join("Link");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let out = run(addr, &["sync", "register", link.to_str().unwrap()]);
    assert!(!out.status.success(), "the symlink's target was registered: {out:?}");
    assert!(err_text(&out).contains("symbolic link"), "{}", err_text(&out));
    let status = run(addr, &["sync", "status"]);
    assert!(
        !out_text(&status).contains(target.to_str().unwrap()),
        "the target is registered: {}",
        out_text(&status)
    );
}


/// `sync register` looks at nothing of the folder: whether it is there is the daemon's to
/// say, in its own words, "no such folder". A folder in a directory that is not there
/// either reaches it, made absolute against the working directory.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn binary_register_of_a_folder_that_is_not_there_is_answered_by_the_daemon() {
    // Refused before anything is mounted.
    let (f, _graph) = harness_onedrive().await;
    let addr = f._bus.address();
    for missing in [f.dir.path().join("Missing"), f.dir.path().join("No").join("Missing")] {
        let out = run(addr, &["sync", "register", missing.to_str().unwrap()]);
        assert!(!out.status.success(), "{out:?}");
        let told = err_text(&out);
        assert!(told.contains(missing.to_str().unwrap()) && told.contains("cannot be used as the sync folder: no such folder"), "{told}");
        assert!(!told.contains("no such path"), "the command looked at the folder itself: {told}");
    }
}

/// `sync forget` asks only while the account's folder may be on this computer: a folder
/// recorded and gone from the disk is forgotten unasked, with no terminal to ask on too; one
/// still there is asked about, and with no terminal only `--yes` goes on. The folder is written
/// in `config.toml`, as a daemon that ran before left it, and stays down: it does not carry the
/// root id recorded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn binary_forget_asks_only_while_the_folder_is_on_this_computer() {
    for is_there in [false, true] {
        let bus = TestBus::start();
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("OneDrive");
        if is_there {
            std::fs::create_dir(&folder).unwrap();
        }
        std::fs::write(
            dir.path().join("config.toml"),
            format!(
                "[[accounts]]\nid = \"3f9a1c0e5b7d\"\nlabel = \"Personal\"\nmode = \"read-only\"\nservice = \"onedrive\"\n\
                 [accounts.root]\npath = \"{}\"\nid = \"R1\"\nsource = \"onedrive\"\nbaloo_excluded = false\n",
                folder.display()
            ),
        )
        .unwrap();
        let _daemon = common::start_daemon(&bus, dir.path()).await;
        let out = run(bus.address(), &["sync", "forget"]);
        if is_there {
            assert!(!out.status.success() && err_text(&out).contains("--yes"), "{out:?}");
            let out = run(bus.address(), &["sync", "forget", "--yes"]);
            assert!(out.status.success(), "{out:?}");
        } else {
            assert!(out.status.success(), "a folder that is gone is forgotten unasked: {out:?}");
        }
        let config = std::fs::read_to_string(dir.path().join("config.toml")).unwrap();
        assert!(!config.contains("[accounts.root]"), "{config}");
    }
}
