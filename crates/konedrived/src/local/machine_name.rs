//! The machine's name in the names of conflict copies (`docs/design/writes.md` §5), from the
//! configured name or the host's.
//!
//! **State owned:** none: pure functions.
//!
//! **Tested without the rest:**
// test: a_machine_name_is_cut_and_cleaned

/// The machine's name for conflict copies: the host name up to its first dot, with any
/// character a cloud name may not hold (`" * : < > ? / \ |`, and control characters)
/// replaced by `-`, at most 32 characters; `linux` when there is none.
pub(crate) fn machine_name(host: &str) -> String {
    let first = host.trim().split('.').next().unwrap_or_default();
    let cleaned: String = first
        .chars()
        .map(|c| if matches!(c, '"' | '*' | ':' | '<' | '>' | '?' | '/' | '\\' | '|') || c.is_control() { '-' } else { c })
        .take(32)
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        "linux".into()
    } else {
        cleaned.to_owned()
    }
}

/// [`machine_name`] of this host.
pub(crate) fn default_machine_name() -> String {
    machine_name(&std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default())
}

#[cfg(test)]
mod tests;
