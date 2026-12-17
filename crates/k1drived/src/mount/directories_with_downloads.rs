//! Which directories of the folder have a file being downloaded below them, at any depth:
//! what a folder's state attribute says `hydrating` by (`docs/design/desktop.md` §11.1).
//!
//! **State owned:** per directory, how many downloads run below it. Changed by the
//! downloader alone, through the guard one download holds ([`DownloadGuard`]): its
//! directories are counted when it begins and taken off when it is dropped — the
//! download's end, or the abort of its task. A directory whose count turned to or from 0
//! is announced (`ItemAnnouncement::MarksChanged`), so that whoever watches the folder
//! reads its state again. No I/O but the announcement.
//!
//! **Which directories:** those above the file when its download began, as the rows said
//! then; a file moved while it is downloaded leaves the count where it began, until the
//! download ends.
//!
//! **Answers for:** the mount's answer to the state of a directory
//! ([`is_downloading_below`](DirectoriesWithDownloads::is_downloading_below)).
//!
//! **Tested without the rest:**
// test: a_directory_has_a_download_below_while_one_of_its_downloads_is_held
// test: only_the_directories_whose_count_turned_to_or_from_0_are_announced

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use k1drive_tree::{ItemPlace, LocalItemId};

use super::item_announcements::ItemAnnouncement;
use super::item_inotify_bridge::ItemInotifyBridge;

/// A directory above a file, with the place the folder shows it at; the root has none.
pub(super) type DirectoryAbove = (LocalItemId, Option<ItemPlace>);

/// The directories with a download below them, of one mount.
pub(crate) struct DirectoriesWithDownloads {
    counts: Mutex<HashMap<LocalItemId, usize>>,
    /// Who is told of a directory whose count turned to or from 0.
    inotify_bridge: Arc<ItemInotifyBridge>,
}

impl DirectoriesWithDownloads {
    /// None yet. Made by the mount's build.
    pub(super) fn new(inotify_bridge: Arc<ItemInotifyBridge>) -> Self {
        Self { counts: Mutex::default(), inotify_bridge }
    }

    /// Whether a download runs below `directory`. Called for the state attribute of a
    /// directory.
    pub(super) fn is_downloading_below(&self, directory: LocalItemId) -> bool {
        crate::panic::lock(&self.counts).contains_key(&directory)
    }

    /// One more download runs below each of `directories`, until the guard it answers is
    /// dropped. Called by the download, once it knows the place of its file.
    pub(super) fn begin(self: &Arc<Self>, directories: Vec<DirectoryAbove>) -> DownloadGuard {
        let turned: Vec<&DirectoryAbove> = {
            let mut counts = crate::panic::lock(&self.counts);
            directories
                .iter()
                .filter(|(directory, _)| {
                    let count = counts.entry(*directory).or_default();
                    *count += 1;
                    *count == 1
                })
                .collect()
        };
        self.announce(turned);
        DownloadGuard { owner: Arc::clone(self), directories }
    }

    /// Each of `turned` that has a place is announced as a change of its own.
    fn announce(&self, turned: Vec<&DirectoryAbove>) {
        for (item, place) in turned {
            if let Some(place) = place {
                self.inotify_bridge.announce(vec![ItemAnnouncement::MarksChanged { item: *item, place: place.clone() }]);
            }
        }
    }
}

/// One download, counted below its directories while it is held.
pub(super) struct DownloadGuard {
    owner: Arc<DirectoriesWithDownloads>,
    directories: Vec<DirectoryAbove>,
}

impl Drop for DownloadGuard {
    fn drop(&mut self) {
        let turned: Vec<&DirectoryAbove> = {
            let mut counts = crate::panic::lock(&self.owner.counts);
            self.directories
                .iter()
                .filter(|(directory, _)| match counts.get_mut(directory) {
                    Some(count) if *count > 1 => {
                        *count -= 1;
                        false
                    }
                    Some(_) => counts.remove(directory).is_some(),
                    None => false,
                })
                .collect()
        };
        self.owner.announce(turned);
    }
}

#[cfg(test)]
mod tests;
