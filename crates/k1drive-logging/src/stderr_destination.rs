//! Where the standard error of the process leads ([`StderrDestination`]): the journal's stream, a
//! terminal, or anything else. Decided from what the process was given, with no file descriptor
//! and no environment read here ([`stderr_destination`]); `init` reads them.
//!
//! systemd names the journal's stream it connects in `JOURNAL_STREAM`, as `<device>:<inode>`
//! (`systemd.exec(5)`). A process started in a terminal inherits the variable from its terminal
//! emulator's unit while its standard error is the terminal, so the variable alone proves
//! nothing: the standard error is the journal only when its device and inode are those.
//!
//! **Tested without the rest:**
// test: the_journals_stream_is_the_journal
// test: a_variable_of_another_stream_is_not_the_journal
// test: no_variable_is_not_the_journal
// test: a_terminal_is_a_terminal
// test: a_file_is_other

use std::ffi::OsStr;

/// Where the standard error leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StderrDestination {
    /// The journal's stream that systemd connected: journald reads the `<N>` a line starts with
    /// as its priority, and keeps the time itself.
    Journal,
    /// A terminal: a person reads it as it comes, in colour.
    Terminal,
    /// A file, a pipe, a container's log: written as for a terminal, with no colour.
    Other,
}

/// The device and the inode of an open file, as `fstat` gives them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceAndInode {
    pub device: u64,
    pub inode: u64,
}

/// Where the standard error leads: `journal_stream` is `JOURNAL_STREAM`, `stderr` the device and
/// inode of file descriptor 2 (none when it cannot be read: it is closed), `stderr_is_terminal`
/// whether that descriptor is a terminal.
pub fn stderr_destination(journal_stream: Option<&OsStr>, stderr: Option<DeviceAndInode>, stderr_is_terminal: bool) -> StderrDestination {
    if stderr.is_some_and(|stderr| journal_stream.and_then(stream_of) == Some(stderr)) {
        StderrDestination::Journal
    } else if stderr_is_terminal {
        StderrDestination::Terminal
    } else {
        StderrDestination::Other
    }
}

/// The stream `JOURNAL_STREAM` names: two decimal numbers, `<device>:<inode>`.
fn stream_of(journal_stream: &OsStr) -> Option<DeviceAndInode> {
    let (device, inode) = journal_stream.to_str()?.split_once(':')?;
    Some(DeviceAndInode { device: device.parse().ok()?, inode: inode.parse().ok()? })
}

#[cfg(test)]
mod tests;
