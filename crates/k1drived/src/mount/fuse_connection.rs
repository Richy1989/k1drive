//! The connection of a mount to the kernel, as the kernel numbers it; its abort; and the
//! take-off of its mount once it is aborted.
//!
//! **State owned:** none: the number is read from the mount when it is asked for.
//!
//! **Why the abort.** A program that still holds a file of the mount open keeps the session
//! alive, and with it the mount's parts and the store: fuser waits five seconds for the
//! connection to end, then leaves the session's thread running. Aborting the connection first
//! ends every request at once, and the session with them.
//!
//! **Its mount once aborted** stays over the folder, and every path in it fails with "not
//! connected": fuser takes off no mount whose connection is gone (cberner/fuser#703, #706), as
//! libfuse does not. The abort is ours, so the take-off is too
//! ([`FuseConnection::take_off_dead_mount`]).
//!
//! **Tested without a mount:** which line of the kernel's table is the connection's mount, and
//! what the table says after the take-off, a case each:
// test: a_connection_is_found_in_the_table_by_its_device_and_not_by_the_path
// test: a_dead_mount_the_table_lists_no_more_is_taken_off
// test: a_dead_mount_the_table_still_lists_is_told_with_what_fusermount3_said

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// What came of taking off the mount of a connection that was aborted
/// ([`FuseConnection::take_off_dead_mount`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DeadMount {
    /// The kernel's table lists no mount of the connection: there was none to take off.
    NotListed,
    /// Taken off: the table lists it no more.
    TakenOff,
    /// Still listed after `fusermount3 -u -z`, which said this.
    StillListed { said: String },
}

/// The kernel's table of this process's mounts, with each mount's device, as bytes: a path in
/// it is written as it is on disk, not always UTF-8. Empty when it cannot be read.
fn read_mountinfo() -> Vec<u8> {
    fs::read("/proc/self/mountinfo").unwrap_or_default()
}

/// The connection of one mount: its number, which is the minor number of the device the
/// kernel gives the mount (`/sys/fs/fuse/connections/<n>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FuseConnection {
    number: u32,
}

impl FuseConnection {
    /// The connection of the mount that lies over `folder` now. One whose number cannot be
    /// read is numbered 0, which is no mount's: its abort fails, and is said.
    pub(super) fn of_mount_at(folder: &Path) -> Self {
        FuseConnection { number: fs::metadata(folder).map_or(0, |metadata| libc::minor(metadata.dev())) }
    }

    /// The file the kernel aborts the connection through.
    fn abort_path(&self) -> PathBuf {
        PathBuf::from(format!("/sys/fs/fuse/connections/{}/abort", self.number))
    }

    /// Aborts the connection: every request of the mount ends with an error from now on.
    pub(super) fn abort(&self) -> io::Result<()> {
        fs::write(self.abort_path(), "1")
    }

    /// Whether `mountinfo`, the kernel's table of mounts (`/proc/self/mountinfo`), lists a
    /// mount of this connection: one whose device, the third field, is `0:<number>`. Pure.
    fn is_listed_in(&self, mountinfo: &[u8]) -> bool {
        let device = format!("0:{}", self.number);
        mountinfo.split(|&byte| byte == b'\n').any(|line| line.split(|&byte| byte == b' ').nth(2) == Some(device.as_bytes()))
    }

    /// What came of the take-off, by the table read after `fusermount3`, which said `said`.
    /// Pure.
    fn decide_dead_mount(&self, mountinfo_after: &[u8], said: String) -> DeadMount {
        if self.is_listed_in(mountinfo_after) {
            DeadMount::StillListed { said }
        } else {
            DeadMount::TakenOff
        }
    }

    /// Takes the mount of this connection, aborted, off `folder`: found in the kernel's table
    /// by its device, never by the path, which may hold another mount; then detached at once
    /// (`fusermount3 -u -z`, which takes off the mount on top of `folder`: nothing else is
    /// mounted there before the stop that calls this returns). What fusermount3 says is kept
    /// for the answer, not written out. Blocking, on the caller's thread. Called by
    /// `ItemMount::stop`.
    pub(super) fn take_off_dead_mount(&self, folder: &Path) -> DeadMount {
        if !self.is_listed_in(&read_mountinfo()) {
            return DeadMount::NotListed;
        }
        let said = match Command::new("fusermount3").arg("-u").arg("-z").arg(folder).output() {
            Ok(output) => {
                let text = String::from_utf8_lossy(&[output.stdout, output.stderr].concat()).trim().to_owned();
                if text.is_empty() {
                    output.status.to_string()
                } else {
                    text
                }
            }
            Err(error) => error.to_string(),
        };
        self.decide_dead_mount(&read_mountinfo(), said)
    }
}

#[cfg(test)]
mod tests;
