//! What k1drive keeps on a file or a directory of a folder: its extended attributes
//! (`user.k1drive.*`) and its modes.

use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, RawFd};
use std::str::FromStr;
use std::time::SystemTime;

use nix::sys::stat::Mode;
use xattr::FileExt;

pub const XATTR_ITEM_ID: &str = "user.k1drive.item-id";
pub const XATTR_STATE: &str = "user.k1drive.state";
pub const XATTR_ROOT: &str = "user.k1drive.root";
/// On a OneDrive folder's root directory: the drive id of the account it shows. A folder
/// forgotten by one account is refused to another that is not the same drive.
pub const XATTR_DRIVE: &str = "user.k1drive.drive";
/// On a shortcut's directory in the backing directory: the folder shared with the account that it
/// shows, as `<drive id>/<folder id>`. The check at start writes it, and reads it in a store that was
/// lost (`docs/design/shared-folders.md` §3.3).
pub const XATTR_CLOUD_FILE_SYSTEM: &str = "user.k1drive.cloud-file-system";
pub const XATTR_CONTENT_TAG: &str = "user.k1drive.ctag";
pub const XATTR_PROGRESS: &str = "user.k1drive.progress";
/// "Always keep on this device": `"1"` on every item a pin holds for, its own or a
/// directory's above it, and `"partial"` instead on such a directory with an exception from
/// the pin below it. The mount answers it from the store's pins and writes nothing on disk;
/// the Dolphin plugin reads it by name (`docs/design/pinning.md` §2.2).
pub const XATTR_PIN: &str = "user.k1drive.pin";
/// On an item with a change waiting to go up: `pending`, `uploading` or `blocked`. The
/// mount answers it from the row and the plan and writes nothing on disk; Dolphin's
/// emblem plugin reads it as it reads the state (`docs/design/writes.md` §7).
pub const XATTR_SYNC: &str = "user.k1drive.sync";
/// On a shortcut's directory, a folder shared with the account: the account's access to it,
/// `write`, `read`, or `unknown` until read and for a share by a link anyone may open. The mount
/// answers it from the shortcut's state and writes nothing on disk; Dolphin's emblem plugin
/// reads it (`docs/design/shared-folders.md` §4).
pub const XATTR_SHARED: &str = "user.k1drive.shared";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    OnlineOnly,
    Hydrating,
    Hydrated,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OnlineOnly => "online-only",
            Self::Hydrating => "hydrating",
            Self::Hydrated => "hydrated",
        }
    }
}

impl FromStr for State {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, ()> {
        match value {
            "online-only" => Ok(Self::OnlineOnly),
            "hydrating" => Ok(Self::Hydrating),
            "hydrated" => Ok(Self::Hydrated),
            _ => Err(()),
        }
    }
}

/// Combines results from an operation and a mode restoration, ensuring both
/// errors are reported: if op() fails and restore also
/// fails, both failures are in the error message.
fn combine_op_and_restore_results<T>(
    op_result: io::Result<T>,
    restore_result: io::Result<()>,
    mode: u32,
) -> io::Result<T> {
    match (op_result, restore_result) {
        (Ok(value), Ok(())) => Ok(value),
        (Ok(_), Err(e)) => Err(io::Error::new(
            e.kind(),
            format!("the write succeeded, but the mode could not be put back to {mode:o}: {e}"),
        )),
        (Err(op_err), Ok(())) => Err(op_err),
        (Err(op_err), Err(restore_err)) => Err(io::Error::new(
            op_err.kind(),
            format!("{op_err}; and the mode could not be put back to {mode:o}: {restore_err}"),
        )),
    }
}

/// Runs `op` with the owner's write permission on `file`, putting the mode
/// back afterwards when it had to be lifted.
///
/// A `user.*` attribute can only be written by someone with write permission
/// on the inode — the owner included, however the descriptor was opened
/// (measured: the owner's `setfattr` on a `0444` file fails `EACCES`). While no
/// mount lies over the folder every file is `0444`, so every attribute the daemon
/// writes goes through here, and the window is that one call. A mode that cannot be
/// put back is an error even when `op` succeeded: the write bit would silently stay.
pub fn with_owner_write<T>(file: &File, op: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    use std::os::unix::fs::PermissionsExt;
    let mode = file.metadata()?.permissions().mode() & 0o7777;
    if mode & 0o200 != 0 {
        return op();
    }
    set_mode(file, mode | 0o200)?;
    let result = op();
    let restored = set_mode(file, mode);
    combine_op_and_restore_results(result, restored, mode)
}

fn set_mode(file: &File, mode: u32) -> io::Result<()> {
    nix::sys::stat::fchmod(file.as_fd(), Mode::from_bits_truncate(mode))?;
    Ok(())
}

fn set_xattr(file: &File, name: &str, value: &[u8]) -> io::Result<()> {
    with_owner_write(file, || file.set_xattr(name, value))
}

