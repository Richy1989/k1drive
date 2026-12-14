//! The window's own settings: the `[General]` group of `konedriverc` in the config folder, as
//! KConfig writes it ([`Konedriverc`]). Other groups and keys in the file stay as they are.

use std::path::{Path, PathBuf};

pub const CURRENT_ACCOUNT: &str = "CurrentAccount";
pub const TRAY_ICON_PER_ACCOUNT: &str = "TrayIconPerAccount";
pub const SHOW_DOWNLOAD_PROGRESS: &str = "ShowDownloadProgress";
pub const SHOW_IN_PLACES: &str = "ShowInPlaces";
pub const START_AT_LOGIN: &str = "StartAtLogin";
pub const NOTIFIED_RELEASE: &str = "NotifiedRelease";
/// Where the window kept the check for a new version turned off, before the check became the
/// service's and could no longer be turned off: taken out as the window starts.
pub const CHECK_FOR_NEW_VERSIONS: &str = "CheckForNewVersions";

const GROUP: &str = "[General]";

/// The config folder: `$XDG_CONFIG_HOME`, else `~/.config`.
pub fn config_dir() -> PathBuf {
    match std::env::var_os("XDG_CONFIG_HOME").filter(|dir| Path::new(dir).is_absolute()) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"),
    }
}

/// A KConfig value as written in the file, read.
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('s') => out.push(' '),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// A value as KConfig writes it.
fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for (index, c) in value.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            ' ' if index == 0 => out.push_str("\\s"),
            c => out.push(c),
        }
    }
    if out.ends_with(' ') {
        out.pop();
        out.push_str("\\s");
    }
    out
}

/// The file `konedriverc`.
#[derive(Debug, Clone)]
pub struct Konedriverc {
    path: PathBuf,
}

impl Konedriverc {
    /// The user's: in the config folder.
    pub fn user() -> Self {
        Self::at(config_dir().join("konedriverc"))
    }

    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }

    /// The file's lines; none when there is no file.
    fn read_lines(&self) -> std::io::Result<Vec<String>> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => Ok(text.lines().map(str::to_owned).collect()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    fn lines(&self) -> Vec<String> {
        self.read_lines().unwrap_or_default()
    }

    /// The value of `key` in `[General]`.
    pub fn get(&self, key: &str) -> Option<String> {
        let mut in_group = false;
        for line in self.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                in_group = line == GROUP;
                continue;
            }
            if !in_group {
                continue;
            }
            if let Some((name, value)) = line.split_once('=') {
                if name.trim() == key {
                    return Some(unescape(value.trim_start()));
                }
            }
        }
        None
    }

    /// `key` as KConfig reads a boolean; `default` when it is not there or not one.
    pub fn bool(&self, key: &str, default: bool) -> bool {
        match self.get(key).map(|value| value.to_lowercase()) {
            Some(value) if ["true", "on", "yes", "1"].contains(&value.as_str()) => true,
            Some(value) if ["false", "off", "no", "0"].contains(&value.as_str()) => false,
            _ => default,
        }
    }

    /// Where `[General]` starts in `lines`, where it ends, and the line of `key` in it.
    fn find(lines: &[String], key: &str) -> Option<(usize, usize, Option<usize>)> {
        let start = lines.iter().position(|line| line.trim() == GROUP)?;
        let end = lines[start + 1..].iter().position(|line| line.trim().starts_with('[')).map_or(lines.len(), |at| start + 1 + at);
        let existing = (start + 1..end).find(|&index| lines[index].split_once('=').is_some_and(|(name, _)| name.trim() == key));
        Some((start, end, existing))
    }

    /// Writes `key` into `[General]`, the rest of the file as it was.
    /// A file that is there but cannot be read is not written: what else it holds would be lost.
    pub fn set(&self, key: &str, value: &str) -> std::io::Result<()> {
        let mut lines = self.read_lines()?;
        let entry = format!("{key}={}", escape(value));
        match Self::find(&lines, key) {
            None => {
                if lines.last().is_some_and(|line| !line.trim().is_empty()) {
                    lines.push(String::new());
                }
                lines.push(GROUP.to_owned());
                lines.push(entry);
            }
            Some((_, _, Some(index))) => lines[index] = entry,
            Some((start, end, None)) => {
                // After the group's last entry, before the blank lines that end it.
                let mut at = end;
                while at > start + 1 && lines[at - 1].trim().is_empty() {
                    at -= 1;
                }
                lines.insert(at, entry);
            }
        }
        self.write(lines)
    }

    /// Takes `key` out of `[General]`, the rest of the file as it was; a file without it is not
    /// written.
    pub fn remove(&self, key: &str) -> std::io::Result<()> {
        let mut lines = self.read_lines()?;
        let Some((_, _, Some(index))) = Self::find(&lines, key) else {
            return Ok(());
        };
        lines.remove(index);
        self.write(lines)
    }

    /// The file as `lines`.
    fn write(&self, lines: Vec<String>) -> std::io::Result<()> {
        let mut text = lines.join("\n");
        text.push('\n');
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Whole or not at all: written beside it, then put in its place.
        let temporary = self.path.with_extension("new");
        std::fs::write(&temporary, text)?;
        std::fs::rename(&temporary, &self.path)
    }

    pub fn set_bool(&self, key: &str, value: bool) -> std::io::Result<()> {
        self.set(key, if value { "true" } else { "false" })
    }
}

#[cfg(test)]
mod tests;
