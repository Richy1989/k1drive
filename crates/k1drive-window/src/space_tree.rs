//! What the Space page knows of one directory of the folder: the service's breakdown of it
//! (`Files.SpaceBreakdown`) as a tree of items ([`SpaceTree`]), and at the folder itself, beside
//! its files, what else of the quota is used ([`QuotaParts`]).

use k1drive_dbus::rows::{self, SpaceUsage, SPACE_DIRECTORY, SPACE_SMALLER_ITEMS};
use k1drive_text::CloudService;

use crate::quota_parts::QuotaParts;

/// The directory shown: the first item of a tree.
pub const SHOWN: usize = 0;

/// What an item of the tree is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceItemKind {
    File,
    Directory,
    /// The items of a directory too small to be shown one by one: how many there are.
    SmallerItems { items: u64 },
    /// What of the quota is not the folder's files: on the folder itself only.
    RecycleBin,
    OtherServices,
    VersionsAndOther,
}

impl SpaceItemKind {
    /// What the quota counts beyond the files: nothing of it is on this device, and it is in
    /// no folder to open.
    pub fn is_quota_part(self) -> bool {
        matches!(self, Self::RecycleBin | Self::OtherServices | Self::VersionsAndOther)
    }
}

/// One item of a [`SpaceTree`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceItem {
    /// Its name; for a part of the quota, what the window calls it.
    pub name: String,
    pub kind: SpaceItemKind,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub usage: SpaceUsage,
}

/// One directory of the folder, its items, theirs, down to the levels the service sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceTree {
    /// The directory, by its names below the folder; empty for the folder itself.
    pub directory: Vec<String>,
    /// The directory at [`SHOWN`], each other item after the one it is in.
    pub items: Vec<SpaceItem>,
}

impl SpaceTree {
    /// The tree of `breakdown`, the answer for `directory`, whose own name is `name`. The
    /// folder itself has `parts` beside its files, named as `service` calls them.
    pub fn of(directory: Vec<String>, name: String, breakdown: rows::SpaceBreakdown, parts: QuotaParts, service: CloudService) -> Self {
        let shown = SpaceItem { name, kind: SpaceItemKind::Directory, parent: None, children: Vec::new(), usage: breakdown.usage };
        let mut items = vec![shown];
        for entry in breakdown.entries {
            // An entry's parent counts the entries from 1 and is 0 for the directory: the
            // place of the item it is in.
            let parent = (entry.parent as usize).min(items.len() - 1);
            let kind = match entry.kind.as_str() {
                SPACE_DIRECTORY => SpaceItemKind::Directory,
                SPACE_SMALLER_ITEMS => SpaceItemKind::SmallerItems { items: entry.items },
                _ => SpaceItemKind::File,
            };
            items.push(SpaceItem { name: entry.name, kind, parent: Some(parent), children: Vec::new(), usage: entry.usage });
            let at = items.len() - 1;
            items[parent].children.push(at);
        }
        let mut tree = Self { directory, items };
        if tree.directory.is_empty() {
            tree.add_quota_parts(parts, service);
        }
        tree
    }

    fn add_quota_parts(&mut self, parts: QuotaParts, service: CloudService) {
        let recycle_bin = match service {
            CloudService::OneDrive => "Recycle bin",
            CloudService::GoogleDrive => "Trash",
        };
        let named = [
            (recycle_bin, SpaceItemKind::RecycleBin, parts.recycle_bin),
            ("Gmail and Google Photos", SpaceItemKind::OtherServices, parts.other_services),
            ("Versions and other", SpaceItemKind::VersionsAndOther, parts.versions_and_other),
        ];
        for (name, kind, bytes) in named {
            if bytes == 0 {
                continue;
            }
            let usage = SpaceUsage { cloud_bytes: bytes, ..SpaceUsage::default() };
            self.items.push(SpaceItem { name: name.to_owned(), kind, parent: Some(SHOWN), children: Vec::new(), usage });
            let at = self.items.len() - 1;
            self.items[SHOWN].children.push(at);
            self.items[SHOWN].usage.cloud_bytes += bytes;
        }
    }

    /// The names of `item` below the folder: the directory's, then the item's below it.
    pub fn names_of(&self, item: usize) -> Vec<String> {
        let mut below = Vec::new();
        let mut next = Some(item);
        while let Some(at) = next.filter(|at| *at != SHOWN) {
            below.push(self.items[at].name.clone());
            next = self.items[at].parent;
        }
        below.reverse();
        let mut names = self.directory.clone();
        names.extend(below);
        names
    }

    /// The names of `item` as a path to open it, keep it or free it by; none for what is no file
    /// or folder. None, too, when a name of it has U+FFFD, which the service puts for what is not
    /// UTF-8: the text is then not the item's name, and may be that of another item beside it.
    pub fn find_path_names(&self, item: usize) -> Option<Vec<String>> {
        if !matches!(self.items[item].kind, SpaceItemKind::File | SpaceItemKind::Directory) {
            return None;
        }
        let names = self.names_of(item);
        (!names.iter().any(|name| name.contains(char::REPLACEMENT_CHARACTER))).then_some(names)
    }

    /// The item of this tree that has `names` below the folder and is a `kind`.
    pub fn find(&self, names: &[String], kind: SpaceItemKind) -> Option<usize> {
        (0..self.items.len()).find(|&item| self.items[item].kind == kind && self.names_of(item) == names)
    }
}

#[cfg(test)]
mod tests;
