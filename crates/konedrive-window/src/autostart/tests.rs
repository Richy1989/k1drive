use super::*;

#[test]
fn the_program_is_quoted_only_when_it_must_be() {
    assert_eq!(exec_argument("/usr/bin/konedrive"), "/usr/bin/konedrive");
    assert_eq!(exec_argument("/opt/my apps/konedrive"), "\"/opt/my apps/konedrive\"");
    assert_eq!(exec_argument("/opt/$x/k"), "\"/opt/\\\\$x/k\"");
    assert_eq!(exec_argument("/opt/a\\b"), "\"/opt/a\\\\\\\\b\"");
    assert_eq!(exec_argument("/opt/100%/k"), "/opt/100%%/k");
}

fn autostart(dir: &tempfile::TempDir, program: &str) -> Autostart {
    Autostart {
        entry_path: dir.path().join("autostart/org.konedrive.KOneDrive.desktop"),
        program: program.into(),
        config: Konedriverc::at(dir.path().join("konedriverc")),
    }
}

fn exec_line(autostart: &Autostart) -> String {
    let entry = std::fs::read_to_string(&autostart.entry_path).unwrap();
    entry.lines().find(|line| line.starts_with("Exec=")).unwrap().to_owned()
}

#[test]
fn the_first_run_turns_it_on_once() {
    let dir = tempfile::tempdir().unwrap();
    let autostart = autostart(&dir, "/usr/bin/konedrive");
    autostart.apply_at_start().unwrap();
    assert!(autostart.enabled());
    assert_eq!(exec_line(&autostart), "Exec=/usr/bin/konedrive --background");
    autostart.set_enabled(false).unwrap();
    autostart.apply_at_start().unwrap();
    assert!(!autostart.enabled());
}

#[test]
fn the_entry_starts_the_program_it_was_given() {
    let dir = tempfile::tempdir().unwrap();
    let autostart = autostart(&dir, "/home/user/.local/bin/konedrive");
    autostart.set_enabled(true).unwrap();
    assert_eq!(exec_line(&autostart), "Exec=/home/user/.local/bin/konedrive --background");
}

#[test]
fn an_entry_is_retargeted_only_when_it_starts_another_program() {
    assert_eq!(retargeted(&entry("/usr/bin/konedrive"), "/usr/bin/konedrive"), None);
    let desktop_off = entry("/usr/bin/konedrive") + "Hidden=true\n";
    let moved = retargeted(&desktop_off, "/home/user/.local/bin/konedrive").unwrap();
    assert_eq!(moved, entry("/home/user/.local/bin/konedrive") + "Hidden=true\n");
    assert_eq!(retargeted("", "/usr/bin/konedrive"), Some(entry("/usr/bin/konedrive")));
}

#[test]
fn an_entry_without_exec_gets_one_and_keeps_the_rest() {
    let written = "[Desktop Entry]\nType=Application\nHidden=true\n";
    assert_eq!(
        retargeted(written, "/usr/bin/konedrive").unwrap(),
        "[Desktop Entry]\nExec=/usr/bin/konedrive --background\nType=Application\nHidden=true\n"
    );
}

#[test]
fn an_entry_for_another_program_is_written_again_for_this_one() {
    let dir = tempfile::tempdir().unwrap();
    autostart(&dir, "/usr/bin/konedrive").set_enabled(true).unwrap();
    let moved = autostart(&dir, "/home/user/.local/bin/konedrive");
    moved.apply_at_start().unwrap();
    assert_eq!(exec_line(&moved), "Exec=/home/user/.local/bin/konedrive --background");
    // Turned off, it stays off.
    moved.set_enabled(false).unwrap();
    autostart(&dir, "/usr/bin/konedrive").apply_at_start().unwrap();
    assert!(!moved.enabled());
}
