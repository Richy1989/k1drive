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
//! **Which mount it is** ([`MountIdentity`]) is asked apart from the number, and never guessed: a
//! process that is to act in one mount alone compares it with the one of the directory it opened. A
//! directory that is no FUSE mount's root has none.
//!
//! **Tested without a mount:** which line of the kernel's table is the connection's mount, and
//! what the table says after the take-off, a case each:
// test: another_fuse_session_already_over_the_path_cannot_receive_announcements
// test: a_connection_is_found_in_the_table_by_its_device_and_not_by_the_path
// test: a_dead_mount_the_table_lists_no_more_is_taken_off
// test: a_dead_mount_the_table_still_lists_is_told_with_what_fusermount3_said
// test: only_the_root_of_a_fuse_mount_the_table_lists_has_an_identity
// test: an_ordinary_directory_and_a_path_with_nothing_have_no_identity
// test: an_identity_is_the_same_only_for_the_same_mount_on_the_same_device

use std::ffi::{CStr, CString};
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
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

/// What the kernel knows of `path`, or with none of the directory `at`, `asked` of it; no file
/// system is asked for it.
fn look_at(at: libc::c_int, path: &CStr, asked: libc::c_uint) -> io::Result<libc::statx> {
    // SAFETY: a system call that reads a path and writes into a value this function owns, for which
    // all zeros is one.
    let mut told: libc::statx = unsafe { std::mem::zeroed() };
    match unsafe { libc::statx(at, path.as_ptr(), libc::AT_EMPTY_PATH | libc::AT_STATX_DONT_SYNC, asked, &mut told) } {
        0 => Ok(told),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Asks `statx` for the mount's id that is given to no other mount until the computer is started
/// again (`STATX_MNT_ID_UNIQUE`, Linux 6.8).
const UNIQUE_MOUNT_ID: libc::c_uint = 0x4000;

/// The kernel's id of a mount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MountId {
    /// Never given to another.
    Unique(u64),
    /// From a kernel that has no other: another mount may get it once this one is gone.
    Reusable(u64),
}

/// Which FUSE mount a directory is the root of: the mount itself, and the device it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct MountIdentity {
    /// The device's major and minor number.
    device: (u32, u32),
    mount: MountId,
    session: u128,
}

impl MountIdentity {
    /// How many bytes [`to_bytes`](Self::to_bytes) makes.
    pub(super) const LENGTH: usize = 33;

    /// The FUSE mount that lies over `folder` now. `Err` where that is not known for certain:
    /// nothing is over it, another file system is, or the kernel does not say.
    pub(super) fn of_mount_at(folder: &Path, session: u128) -> io::Result<Self> {
        Self::read(libc::AT_FDCWD, &CString::new(folder.as_os_str().as_bytes())?, session)
    }

    /// The FUSE mount whose root the directory `folder` is, as [`of_mount_at`](Self::of_mount_at).
    pub(super) fn of_open_folder(self, folder: &OwnedFd) -> io::Result<Self> {
        Self::read(folder.as_raw_fd(), c"", self.session)
    }

    fn read(at: libc::c_int, path: &CStr, session: u128) -> io::Result<Self> {
        let mut told = look_at(at, path, UNIQUE_MOUNT_ID)?;
        let mount = match told.stx_mask & UNIQUE_MOUNT_ID != 0 {
            true => Some(MountId::Unique(told.stx_mnt_id)),
            false => {
                told = look_at(at, path, libc::STATX_MNT_ID)?;
                (told.stx_mask & libc::STATX_MNT_ID != 0).then_some(MountId::Reusable(told.stx_mnt_id))
            }
        };
        let is_root = told.stx_attributes_mask & told.stx_attributes & libc::STATX_ATTR_MOUNT_ROOT as u64 != 0;
        Self::decide((told.stx_dev_major, told.stx_dev_minor), mount, is_root, &read_mountinfo(), session)
    }

    /// The identity of a directory on `device` in `mount`, whose root it is or not, by `mountinfo`,
    /// the kernel's table of mounts. Pure.
    fn decide(device: (u32, u32), mount: Option<MountId>, is_root: bool, mountinfo: &[u8], session: u128) -> io::Result<Self> {
        match mount {
            Some(mount) if is_root && device.0 == 0 && device.1 != 0 && FuseConnection::find(session, mountinfo).number == device.1 => Ok(MountIdentity { device, mount, session }),
            _ => Err(io::Error::from_raw_os_error(libc::ENOTCONN)),
        }
    }

    /// As another process of this program reads it ([`from_bytes`](Self::from_bytes)).
    pub(super) fn to_bytes(self) -> [u8; Self::LENGTH] {
        let (kind, id) = match self.mount {
            MountId::Unique(id) => (1, id),
            MountId::Reusable(id) => (0, id),
        };
        let mut bytes = [kind; Self::LENGTH];
        bytes[1..5].copy_from_slice(&self.device.0.to_ne_bytes());
        bytes[5..9].copy_from_slice(&self.device.1.to_ne_bytes());
        bytes[9..17].copy_from_slice(&id.to_ne_bytes());
        bytes[17..].copy_from_slice(&self.session.to_ne_bytes());
        bytes
    }

    /// `None` for bytes that are no identity's.
    pub(super) fn from_bytes(bytes: &[u8; Self::LENGTH]) -> Option<Self> {
        let number = |from: usize| Some(u32::from_ne_bytes(bytes.get(from..from + 4)?.try_into().ok()?));
        let id = u64::from_ne_bytes(bytes[9..17].try_into().ok()?);
        let mount = match bytes[0] {
            0 => MountId::Reusable(id),
            1 => MountId::Unique(id),
            _ => return None,
        };
        Some(MountIdentity { device: (number(1)?, number(5)?), mount, session: u128::from_ne_bytes(bytes[17..].try_into().ok()?) })
    }
}

/// The connection of one mount: its number, which is the minor number of the device the
/// kernel gives the mount (`/sys/fs/fuse/connections/<n>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FuseConnection {
    number: u32,
}

impl FuseConnection {
    /// The source name given to FUSE before the mount is made. A replacement at the same
    /// path can have the same type and even reuse a device and mount id.
    pub(super) fn source(session: u128) -> String {
        format!("k1drive-{session:032x}")
    }

    /// Find our connection without making any call through the mount.
    pub(super) fn for_session(session: u128) -> Self {
        Self::find(session, &read_mountinfo())
    }

    /// Zero if the table cannot identify exactly one device for this session. Pure.
    fn find(session: u128, table: &[u8]) -> Self {
        let source = Self::source(session);
        let mut number = 0;
        for line in table.split(|&byte| byte == b'\n') {
            let mut fields = line.split(|&byte| byte == b' ');
            let Some(device) = fields.nth(2) else { continue };
            let mut tail = fields.skip(3).skip_while(|field| *field != b"-");
            if !matches!(tail.nth(1), Some(b"fuse.k1drive" | b"fuse")) || tail.next() != Some(source.as_bytes()) {
                continue;
            }
            let minor = device.strip_prefix(b"0:").and_then(|n| std::str::from_utf8(n).ok()).and_then(|n| n.parse::<u32>().ok());
            match minor {
                Some(n) if n != 0 && (number == 0 || number == n) => number = n,
                _ => return Self { number: 0 },
            }
        }
        Self { number }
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
