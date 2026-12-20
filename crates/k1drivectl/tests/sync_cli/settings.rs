use super::*;

// --- the upload queue on the bus: the upload queue on the command line -----

/// `sync pause`, `sync resume`, `sync ignore`, `sync upload-queue` and `sync not-uploaded`,
/// end to end through the binary on a OneDrive folder; a duration that is none is a usage error
/// (exit status 2); and `sync delete-removed` and `sync restore-removed` of a folder that is not
/// shared with the account are refused in words.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "mounts a filesystem: run in the VM"]
async fn binary_pauses_resumes_and_keeps_the_ignore_list() {
    let (f, _graph) = harness_onedrive().await;
    let root = f.dir.path().join("OneDrive");
    std::fs::create_dir(&root).unwrap();
    f.proxy.folder.register(root.to_str().unwrap()).await.unwrap();
    wait_for(|| root.join("docs/f.txt").is_file()).await;
    let addr = f._bus.address();

    let out = run(addr, &["sync", "pause", "--for", "2h"]);
    assert!(out.status.success(), "{out:?}");
    assert!(out_text(&out).starts_with("Paused until "), "{}", out_text(&out));
    // The proxy's cache follows the coalesced PropertiesChanged.
    let paused_is = |wanted: bool| {
        let proxy = &f.proxy;
        async move {
            for _ in 0..100 {
                if proxy.folder.paused().await.unwrap() == wanted {
                    return true;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            false
        }
    };
    assert!(paused_is(true).await);
    let status = out_text(&run(addr, &["sync", "status"]));
    assert!(status.lines().any(|l| l.starts_with("Paused until:")), "{status}");
    let out = run(addr, &["sync", "pause", "--for", "soon"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let out = run(addr, &["sync", "resume"]);
    assert_eq!(out_text(&out).trim(), "Resumed.");
    // Right after the pause, within one coalescing window: still signalled.
    assert!(paused_is(false).await);

    let out = run(addr, &["sync", "ignore", "add", "*.bak"]);
    assert!(out.status.success(), "{out:?}");
    assert!(out_text(&run(addr, &["sync", "ignore"])).lines().any(|l| l == "*.bak"));
    assert!(run(addr, &["sync", "ignore", "remove", "*.bak"]).status.success());
    assert!(!f.proxy.folder.ignore_patterns().await.unwrap().contains(&"*.bak".to_owned()));
    assert_eq!(run(addr, &["sync", "ignore", "remove", "*.bak"]).status.code(), Some(2));
    // A pattern that can match no name is refused under the bus's own `InvalidArgs`, and
    // said once, in words: no error name in front of the reason.
    let refused = run(addr, &["sync", "ignore", "add", "a/b"]);
    assert!(!refused.status.success(), "{refused:?}");
    let said = err_text(&refused);
    assert!(said.contains("the ignore list was not changed: \"a/b\""), "{said}");
    assert!(!said.contains("org.freedesktop"), "{said}");

    assert_eq!(out_text(&run(addr, &["sync", "upload-queue"])).trim(), "Uploading:    0 now, 0 B/s\nNothing is waiting to upload.");
    assert_eq!(out_text(&run(addr, &["sync", "not-uploaded"])).trim(), "Everything here is uploaded or waits to be.");

    let docs = root.join("docs");
    for answer in ["delete-removed", "restore-removed"] {
        let refused = run(addr, &["sync", answer, docs.to_str().unwrap()]);
        assert!(!refused.status.success(), "{refused:?}");
        let said = err_text(&refused);
        assert!(said.contains(&format!("{} is not a folder shared with you", docs.display())), "{said}");
    }
}

/// `sync thumbnails` prints the setting without an argument and changes it with
/// one; a choice that is none is a usage error.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "mounts a filesystem: run in the VM"]
async fn binary_shows_and_changes_the_thumbnail_setting() {
    let (f, _graph) = harness_onedrive().await;
    let root = f.dir.path().join("OneDrive");
    std::fs::create_dir(&root).unwrap();
    f.proxy.folder.register(root.to_str().unwrap()).await.unwrap();
    wait_for(|| root.join("docs/f.txt").is_file()).await;
    let addr = f._bus.address();

    assert!(out_text(&run(addr, &["sync", "thumbnails"])).starts_with("Thumbnails: on"));
    let out = run(addr, &["sync", "thumbnails", "off"]);
    assert!(out.status.success(), "{out:?}");
    assert!(out_text(&out).starts_with("Thumbnails: off — Dolphin downloads"), "{}", out_text(&out));
    assert!(!f.proxy.folder.thumbnails().await.unwrap());
    assert!(out_text(&run(addr, &["sync", "thumbnails"])).starts_with("Thumbnails: off"));

    assert_eq!(run(addr, &["sync", "thumbnails", "maybe"]).status.code(), Some(2));
    assert_eq!(run(addr, &["sync", "on-battery"]).status.code(), Some(2), "moved to `settings`");
}

/// `settings on-metered` and `settings on-battery` print the setting every account
/// shares without an argument and change it with one — written to `config.toml` and taken by
/// the account at once. A choice that is none, and `--account`, are usage errors.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn binary_shows_and_changes_the_settings_every_account_shares() {
    use k1drived::config::OnBattery;
    let f = harness().await;
    let addr = f._bus.address();
    let config = || std::fs::read_to_string(f._config_dir.path().join("config.toml")).unwrap();

    assert_eq!(out_text(&run(addr, &["settings", "on-metered"])).trim(), "On a metered connection: pause.");
    let out = run(addr, &["settings", "on-metered", "sync"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out_text(&out).trim(), "On a metered connection: sync as usual.");
    assert_eq!(out_text(&run(addr, &["settings", "on-metered"])).trim(), "On a metered connection: sync as usual.");
    assert!(!f.service.sync_settings().hold_settings().pause_on_metered);
    assert!(config().contains("pause_on_metered = false"), "{}", config());

    assert_eq!(out_text(&run(addr, &["settings", "on-battery"])).trim(), "On battery: pause in power-saver mode.");
    assert_eq!(out_text(&run(addr, &["settings", "on-battery", "pause"])).trim(), "On battery: pause.");
    assert_eq!(out_text(&run(addr, &["settings", "on-battery"])).trim(), "On battery: pause.");
    assert_eq!(f.service.sync_settings().hold_settings().on_battery, OnBattery::Pause);
    assert!(config().contains("on_battery = \"pause\""), "{}", config());

    assert_eq!(run(addr, &["settings", "on-battery", "sometimes"]).status.code(), Some(2));
    let out = run(addr, &["--account", "Personal", "settings", "on-battery"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(err_text(&out).contains("one for every account"), "{}", err_text(&out));
}

/// `settings proxy` prints the proxy every account connects through, and the manual proxy
/// kept for later; with an argument it changes it, written to `config.toml` and taken at once,
/// and with `--user` the login it asks for, its password read apart. A refusal says why, on
/// stderr, with exit status 1.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn binary_shows_and_changes_the_proxy() {
    use k1drive_proxy::proxy_setting::{ProxyAddress, ProxyLogin, ProxyServer, ProxySetting};
    let f = harness().await;
    let addr = f._bus.address();
    let config = || std::fs::read_to_string(f._config_dir.path().join("config.toml")).unwrap();
    let shown = |args: &[&str]| {
        let out = run(addr, args);
        assert!(out.status.success(), "{out:?}");
        out_text(&out).trim_end().to_owned()
    };

    assert_eq!(shown(&["settings", "proxy"]), "Proxy: the system's settings.");
    let out = run(addr, &["settings", "proxy", "manual"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(
        err_text(&out).trim(),
        "Error: the setting was not changed: no proxy address is kept; give one, such as http://proxy.example:3128"
    );
    assert_eq!(shown(&["settings", "proxy", "HTTP://Proxy.Example:3128"]), "Proxy: http://proxy.example:3128");
    assert!(config().contains("proxy = \"manual\"") && config().contains("proxy_address = \"http://proxy.example:3128\""), "{}", config());
    assert_eq!(shown(&["settings", "proxy", "none"]), "Proxy: none.\nManual proxy, kept for later: http://proxy.example:3128");
    assert_eq!(shown(&["settings", "proxy", "system"]), "Proxy: the system's settings.\nManual proxy, kept for later: http://proxy.example:3128");
    assert_eq!(shown(&["settings", "proxy", "manual"]), "Proxy: http://proxy.example:3128");

    let out = run(addr, &["settings", "proxy", "http://proxy.example"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(err_text(&out).trim(), "Error: the setting was not changed: http://proxy.example has no port, such as :3128");
    assert_eq!(shown(&["settings", "proxy"]), "Proxy: http://proxy.example:3128", "a refusal changes nothing");

    // A login: the password read from stdin, never from the arguments, and kept by the
    // daemon, not in `config.toml`.
    let with_password = |args: &[&str], password: &str| {
        use std::io::Write;
        use std::process::Stdio;
        let mut command = command(addr, args, &[]);
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(format!("{password}\n").as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    };
    let out = with_password(&["settings", "proxy", "manual", "--user", "ann"], "pa55w0rd");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out_text(&out).trim_end(), "Proxy: http://proxy.example:3128, as ann");
    assert!(config().contains("proxy_user_name = \"ann\"") && !config().contains("pa55w0rd"), "{}", config());
    let login = ProxyServer { address: ProxyAddress::parse("http://proxy.example:3128").unwrap(), login: Some(ProxyLogin::new("ann", "pa55w0rd")) };
    assert_eq!(f._daemon.manager.proxy().setting(), ProxySetting::Manual(login));
    assert_eq!(shown(&["settings", "proxy", "system"]), "Proxy: the system's settings.\nManual proxy, kept for later: http://proxy.example:3128, as ann");
    let out = run(addr, &["settings", "proxy", "none", "--user", "ann"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(err_text(&out).trim(), "Error: --user goes with an address, or with manual for the one kept");
    // An address given without one: no login.
    assert_eq!(shown(&["settings", "proxy", "socks5://proxy.example:1080"]), "Proxy: socks5://proxy.example:1080");
    assert!(!config().contains("proxy_user_name"), "{}", config());
    // `none` forgets the login, and keeps the address.
    let out = with_password(&["settings", "proxy", "manual", "--user", "ann"], "pa55w0rd");
    assert_eq!(out_text(&out).trim_end(), "Proxy: socks5://proxy.example:1080, as ann", "{out:?}");
    assert_eq!(shown(&["settings", "proxy", "none"]), "Proxy: none.\nManual proxy, kept for later: socks5://proxy.example:1080");
    assert!(!config().contains("proxy_user_name"), "{}", config());
}

/// `settings secret-store` prints where the secrets are kept; with an argument it changes it,
/// written to `config.toml`, and prints what the daemon says was done. Another word is a
/// usage error.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn binary_shows_and_changes_the_secret_store() {
    let f = harness().await;
    let addr = f._bus.address();
    let config = || std::fs::read_to_string(f._config_dir.path().join("config.toml")).unwrap();

    assert_eq!(out_text(&run(addr, &["settings", "secret-store"])).trim(), "Secrets: the Secret Service.");
    let out = run(addr, &["settings", "secret-store", "files"]);
    assert!(out.status.success(), "{out:?}");
    assert!(out_text(&out).starts_with("K1Drive's secrets are kept in files only you can read from now on."), "{}", out_text(&out));
    assert_eq!(out_text(&run(addr, &["settings", "secret-store"])).trim(), "Secrets: files only you can read.");
    assert!(config().contains("secret_store = \"files\""), "{}", config());
    assert_eq!(run(addr, &["settings", "secret-store", "keyring"]).status.code(), Some(2));
}

/// While the account holds back by itself, `sync status` says why; `sync anyway`
/// lifts the hold, and the line goes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "mounts a filesystem: run in the VM"]
async fn binary_status_says_why_the_account_paused_by_itself_and_anyway_lifts_it() {
    let (f, _graph) = harness_onedrive().await;
    let root = f.dir.path().join("OneDrive");
    std::fs::create_dir(&root).unwrap();
    f.proxy.folder.register(root.to_str().unwrap()).await.unwrap();
    wait_for(|| root.join("docs/f.txt").is_file()).await;
    let addr = f._bus.address();
    let line = |status: &str| status.lines().find(|l| l.starts_with("Paused by itself:")).map(str::to_owned);

    assert_eq!(out_text(&run(addr, &["sync", "anyway"])).trim(), "Not paused by itself: nothing to lift.");
    f._daemon.manager.registry().set_conditions(k1drived::conditions::running::Conditions { metered: true, ..Default::default() });
    let status = out_text(&run(addr, &["sync", "status"]));
    let said = line(&status).unwrap_or_else(|| panic!("{status}"));
    assert!(said.contains("metered connection (`k1drivectl sync anyway` syncs now)"), "{said}");
    assert!(!status.lines().any(|l| l.starts_with("Paused until:")), "not the user's pause: {status}");

    let out = run(addr, &["sync", "anyway"]);
    assert!(out.status.success(), "{out:?}");
    assert!(out_text(&out).starts_with("Syncing anyway (metered connection)"), "{}", out_text(&out));
    assert_eq!(line(&out_text(&run(addr, &["sync", "status"]))), None);
}

/// `sync status` says how changes from OneDrive arrive — every minute while the
/// socket cannot connect (this drive serves no notification endpoint), nothing while the
/// account is held back — and `sync anyway --all` lifts the hold of every account that holds
/// back by itself, but not the user's pause; with `--account` it is a usage error.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "mounts a filesystem: run in the VM"]
async fn binary_status_says_how_changes_arrive_and_anyway_all_lifts_every_hold() {
    use k1drived::status::snapshot::LiveChanges;
    let (f, _graph) = harness_onedrive().await;
    let root = f.dir.path().join("OneDrive");
    std::fs::create_dir(&root).unwrap();
    f.proxy.folder.register(root.to_str().unwrap()).await.unwrap();
    wait_for(|| root.join("docs/f.txt").is_file()).await;
    let addr = f._bus.address();
    let line = |status: &str| status.lines().find(|l| l.starts_with("Changes from OneDrive:")).map(str::to_owned);
    let live = || f.service.state().get().cycle.live_changes;

    wait_for(|| live() == LiveChanges::Connecting).await;
    let status = out_text(&run(addr, &["sync", "status"]));
    assert!(line(&status).is_some_and(|l| l.ends_with("every minute (connecting)")), "{status}");

    let out = run(addr, &["--account", "Personal", "sync", "anyway", "--all"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert_eq!(out_text(&run(addr, &["sync", "anyway", "--all"])).trim(), "No account is paused by itself: nothing to lift.");

    f._daemon.manager.registry().set_conditions(k1drived::conditions::running::Conditions { metered: true, ..Default::default() });
    wait_for(|| live() == LiveChanges::Off).await;
    let status = out_text(&run(addr, &["sync", "status"]));
    assert_eq!(line(&status), None, "{status}");

    // The user's pause is not lifted by it.
    assert!(run(addr, &["sync", "pause"]).status.success());
    assert_eq!(out_text(&run(addr, &["sync", "anyway", "--all"])).trim(), "No account is paused by itself: nothing to lift.");
    assert!(run(addr, &["sync", "resume"]).status.success());

    let out = run(addr, &["sync", "anyway", "--all"]);
    assert!(out.status.success(), "{out:?}");
    assert!(out_text(&out).starts_with("Syncing anyway (metered connection)"), "{}", out_text(&out));
    assert_eq!(f.service.state().get().pause.held_back, "");
    wait_for(|| live() == LiveChanges::Connecting).await;
}

