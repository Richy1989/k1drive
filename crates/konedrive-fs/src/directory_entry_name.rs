//! The name of a directory entry: what a text must be to name one entry of a directory, and
//! the beginning of the names konedrive keeps for itself in a folder. The listing, the sync
//! plan and the store of the items ask the rule here, each about the names it takes.

use std::ffi::OsStr;

/// Linux's limit on one name, in bytes (OneDrive's is 255
/// characters, and a Cyrillic character is two bytes).
pub const NAME_MAX: usize = 255;

/// The prefix of the daemon's own working names in a folder.
pub const RESERVED_PREFIX: &str = ".konedrive-";

/// Why a text cannot be the name of a directory entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectoryEntryNameProblem {
    /// The empty text.
    Empty,
    /// `.` or `..`: the directory itself or the one above it.
    DotOrDotDot,
    /// A `/`, which makes it a path.
    Slash,
    /// A NUL, which ends it for the kernel.
    Nul,
    /// More than [`NAME_MAX`] bytes.
    TooLong,
}

/// `Ok` when `name` can be the name of a directory entry here; otherwise the first problem, in
/// the order of [`DirectoryEntryNameProblem`]: the length is asked last, so that a long name
/// with a `/` is a path before it is too long.
pub fn check_directory_entry_name(name: &OsStr) -> Result<(), DirectoryEntryNameProblem> {
    let bytes = name.as_encoded_bytes();
    if bytes.is_empty() {
        Err(DirectoryEntryNameProblem::Empty)
    } else if bytes == b"." || bytes == b".." {
        Err(DirectoryEntryNameProblem::DotOrDotDot)
    } else if bytes.contains(&b'/') {
        Err(DirectoryEntryNameProblem::Slash)
    } else if bytes.contains(&0) {
        Err(DirectoryEntryNameProblem::Nul)
    } else if bytes.len() > NAME_MAX {
        Err(DirectoryEntryNameProblem::TooLong)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