fn remove_xattr(file: &File, name: &str) -> io::Result<()> {
    with_owner_write(file, || match file.remove_xattr(name) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(libc::ENODATA) => Ok(()),
        Err(e) => Err(e),
    })
}

/// A descriptor somebody else owns, for the `xattr` crate, whose calls are on a trait that
/// only `File` has: a reader then needs no `File` of its own, and so no duplicate.
struct Lent<'a>(BorrowedFd<'a>);

impl AsRawFd for Lent<'_> {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

impl FileExt for Lent<'_> {}

/// Reads through the descriptor it is given and opens nothing.
fn read_xattr(file: &impl AsFd, name: &str) -> io::Result<Option<String>> {
    // `xattr::FileExt::get_xattr` already turns a missing attribute
    // (ENODATA/ENOATTR) into `Ok(None)` internally (see the `xattr` crate's
    // `extract_noattr`), so there is no ENODATA `Err` case left to match
    // here.
    match Lent(file.as_fd()).get_xattr(name) {
        Ok(Some(raw)) => Ok(Some(String::from_utf8_lossy(&raw).into_owned())),
        Ok(None) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Why `read_state` could not tell a test what state a file is in: a value it does not
/// know is `Corrupt`, not an absent attribute, so a wrong write is not read as none.
///
/// Only the tests read the state this way. The daemon reads a backing file's mark as
/// bytes, and the file is whole only when the mark says `hydrated`; the folder's mount
/// answers `user.k1drive.state` from the item's row.
#[cfg(test)]
#[derive(Debug, thiserror::Error)]
pub enum StateError {
    #[error("cannot read {XATTR_STATE}: {0}")]
    Io(#[from] io::Error),
    #[error("{XATTR_STATE} holds an unrecognised value {0:?}")]
    Corrupt(String),
}

/// `Ok(None)` means, and only means, that the attribute is absent — the file
/// carries no `user.k1drive.state` at all.
#[cfg(test)]
pub fn read_state(file: &impl AsFd) -> Result<Option<State>, StateError> {
    match read_xattr(file, XATTR_STATE)? {
        None => Ok(None),
        Some(value) => match value.parse() {
            Ok(state) => Ok(Some(state)),
            Err(()) => Err(StateError::Corrupt(value)),
        },
    }
}

pub fn write_state(file: &File, state: State) -> io::Result<()> {
    set_xattr(file, XATTR_STATE, state.as_str().as_bytes())
}

pub fn write_item_id(file: &File, item_id: &str) -> io::Result<()> {
    set_xattr(file, XATTR_ITEM_ID, item_id.as_bytes())
}

pub fn write_content_tag(file: &File, content_tag: &str) -> io::Result<()> {
    set_xattr(file, XATTR_CONTENT_TAG, content_tag.as_bytes())
}

/// Sets the file's times to `mtime`, which may be before 1970: `futimens` takes a negative
/// `tv_sec`, with `tv_nsec` counting forward from it.
pub fn set_mtime(file: &File, mtime: SystemTime) -> io::Result<()> {
    let too_far = |_| io::Error::new(io::ErrorKind::InvalidInput, "mtime out of range");
    let (seconds, nanos) = match mtime.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => (i64::try_from(after.as_secs()).map_err(too_far)?, after.subsec_nanos()),
        Err(before) => {
            let before = before.duration();
            let seconds = -i64::try_from(before.as_secs()).map_err(too_far)?;
            match before.subsec_nanos() {
                0 => (seconds, 0),
                nanos => (seconds - 1, 1_000_000_000 - nanos),
            }
        }
    };
    let spec = nix::sys::time::TimeSpec::new(seconds, nanos as i64);
    nix::sys::stat::futimens(file.as_fd(), &spec, &spec)?;
    Ok(())
}

/// How far an interrupted download got, durably: the content tag of the
/// version it was downloading and the bytes on disk that are known good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub content_tag: String,
    pub bytes: u64,
}

impl Progress {
    fn encode(&self) -> String {
        format!("{} {}", self.content_tag, self.bytes)
    }

    /// The count is the last word; a content tag may itself contain spaces.
    fn decode(value: &str) -> Option<Self> {
        let (content_tag, bytes) = value.rsplit_once(' ')?;
        if content_tag.is_empty() {
            return None;
        }
        Some(Self { content_tag: content_tag.to_owned(), bytes: bytes.parse().ok()? })
    }
}

/// `None` for an absent attribute and for one that does not parse — a
/// checkpoint that cannot be read is no checkpoint, and the download starts
/// from the beginning.
pub fn read_progress(file: &File) -> io::Result<Option<Progress>> {
    Ok(read_xattr(file, XATTR_PROGRESS)?.as_deref().and_then(Progress::decode))
}

pub fn write_progress(file: &File, progress: &Progress) -> io::Result<()> {
    set_xattr(file, XATTR_PROGRESS, progress.encode().as_bytes())
}

pub fn remove_progress(file: &File) -> io::Result<()> {
    remove_xattr(file, XATTR_PROGRESS)
}

#[cfg(test)]
mod tests;
