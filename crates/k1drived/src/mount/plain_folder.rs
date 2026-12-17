//! The folder on disk, with no mount over it: its directories, which a file manager is told
//! to read again once the mount over it is gone ([`list_directories`]), and its giving back for
//! good, for the folder of an account that is gone ([`give_back_folder`]).

use std::fs;
use std::path::{Path, PathBuf};

use super::backing_directory::restore_write_bits;
use super::stale_mount::{is_mounted, unmount_stale_mount};

/// Gives `folder` back to its owner for good, as a Forget leaves it, once no daemon of this
/// configuration is to serve it again (the start's clean-up of an account that is gone,
/// `daemon/manager/unowned_tokens.rs`): a stale mount is taken off it, then the write bits are
/// given back to everything in it. Whether it is so: not while a mount still lies over it — a
/// daemon serves it — nor where a mode could not be set. Blocking: it walks the folder.
pub(crate) fn give_back_folder(folder: &Path) -> bool {
    unmount_stale_mount(folder);
    !is_mounted(folder) && restore_write_bits(folder)
}

/// The directories of the folder on disk, the folder first: what a file manager is told to
/// read again once the mount over it is gone.
pub fn list_directories(folder: &Path) -> Vec<PathBuf> {
    let mut found = vec![folder.to_owned()];
    let mut at = 0;
    while at < found.len() {
        let below = fs::read_dir(&found[at]).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|kind| kind.is_dir()));
        let below: Vec<PathBuf> = below.map(|e| e.path()).collect();
        found.extend(below);
        at += 1;
    }
    found
}

#[cfg(test)]
mod tests;
