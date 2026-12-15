//! The names OneDrive refuses (`docs/design/writes.md` §3), found before a request is spent
//! on them.
//!
//! A refused name is blocked and listed for the person to rename, as Windows does; nothing
//! is substituted. The service decides in the end — whatever this misses is refused with
//! `400` and blocked with the service's message — so the check stays conservative: it
//! blocks only what Microsoft's page names, never a guess.
//!
//! **State owned:** none: one pure function.
//!
//! **Tested without the rest:**
// test: names_onedrive_refuses_are_found_and_others_pass

use std::ffi::OsStr;

use konedrive_cloud::NameRefusal;

/// The characters no OneDrive name holds.
const FORBIDDEN: &[char] = &['"', '*', ':', '<', '>', '?', '\\', '|'];

/// Whether OneDrive refuses `name`, and why.
pub fn refuse_name(name: &OsStr) -> Option<NameRefusal> {
    let Some(name) = name.to_str() else {
        return Some(NameRefusal::NotUtf8);
    };
    if name.contains(FORBIDDEN) {
        return Some(NameRefusal::Characters);
    }
    if name.starts_with(' ') || name.ends_with(' ') {
        return Some(NameRefusal::Spaces);
    }
    let upper = name.to_ascii_uppercase();
    let device = |prefix: &str| upper.strip_prefix(prefix).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    if matches!(upper.as_str(), ".LOCK" | "CON" | "PRN" | "AUX" | "NUL" | "DESKTOP.INI")
        || device("COM")
        || device("LPT")
        || upper.contains("_VTI_")
        || name.starts_with("~$")
    {
        return Some(NameRefusal::Reserved);
    }
    None
}

#[cfg(test)]
mod tests;
