use std::os::unix::fs::PermissionsExt;

use super::*;

fn program(dir: &Path, text: &str) -> PathBuf {
    let path = dir.join("k1drive");
    let temporary = dir.join("k1drive.new");
    std::fs::write(&temporary, text).unwrap();
    std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::rename(&temporary, &path).unwrap();
    path
}

#[test]
fn a_replaced_program_restarts_once_when_the_daemon_is_another_build() {
    let dir = tempfile::tempdir().unwrap();
    let path = program(dir.path(), "old");
    let running = dir.path().join("running");
    std::fs::hard_link(&path, &running).unwrap();
    let mut restart = SelfRestart::with(path.clone(), &running);
    assert!(!restart.wanted("The service is version 0.2.6"));
    program(dir.path(), "new");
    assert!(!restart.wanted(""));
    assert!(restart.wanted("The service is version 0.2.6"));
    assert!(!restart.wanted("The service is version 0.2.6"));
}

#[test]
fn a_file_that_cannot_be_run_is_nothing_to_start() {
    let dir = tempfile::tempdir().unwrap();
    let path = program(dir.path(), "old");
    let running = dir.path().join("running");
    std::fs::hard_link(&path, &running).unwrap();
    let mut restart = SelfRestart::with(path.clone(), &running);
    std::fs::remove_file(&path).unwrap();
    assert!(!restart.wanted("another build"));
    std::fs::write(&path, "half").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(!restart.wanted("another build"));
}
