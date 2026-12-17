use super::*;

const SYSTEM: &str = "[Desktop Entry]\nType=Application\nName=K1Drive\nExec=k1drive --background\nIcon=io.github.kartas39.K1Drive\n";

/// The user's entry and the system's in `dir`; the system's written when `system`.
fn autostart(dir: &tempfile::TempDir, system: bool) -> Autostart {
    let system_entry = dir.path().join("xdg/autostart").join(ENTRY);
    if system {
        std::fs::create_dir_all(system_entry.parent().unwrap()).unwrap();
        std::fs::write(&system_entry, SYSTEM).unwrap();
    }
    Autostart { user_entry: dir.path().join("config/autostart").join(ENTRY), system_entries: vec![system_entry] }
}

/// The package's system entry starts K1Drive. Off writes the user's entry with `Hidden=true`
/// alone; on removes it again, and the system entry is the one started.
#[test]
fn the_switch_hides_the_system_entry_and_shows_it_again() {
    let dir = tempfile::tempdir().unwrap();
    let autostart = autostart(&dir, true);
    assert!(autostart.enabled());

    autostart.set_enabled(false).unwrap();
    assert!(!autostart.enabled());
    assert_eq!(std::fs::read_to_string(&autostart.user_entry).unwrap(), "[Desktop Entry]\nHidden=true\n");

    autostart.set_enabled(true).unwrap();
    assert!(autostart.enabled());
    assert!(!autostart.user_entry.exists());
}

/// The AppImage's user entry, which starts its program: off adds `Hidden=true` to it, on takes
/// it out, and the entry stays. An entry the desktop turned off with GNOME's key is off, and on
/// takes that key out too.
#[test]
fn a_user_entry_of_its_own_keeps_what_is_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let autostart = autostart(&dir, false);
    let own = "[Desktop Entry]\nType=Application\nExec=/home/u/.local/bin/k1drive --background\n";
    std::fs::create_dir_all(autostart.user_entry.parent().unwrap()).unwrap();
    std::fs::write(&autostart.user_entry, own).unwrap();
    assert!(autostart.enabled());

    autostart.set_enabled(false).unwrap();
    assert!(!autostart.enabled());
    assert_eq!(
        std::fs::read_to_string(&autostart.user_entry).unwrap(),
        "[Desktop Entry]\nHidden=true\nType=Application\nExec=/home/u/.local/bin/k1drive --background\n"
    );
    autostart.set_enabled(true).unwrap();
    assert_eq!(std::fs::read_to_string(&autostart.user_entry).unwrap(), own);

    std::fs::write(&autostart.user_entry, format!("{own}X-GNOME-Autostart-enabled=false\n")).unwrap();
    assert!(!autostart.enabled());
    autostart.set_enabled(true).unwrap();
    assert_eq!(std::fs::read_to_string(&autostart.user_entry).unwrap(), own);
}

/// With no entry anywhere, a build run by hand, it is off, and on is refused; off writes the
/// user's entry all the same.
#[test]
fn with_no_entry_it_is_off_and_cannot_be_turned_on() {
    let dir = tempfile::tempdir().unwrap();
    let autostart = autostart(&dir, false);
    assert!(!autostart.enabled());
    let refused = autostart.set_enabled(true).unwrap_err();
    assert!(refused.contains("no entry to start it at login"), "{refused}");
    autostart.set_enabled(false).unwrap();
    assert!(!autostart.enabled());
}
