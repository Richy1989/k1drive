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

fn start_in(folder: &Path, place: HelperPlace, threads: &HelperThreads) -> std::io::Result<AnnouncingHelper> {
    let mut helper = AnnouncingHelper::spawn(threads)?;
    helper.open(folder, place)?;
    Ok(helper)
}

fn start(folder: &Path) -> AnnouncingHelper {
    start_in(folder, HelperPlace::UncheckedDirectory, &HelperThreads::default()).unwrap()
}

fn pid(helper: &AnnouncingHelper) -> u32 {
    helper.process_id()
}

fn send(helper: &AnnouncingHelper, signal: libc::c_int) {
    // SAFETY: a signal to the process this test started and has not waited for.
    assert_eq!(unsafe { libc::kill(pid(&helper) as libc::pid_t, signal) }, 0);
}

#[test]
fn a_system_call_is_made_by_the_helper_and_its_error_told() {
    let folder = tempfile::tempdir().unwrap();
    let helper = start(folder.path());
    let threads = std::fs::read_dir(format!("/proc/{}/task", pid(&helper))).unwrap();
    assert!(threads.map(|thread| thread.unwrap().file_name()).any(|id| id.to_str() == Some(&helper.thread_id.to_string())), "a thread of the helper's process, not of this one");
    assert!(matches!(helper.make(&mkdir("docs")), HelperAnswer::Made));
    let file = PathBuf::from("docs/a name with ü\nand a line.txt");
    assert!(matches!(helper.make(&AnnouncementSystemCall::Mknod(file.clone())), HelperAnswer::Made));
    assert!(folder.path().join(&file).is_file());
    let errno_of = |system_call| match helper.make(&system_call) {
        HelperAnswer::Failed(error) => error.raw_os_error(),
        other => panic!("{other:?}"),
    };
    assert_eq!(errno_of(mkdir("docs")), Some(libc::EEXIST));
    assert_eq!(errno_of(AnnouncementSystemCall::Rmdir("docs".into())), Some(libc::ENOTEMPTY));
    assert_eq!(errno_of(AnnouncementSystemCall::Unlink("not there".into())), Some(libc::ENOENT));
    assert_eq!(errno_of(mkdir("a\0b")), Some(libc::EINVAL));
    assert_eq!(errno_of(mkdir(&vec!["long"; 2000].join("/"))), Some(libc::ENAMETOOLONG));
    assert!(matches!(helper.make(&AnnouncementSystemCall::Unlink(file)), HelperAnswer::Made), "and it goes on after an error");
}

#[test]
fn the_helper_ends_with_the_socket_and_not_by_a_signal_that_asks() {
    let folder = tempfile::tempdir().unwrap();
    let mut helper = start(folder.path());
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        send(&helper, signal);
    }
    assert!(matches!(helper.make(&mkdir("docs")), HelperAnswer::Made));
    // As when the daemon was killed: nobody asks the helper to end, its socket does.
    helper.socket = None;
    assert!(helper.process.as_mut().unwrap().wait().unwrap().success());
}

#[test]
fn a_helper_that_is_gone_is_told_from_a_call_that_failed() {
    let folder = tempfile::tempdir().unwrap();
    let helper = start(folder.path());
    send(&helper, libc::SIGKILL);
    // The first may be written before the helper is gone, and is not answered either.
    for _ in 0..2 {
        assert!(matches!(helper.make(&mkdir("docs")), HelperAnswer::HelperGone(_) | HelperAnswer::Made));
    }
    let mut helper = helper;
    assert!(!helper.process.as_mut().unwrap().wait().unwrap().success());
    assert!(matches!(helper.make(&mkdir("more")), HelperAnswer::HelperGone(_)));
}

/// As when the mount is gone and the folder on disk, or the next mount, is at its path.
#[test]
fn a_helper_stays_in_the_folder_it_opened() {
    let all = tempfile::tempdir().unwrap();
    let (folder, mounted) = (all.path().join("folder"), all.path().join("mounted"));
    std::fs::create_dir(&folder).unwrap();
    let helper = start(&folder);
    std::fs::rename(&folder, &mounted).unwrap();
    std::fs::create_dir(&folder).unwrap();
    for place in [&folder, &mounted] {
        std::fs::write(place.join("a.txt"), "a").unwrap();
    }
    assert!(matches!(helper.make(&AnnouncementSystemCall::Unlink("a.txt".into())), HelperAnswer::Made));
    assert!(folder.join("a.txt").exists() && !mounted.join("a.txt").exists());
    for path in [folder.join("a.txt"), PathBuf::new()] {
        assert!(matches!(helper.make(&AnnouncementSystemCall::Unlink(path)), HelperAnswer::Failed(_)), "only what is in the folder");
    }
    assert!(folder.join("a.txt").exists());
}

