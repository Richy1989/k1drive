//! `konedrivectl --version`: its own build, then the running daemon's, and a word when they
//! differ. The daemon is the real one (the same build as this binary), a fake that says another
//! version or another commit, or none at all.

mod common;

use konedrive_dbus::testing::TestBus;
use konedrive_dbus::version::{line, COMMIT, VERSION};

/// Just enough of `org.konedrive.Accounts` to say which build it is: `version`, and a commit
/// that is not this binary's.
struct OtherBuild {
    version: &'static str,
}

#[zbus::interface(name = "org.konedrive.Accounts")]
impl OtherBuild {
    #[zbus(property)]
    async fn version(&self) -> String {
        self.version.to_owned()
    }

    #[zbus(property)]
    async fn commit(&self) -> String {
        "1a2b3c4d5e6f1a2b3c4d5e6f1a2b3c4d5e6f1a2b".to_owned()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_same_build_says_nothing_more() {
    let bus = TestBus::start();
    let dir = tempfile::tempdir().unwrap();
    let _daemon = common::start_daemon(&bus, dir.path()).await;

    let out = common::run(bus.address(), &["--version"]);
    assert!(out.status.success(), "{out:?}");
    let text = common::out_text(&out);
    assert_eq!(text, format!("{}\n{}\n", line("konedrivectl", VERSION, COMMIT), line("konedrived", VERSION, COMMIT)));
}

/// What `konedrivectl -V` prints beside a daemon of `build`.
async fn version_beside(build: OtherBuild) -> String {
    let bus = TestBus::start();
    let _fake = bus
        .builder()
        .serve_at(konedrive_dbus::ACCOUNTS_PATH, build)
        .unwrap()
        .name(konedrive_dbus::SERVICE_NAME)
        .unwrap()
        .build()
        .await
        .unwrap();

    let out = common::run(bus.address(), &["-V"]);
    assert!(out.status.success(), "{out:?}");
    common::out_text(&out)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_build_asks_for_a_restart() {
    let text = version_beside(OtherBuild { version: "0.0.9" }).await;
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], line("konedrivectl", VERSION, COMMIT), "{text}");
    assert_eq!(lines[1], "konedrived 0.0.9 (commit 1a2b3c4)", "{text}");
    assert!(lines[2].contains("restart it (systemctl --user restart konedrived)"), "{text}");
    assert_eq!(lines.len(), 3, "{text}");
}

/// Two builds of `main` between releases have one version: the commits tell them apart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_commit_of_this_version_asks_for_a_restart() {
    let text = version_beside(OtherBuild { version: VERSION }).await;
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], line("konedrivectl", VERSION, COMMIT), "{text}");
    assert_eq!(lines[1], format!("konedrived {VERSION} (commit 1a2b3c4)"), "{text}");
    assert!(lines[2].contains("restart it (systemctl --user restart konedrived)"), "{text}");
    assert_eq!(lines.len(), 3, "{text}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_daemon_is_no_failure() {
    let bus = TestBus::start();
    let out = common::run(bus.address(), &["--version"]);
    assert!(out.status.success(), "{out:?}");
    let text = common::out_text(&out);
    assert_eq!(text, format!("{}\nkonedrived: not running (not on the session bus)\n", line("konedrivectl", VERSION, COMMIT)));
}

#[test]
fn a_command_is_still_needed_without_version() {
    let out = common::run("unix:path=/nonexistent", &["--account", "Personal"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(common::err_text(&out).contains("a command is needed"), "{}", common::err_text(&out));
}
