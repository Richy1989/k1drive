use std::path::PathBuf;

use super::*;

/// Set where this program was started to be the helper.
pub(super) const AS_THE_HELPER: &str = "K1DRIVE_TEST_AS_THE_HELPER";

/// Not a test: the helper, where a test started this program as one.
#[test]
fn this_program_as_the_helper() {
    if std::env::var_os(AS_THE_HELPER).is_some() {
        run();
    }
}

fn mkdir(name: &str) -> AnnouncementSystemCall {
    AnnouncementSystemCall::Mkdir(PathBuf::from(name))
}

fn send(helper: &AnnouncingHelper, signal: libc::c_int) {
    // SAFETY: a signal to the process this test started and has not waited for.
    assert_eq!(unsafe { libc::kill(helper.process.id() as libc::pid_t, signal) }, 0);
}

#[test]
fn a_system_call_is_made_by_the_helper_and_its_error_told() {
    let folder = tempfile::tempdir().unwrap();
    let helper = AnnouncingHelper::start().unwrap();
    let threads = std::fs::read_dir(format!("/proc/{}/task", helper.process.id())).unwrap();
    assert!(threads.map(|thread| thread.unwrap().file_name()).any(|id| id.to_str() == Some(&helper.thread_id().to_string())), "a thread of the helper's process, not of this one");
    assert!(matches!(helper.make(folder.path(), &mkdir("docs")), HelperAnswer::Made));
    let file = PathBuf::from("docs/a name with ü\nand a line.txt");
    assert!(matches!(helper.make(folder.path(), &AnnouncementSystemCall::Mknod(file.clone())), HelperAnswer::Made));
    assert!(folder.path().join(&file).is_file());
    let errno_of = |system_call| match helper.make(folder.path(), &system_call) {
        HelperAnswer::Failed(error) => error.raw_os_error(),
        other => panic!("{other:?}"),
    };
    assert_eq!(errno_of(mkdir("docs")), Some(libc::EEXIST));
    assert_eq!(errno_of(AnnouncementSystemCall::Rmdir("docs".into())), Some(libc::ENOTEMPTY));
    assert_eq!(errno_of(AnnouncementSystemCall::Unlink("not there".into())), Some(libc::ENOENT));
    assert_eq!(errno_of(mkdir("a\0b")), Some(libc::EINVAL));
    assert_eq!(errno_of(mkdir(&"long/".repeat(2000))), Some(libc::ENAMETOOLONG));
    assert!(matches!(helper.make(folder.path(), &AnnouncementSystemCall::Unlink(file)), HelperAnswer::Made), "and it goes on after an error");
}

#[test]
fn the_helper_ends_with_the_socket_and_not_by_a_signal_that_asks() {
    let folder = tempfile::tempdir().unwrap();
    let mut helper = AnnouncingHelper::start().unwrap();
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        send(&helper, signal);
    }
    assert!(matches!(helper.make(folder.path(), &mkdir("docs")), HelperAnswer::Made));
    // As when the daemon was killed: nobody asks the helper to end, its socket does.
    helper.socket = None;
    assert!(helper.process.wait().unwrap().success());
}

#[test]
fn a_helper_that_is_gone_is_told_from_a_call_that_failed() {
    let folder = tempfile::tempdir().unwrap();
    let helper = AnnouncingHelper::start().unwrap();
    send(&helper, libc::SIGKILL);
    // The first may be written before the helper is gone, and is not answered either.
    for _ in 0..2 {
        assert!(matches!(helper.make(folder.path(), &mkdir("docs")), HelperAnswer::HelperGone(_) | HelperAnswer::Made));
    }
    let mut helper = helper;
    assert!(!helper.process.wait().unwrap().success());
    assert!(matches!(helper.make(folder.path(), &mkdir("more")), HelperAnswer::HelperGone(_)));
}