/// Whatever mount it is told to be in: an ordinary directory is none.
#[test]
fn a_helper_is_not_started_in_a_folder_that_is_not_its_mount() {
    let (folder, threads) = (tempfile::tempdir().unwrap(), HelperThreads::default());
    for identity in [[0; MountIdentity::LENGTH], [1; MountIdentity::LENGTH]] {
        let place = HelperPlace::Mount(MountIdentity::from_bytes(&identity).unwrap());
        assert_eq!(start_in(folder.path(), place, &threads).err().unwrap().raw_os_error(), Some(libc::ENOTCONN));
    }
    assert!(threads.lock().unwrap().is_empty());
    // One whose folder was refused makes no call by any path.
    let mut helper = AnnouncingHelper::spawn(&threads).unwrap();
    let place = HelperPlace::Mount(MountIdentity::from_bytes(&[0; MountIdentity::LENGTH]).unwrap());
    helper.open(folder.path(), place).unwrap_err();
    assert!(matches!(helper.make(&mkdir("docs")), HelperAnswer::Failed(_)));
    assert!(!folder.path().join("docs").exists());
}

#[test]
fn a_helper_that_does_not_end_is_killed_and_known_until_it_has_ended() {
    let (folder, threads) = (tempfile::tempdir().unwrap(), HelperThreads::default());
    let helper = start_in(folder.path(), HelperPlace::UncheckedDirectory, &threads).unwrap();
    let (pid, thread_id) = (pid(&helper), helper.thread_id);
    assert_eq!(*threads.lock().unwrap(), [thread_id]);
    send(&helper, libc::SIGSTOP);
    let began = Instant::now();
    drop(helper);
    assert!(began.elapsed() < END_WAIT + Duration::from_secs(2));
    while threads.lock().unwrap().contains(&thread_id) {
        assert!(began.elapsed() < Duration::from_secs(10), "it was killed and has not ended");
        std::thread::sleep(Duration::from_millis(1));
    }
    while Path::new(&format!("/proc/{pid}")).exists() {
        assert!(began.elapsed() < Duration::from_secs(10), "it has ended and nobody took note");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_helper_let_go_ends_by_itself_whoever_has_its_socket_too() {
    let (folder, threads) = (tempfile::tempdir().unwrap(), HelperThreads::default());
    let helper = start_in(folder.path(), HelperPlace::UncheckedDirectory, &threads).unwrap();
    let _kept = helper.try_clone_socket().unwrap();
    let began = Instant::now();
    drop(helper);
    assert!(began.elapsed() < END_WAIT, "it was killed, after {:?}", began.elapsed());
    assert!(threads.lock().unwrap().is_empty());
}

/// Only what is in the folder, by a path straight down from it.
#[test]
fn a_helper_follows_no_path_out_of_its_folder() {
    let all = tempfile::tempdir().unwrap();
    let (folder, outside) = (all.path().join("folder"), all.path().join("outside"));
    for directory in [&folder, &outside, &folder.join("sub")] {
        std::fs::create_dir(directory).unwrap();
    }
    for file in [outside.join("a.txt"), folder.join("a.txt")] {
        std::fs::write(file, "a").unwrap();
    }
    std::os::unix::fs::symlink(&outside, folder.join("link")).unwrap();
    std::os::unix::fs::symlink(outside.join("a.txt"), folder.join("file-link")).unwrap();
    let long_ago = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    std::fs::File::options().write(true).open(outside.join("a.txt")).unwrap().set_modified(long_ago).unwrap();
    let helper = start(&folder);
    for path in ["../outside/a.txt", "sub/../../outside/a.txt", "link/a.txt", "sub/../a.txt", "./a.txt", "sub//x", "a.txt/", ".."] {
        for system_call in [AnnouncementSystemCall::Unlink(path.into()), AnnouncementSystemCall::Utimensat(path.into())] {
            assert!(matches!(helper.make(&system_call), HelperAnswer::Failed(_)), "{system_call:?}");
        }
    }
    for system_call in [AnnouncementSystemCall::Mkdir("../made".into()), AnnouncementSystemCall::Mknod("link/made".into()), AnnouncementSystemCall::Rmdir("../folder/sub".into())] {
        assert!(matches!(helper.make(&system_call), HelperAnswer::Failed(_)), "{system_call:?}");
    }
    let _ = helper.make(&AnnouncementSystemCall::Utimensat("file-link".into()));
    assert_eq!(std::fs::metadata(outside.join("a.txt")).unwrap().modified().unwrap(), long_ago, "a link is touched itself");
    assert!(outside.join("a.txt").exists() && folder.join("a.txt").exists() && folder.join("sub").exists() && !all.path().join("made").exists() && !outside.join("made").exists());
    // What is below the folder is reached all the same.
    assert!(matches!(helper.make(&AnnouncementSystemCall::Mknod("sub/b.txt".into())), HelperAnswer::Made));
    assert!(matches!(helper.make(&AnnouncementSystemCall::Utimensat("sub/b.txt".into())), HelperAnswer::Made));
    assert!(matches!(helper.make(&AnnouncementSystemCall::Unlink("sub/b.txt".into())), HelperAnswer::Made));
    assert!(matches!(helper.make(&AnnouncementSystemCall::Rmdir("sub".into())), HelperAnswer::Made));
}
