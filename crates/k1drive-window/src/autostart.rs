//! Start at login ([`Autostart`]): an XDG autostart entry named
//! `io.github.kartas39.K1Drive.desktop` starts K1Drive in the tray. The package `k1drive` puts
//! it in `/etc/xdg/autostart`, and the AppImage, which has no system file, in the user's
//! `autostart` folder, starting the program it installed (`packaging/appimage/AppRun`). The
//! switch is the user's entry of that name: one with `Hidden=true` turns the system's off, as the
//! desktop's own settings do (`docs/design/packaging.md`, "The window at login"). The window
//! writes no other entry.

use std::path::PathBuf;

use crate::window_settings;

/// The entry's name, in each autostart folder.
const ENTRY: &str = "io.github.kartas39.K1Drive.desktop";

/// The group a key of the entry is in.
const GROUP: &str = "[Desktop Entry]";

/// What the switch writes to turn the entry off.
const HIDDEN: &str = "Hidden=true";

/// Whether `line` turns the entry off: `Hidden=true`, or GNOME's own key set to false.
fn turns_off(line: &str) -> bool {
    matches!(line.trim(), HIDDEN | "X-GNOME-Autostart-enabled=false")
}

/// Whether `line` is a key of the switch's: `Hidden`, or GNOME's own, whatever its value.
fn is_switch(line: &str) -> bool {
    let key = line.split('=').next().unwrap_or_default().trim();
    key == "Hidden" || key == "X-GNOME-Autostart-enabled"
}

/// The entries of start at login: the user's, which takes the place of the system's of the same
/// name, and the system's, in the order the desktop looks for them.
pub struct Autostart {
    pub user_entry: PathBuf,
    pub system_entries: Vec<PathBuf>,
}

impl Autostart {
    /// The user's: `autostart/` of the config folder, and of each folder `$XDG_CONFIG_DIRS`
    /// names (`/etc/xdg` when it names none).
    pub fn user() -> Self {
        let dirs = std::env::var("XDG_CONFIG_DIRS").ok().filter(|dirs| !dirs.is_empty()).unwrap_or_else(|| "/etc/xdg".to_owned());
        Self {
            user_entry: window_settings::config_dir().join("autostart").join(ENTRY),
            system_entries: dirs.split(':').filter(|dir| dir.starts_with('/')).map(|dir| PathBuf::from(dir).join("autostart").join(ENTRY)).collect(),
        }
    }

    /// The entry the desktop starts at login: the user's when there is one, else the first
    /// system one; none when neither is there.
    fn entry_in_use(&self) -> Option<String> {
        std::iter::once(&self.user_entry).chain(&self.system_entries).find_map(|path| std::fs::read_to_string(path).ok())
    }

    /// Whether K1Drive starts at login: there is an entry, and it is not turned off.
    pub fn enabled(&self) -> bool {
        self.entry_in_use().is_some_and(|text| !text.lines().any(turns_off))
    }

    /// Turns the entry on or off; why not, when it could not. Off: the user's entry with
    /// `Hidden=true`, written beside what the desktop wrote in it. On: the switch's keys taken out
    /// of the user's entry, and the file removed when nothing else is in it, so that the system
    /// entry is the one started. Refused on when there is no entry to start: a build run where
    /// neither a package nor the AppImage put one.
    pub fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        let written = std::fs::read_to_string(&self.user_entry).ok();
        let kept: Vec<&str> = written.as_deref().unwrap_or_default().lines().filter(|line| !is_switch(line)).collect();
        if enabled {
            if written.is_some() {
                let empty = kept.iter().all(|line| line.trim().is_empty() || line.starts_with('#') || line.trim() == GROUP);
                if empty {
                    std::fs::remove_file(&self.user_entry).map_err(|error| format!("Could not remove {}: {error}", self.user_entry.display()))?;
                } else {
                    self.write(&lines(&kept))?;
                }
            }
            if self.entry_in_use().is_none() {
                return Err("This build of K1Drive has no entry to start it at login: its packages and the AppImage bring one.".to_owned());
            }
            return Ok(());
        }
        let mut text = String::new();
        let mut placed = false;
        for line in &kept {
            text.push_str(line);
            text.push('\n');
            if !placed && line.trim() == GROUP {
                text.push_str(HIDDEN);
                text.push('\n');
                placed = true;
            }
        }
        if !placed {
            text = format!("{GROUP}\n{HIDDEN}\n{text}");
        }
        self.write(&text)
    }

    /// The user's entry, as `text`: whole, or not at all.
    fn write(&self, text: &str) -> Result<(), String> {
        let path = &self.user_entry;
        let dir = path.parent().unwrap_or(path);
        std::fs::create_dir_all(dir).map_err(|_| format!("Could not create the folder {}.", dir.display()))?;
        let temporary = path.with_extension("new");
        std::fs::write(&temporary, text)
            .and_then(|()| std::fs::rename(&temporary, path))
            .map_err(|error| format!("Could not write {}: {error}", path.display()))
    }
}

/// `kept`, one line each.
fn lines(kept: &[&str]) -> String {
    kept.iter().map(|line| format!("{line}\n")).collect()
}

#[cfg(test)]
mod tests;
