//! The walk over the places of the folder ([`PlaceWalk`]): each directory's places, a
//! level of directories at a time, a directory before what is in it; at each place the one
//! decision ([`decide_finding`]) of what the rows say there and what the disk has there,
//! and its finding written.
//!
//! A place is a directory and a name. What is decided of it comes from that place alone:
//! the row the folder shows there, the entry the backing directory has there. No row is
//! looked for by a mark, and no entry by a row: of a mark the walk asks only whether the
//! id is the one of the row at that very place, and otherwise whether any row has it, and
//! whether more than one entry carries it — an id that several entries carry binds none
//! of them: each is a new item of the user's own.
//!
//! **State owned:** the directories still to be gone through, the cloud item ids the
//! walk itself bound, and what was found and left so far.
//!
//! **The order of the writes** needs no search, because no row is moved. At a place: a row
//! that leaves the folder leaves first, with what the rows say is below it, deepest first;
//! then the entry there, when no row has the place now, is made a new item; and what is in
//! a directory is gone through after the directory's own place. So a parent's row is
//! there before its child's is made, and a name is free before it is taken.
//!
//! **What is left as it is:** a directory that was not read, with every row the folder
//! shows in it and below it; the row at a name that could not be looked at; the rows and
//! the places a place change that stands on record names. Each is held and said, and
//! nothing else is held for them.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use k1drive_tree::{CloudFileSystems, CloudItemReference, ContentPresence, DriveId, Item, ItemKind, LocalItemId};

use super::backing_directory_contents::{BackingDirectoryContents, BackingDirectoryEntry, EntryIndex};
use super::disk_finding::{compare_content, decide_finding, decide_finding_without_place, ContentComparison, DiskFinding, EntryMark, ItemBinding, PlaceEntry, PlaceRow, UnresolvedReason, WriterAtStop};
use super::item_rows::ItemRows;
use super::mark_change::{decide_mark_change, EntryOwner, MarkChange};
use super::row_writer::{tell_made_content, RowWriter};
use super::standing_place_changes::StandingPlaceChanges;
use super::DiskFindings;
use crate::mount::backing_directory::BackingDirectory;

/// Where a directory of the rows is on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiskDirectory {
    /// The backing directory itself.
    Root,
    Entry(EntryIndex),
    /// A directory of the cloud that has none on disk: nothing is at any place in it.
    NotOnDisk,
}

/// A directory whose places are still to be gone through.
struct DirectoryVisit {
    item: LocalItemId,
    disk: DiskDirectory,
    /// Relative to the backing directory.
    path: PathBuf,
    /// The drive of the nearest directory of the cloud from this one up, or the folder's
    /// own: the drive an entry in it is bound in when its mark names an id no row has.
    drive: DriveId,
}

/// What the rows say of the place of `row`.
fn tell_place_row(row: &Item) -> PlaceRow {
    let binding = tell_binding(row);
    match row.kind {
        ItemKind::File => PlaceRow::File { binding, content_presence: row.content_presence, writer: tell_writer_at_stop(row) },
        ItemKind::Directory => PlaceRow::Directory { binding },
    }
}

/// Whether a writer held the file of `row` open when the daemon stopped: only a last
/// close takes the content of before the write from a row.
fn tell_writer_at_stop(row: &Item) -> WriterAtStop {
    match row.content_before_write {
        Some(_) => WriterAtStop::Open,
        None => WriterAtStop::Closed,
    }
}

fn tell_binding(row: &Item) -> ItemBinding {
    if row.cloud_item.is_some() {
        ItemBinding::Bound
    } else {
        ItemBinding::Unbound
    }
}

pub(super) struct PlaceWalk<'a, 'store> {
    /// The marks of an entry are written and taken off through it.
    backing_directory: &'a BackingDirectory,
    /// The drive of the folder.
    drive_id: &'a DriveId,
    /// The cloud file systems of the account, as the store has them when the check begins.
    file_systems: &'a CloudFileSystems,
    rows: &'a ItemRows,
    contents: &'a BackingDirectoryContents,
    standing_place_changes: &'a StandingPlaceChanges,
    writer: RowWriter<'a, 'store>,
    /// The cloud item ids this walk bound an entry to: a row has each of them now.
    bound_cloud_ids: HashSet<String>,
    outcome: DiskFindings,
}

impl<'a, 'store> PlaceWalk<'a, 'store> {
    pub(super) fn new(
        backing_directory: &'a BackingDirectory,
        drive_id: &'a DriveId,
        file_systems: &'a CloudFileSystems,
        rows: &'a ItemRows,
        contents: &'a BackingDirectoryContents,
        standing_place_changes: &'a StandingPlaceChanges,
        writer: RowWriter<'a, 'store>,
    ) -> Self {
        let unresolved = contents.list_unresolved().iter().chain(standing_place_changes.list_unresolved()).cloned().collect();
        let outcome = DiskFindings::begin(unresolved, contents.has_unread_part() || !standing_place_changes.is_settled());
        PlaceWalk { backing_directory, drive_id, file_systems, rows, contents, standing_place_changes, writer, bound_cloud_ids: HashSet::new(), outcome }
    }

    /// Goes through every place, writes what is found, and answers how many of each
    /// finding were written and what was left.
    pub(super) fn walk(mut self) -> DiskFindings {
        let mut level = vec![DirectoryVisit { item: LocalItemId::ROOT, disk: DiskDirectory::Root, path: PathBuf::new(), drive: self.drive_id.clone() }];
        while !level.is_empty() {
            let mut next_level = Vec::new();
            for directory in &level {
                self.visit(directory, &mut next_level);
            }
            level = next_level;
        }
        self.outcome.finish()
    }

    /// Goes through the places of one directory: every name the rows show in it or the
    /// disk has in it, by name.
    fn visit(&mut self, directory: &DirectoryVisit, next_level: &mut Vec<DirectoryVisit>) {
        let on_disk = match directory.disk {
            DiskDirectory::Root => Some(None),
            DiskDirectory::Entry(entry) => Some(Some(entry)),
            DiskDirectory::NotOnDisk => None,
        };
        // What is in a directory that was not read is not known: every row in it and below
        // it is left as it is, by the directory's own row.
        if on_disk.is_some_and(|on_disk| self.contents.is_unread(on_disk)) {
            self.outcome.hold(directory.item);
            return;
        }
        let (rows, contents) = (self.rows, self.contents);
        let mut places: BTreeMap<&OsStr, (Option<&Item>, Option<EntryIndex>)> = BTreeMap::new();
        for row in rows.list_inside(directory.item) {
            let Some(place) = row.local.as_ref().and_then(|local| local.place.as_ref()) else { continue };
            places.entry(place.name.as_os_str()).or_default().0 = Some(row);
        }
        for entry in on_disk.map_or(0..0, |on_disk| contents.list_inside(on_disk)) {
            places.entry(contents.entry(entry).name.as_os_str()).or_default().1 = Some(entry);
        }
        for (name, (row, entry)) in places {
            // A place that could not be looked at, or that a place change on record names:
            // the row there is left as it is, and what is below it with it.
            let is_not_looked_at = on_disk.is_some_and(|on_disk| contents.has_unknown_name(on_disk, name));
            let is_named_by_record = self.standing_place_changes.names_place(directory.item, name) || row.is_some_and(|row| self.standing_place_changes.names_item(row.local_item_id));
            if is_not_looked_at || is_named_by_record {
                if let Some(row) = row {
                    self.outcome.hold(row.local_item_id);
                }
                continue;
            }
            self.decide_place(directory, name, row, entry, next_level);
        }
    }

    /// Decides one place and writes its finding.
    fn decide_place(&mut self, directory: &DirectoryVisit, name: &OsStr, row: Option<&'a Item>, entry: Option<EntryIndex>, next_level: &mut Vec<DirectoryVisit>) {
        let path = directory.path.join(name);
        let Some(row) = row else {
            if let Some(entry) = entry {
                self.make_item(directory, entry, path, next_level);
            }
            return;
        };
        let place_entry = entry.map_or(PlaceEntry::Nothing, |entry| self.tell_place_entry(Some(row), self.contents.entry(entry)));
        let finding = decide_finding(tell_place_row(row), place_entry);
        match (finding, row.kind, entry) {
            // Nothing of the item is at its place, or an entry of the other kind is: the
            // row leaves, and what is there is an entry no row has.
            (DiskFinding::NotShownAnyMore | DiskFinding::Removed, _, _) => match (self.take_from_folder(row, finding, &path), entry) {
                (true, Some(entry)) => self.make_item(directory, entry, path, next_level),
                (false, Some(_)) => self.outcome.leave(path, UnresolvedReason::Blocked),
                (_, None) => {}
            },
            (_, ItemKind::File, Some(entry)) => self.write_file(row, entry, finding, &path),
            (_, ItemKind::File, None) => self.outcome.add(finding),
            (_, ItemKind::Directory, entry) => {
                self.outcome.add(finding);
                if let Some(entry) = entry {
                    self.change_marks(row, self.contents.entry(entry), &path);
                }
                // A shortcut's directory says which folder it shows, for a lost store.
                let shared = self.file_systems.find_shown_at(row.local_item_id);
                if let (Some(shared), Some(_)) = (shared, entry) {
                    self.mark_shared_folder(&path, &shared.folder);
                }
                let contents = shared.map(|shared| &shared.folder).or(row.cloud_item.as_ref());
                let drive = contents.map_or(&directory.drive, |reference| &reference.drive_id).clone();
                next_level.push(DirectoryVisit { item: row.local_item_id, disk: entry.map_or(DiskDirectory::NotOnDisk, DiskDirectory::Entry), path, drive });
            }
        }
    }

    /// What the disk has at a place, for the decision: `row` is the row at that place.
    fn tell_place_entry(&self, row: Option<&Item>, entry: &BackingDirectoryEntry) -> PlaceEntry {
        let mark = self.tell_mark(row, entry);
        match entry.kind {
            ItemKind::Directory => PlaceEntry::Directory { mark },
            ItemKind::File => {
                let row_content = row.and_then(|row| row.local.as_ref()).and_then(|local| local.content.as_ref());
                let comparison = row_content.map_or(ContentComparison::Different, |content| compare_content(content, &entry.file, entry.links));
                PlaceEntry::File { mark, wholeness: entry.wholeness, comparison }
            }
        }
    }

    /// Whose the id is that `entry` is marked with, as far as its own place tells: the one
    /// of `row`, the row at its place; of no row; or of some row.
    fn tell_mark(&self, row: Option<&Item>, entry: &BackingDirectoryEntry) -> EntryMark {
        let Some(cloud_id) = entry.cloud_id.as_deref() else { return EntryMark::Unmarked };
        let is_of_row_at_place = row.and_then(|row| row.cloud_item.as_ref()).is_some_and(|reference| reference.item_id.as_str() == cloud_id);
        if is_of_row_at_place {
            EntryMark::OfRowAtPlace
        } else if self.rows.has_cloud_id(cloud_id) || self.bound_cloud_ids.contains(cloud_id) {
            EntryMark::OfAnotherRow
        } else if self.contents.count_entries_marked(cloud_id) > 1 {
            EntryMark::OfSeveralEntries
        } else {
            EntryMark::OfNoRow
        }
    }

    /// The file `entry` is the item of `row`: what was found of its content is written,
    /// and then its marks.
    fn write_file(&mut self, row: &Item, entry: EntryIndex, finding: DiskFinding, path: &Path) {
        let entry = self.contents.entry(entry);
        let (was_open_for_writing, was_on_disk) = (row.content_before_write.is_some(), row.content_presence == ContentPresence::OnDisk);
        if let Err(reason) = self.writer.write_content(row.local_item_id, finding, &entry.file, was_open_for_writing, was_on_disk) {
            self.outcome.leave(path.to_owned(), reason);
            self.outcome.hold(row.local_item_id);
            return;
        }
        self.outcome.add(finding);
        // The row first: a mark says nothing of a content the row does not have yet.
        self.change_marks(row, entry, path);
    }

    /// The marks of `entry`, which is the own entry of the item of `row`.
    fn change_marks(&mut self, row: &Item, entry: &BackingDirectoryEntry, path: &Path) {
        let (owner, cloud_id) = match &row.cloud_item {
            Some(reference) => (EntryOwner::BoundRow, Some(reference.item_id.as_str())),
            None => (EntryOwner::UnboundRow, None),
        };
        self.write_mark_change(decide_mark_change(owner, self.tell_mark(Some(row), entry), entry.links), cloud_id, path);
    }

    /// Marks the shortcut's directory at `path` with `folder`, the shared folder it shows, where it
    /// is not marked so. A failed write leaves it as it is.
    fn mark_shared_folder(&self, path: &Path, folder: &CloudItemReference) {
        if self.backing_directory.read_shared_folder(path).as_ref() == Some(folder) {
            return;
        }
        if let Err(error) = self.backing_directory.mark_shared_folder(path, folder) {
            tracing::warn!("the directory {} of a folder shared with the account cannot be marked with that folder: {error}", path.display());
        }
    }

    /// The drive of what is in the directory at `path`, which was bound as `item` by its mark, in
    /// `drive`: that of the shared folder the directory is marked with, which is shown at it again
    /// (`ItemStore::show_shared_folder_by_mark`); else `drive`.
    fn take_shared_folder(&mut self, item: LocalItemId, path: &Path, drive: &DriveId) -> DriveId {
        let Some(folder) = self.backing_directory.read_shared_folder(path) else { return drive.clone() };
        match self.writer.show_shared_folder(item, &folder) {
            Ok(()) => folder.drive_id,
            Err(reason) => {
                self.outcome.leave(path.to_owned(), reason);
                drive.clone()
            }
        }
    }

    fn write_mark_change(&mut self, change: MarkChange, cloud_id: Option<&str>, path: &Path) {
        let written = match (change, cloud_id) {
            (MarkChange::Nothing, _) => Ok(()),
            (MarkChange::WriteId, Some(cloud_id)) => self.backing_directory.mark_with_cloud_id(path, cloud_id),
            (MarkChange::ReplaceWithId, Some(cloud_id)) => self.backing_directory.remove_cloud_marks(path).and_then(|()| self.backing_directory.mark_with_cloud_id(path, cloud_id)),
            (MarkChange::TakeOff, _) => self.backing_directory.remove_cloud_marks(path),
            // An id is written for an item that has one.
            (MarkChange::WriteId | MarkChange::ReplaceWithId, None) => Ok(()),
        };
        if let Err(e) = written {
            self.outcome.leave(path.to_owned(), UnresolvedReason::Unreadable(e.to_string()));
        }
    }

    /// The entry `entry`, at a place no row has, is a new item: of the user's own, or
    /// bound to the id of its mark when no row has that id.
    fn make_item(&mut self, directory: &DirectoryVisit, entry: EntryIndex, path: PathBuf, next_level: &mut Vec<DirectoryVisit>) {
        // A directory that was not read is left as it is, with no row: it is said already.
        if self.contents.is_unread(Some(entry)) {
            return;
        }
        let made = self.contents.entry(entry);
        let mark = self.tell_mark(None, made);
        let finding = decide_finding(PlaceRow::Nothing, self.tell_place_entry(None, made));
        let item = match self.writer.make(directory.item, made, tell_made_content(made, finding)) {
            Ok(item) => item,
            Err(reason) => return self.outcome.leave(path, reason),
        };
        let owner = match (finding, made.cloud_id.as_deref()) {
            (DiskFinding::MarkedWithoutRow, Some(cloud_id)) => {
                match self.writer.bind(item, &directory.drive, cloud_id) {
                    Ok(file_system) => {
                        self.bound_cloud_ids.insert(cloud_id.to_owned());
                        self.outcome.note_bound_by_mark(file_system);
                    }
                    // It stays an item of the user's own, and keeps its mark.
                    Err(reason) => self.outcome.leave(path.clone(), reason),
                }
                EntryOwner::NewItemBoundByMark
            }
            _ => EntryOwner::NewItem,
        };
        self.outcome.add(finding);
        self.write_mark_change(decide_mark_change(owner, mark, made.links), None, &path);
        if made.kind == ItemKind::Directory {
            let drive = match owner {
                EntryOwner::NewItemBoundByMark => self.take_shared_folder(item, &path, &directory.drive),
                _ => directory.drive.clone(),
            };
            next_level.push(DirectoryVisit { item, disk: DiskDirectory::Entry(entry), path, drive });
        }
    }

    /// The item of `row` leaves the folder as `finding` says, after everything the rows say
    /// is below it, deepest first: each as the decision of a row with no place finds it,
    /// an item of the cloud not shown any more and one cloud never had gone. Whether it
    /// left: a row below it that is left as it is, or whose write is refused, keeps it.
    fn take_from_folder(&mut self, row: &Item, finding: DiskFinding, path: &Path) -> bool {
        let mut is_empty = true;
        for inside in self.rows.list_inside(row.local_item_id) {
            let Some(place) = inside.local.as_ref().and_then(|local| local.place.as_ref()) else { continue };
            let inside_path = path.join(&place.name);
            if self.standing_place_changes.names_item(inside.local_item_id) || self.standing_place_changes.names_place(row.local_item_id, &place.name) {
                self.outcome.hold(inside.local_item_id);
                is_empty = false;
            } else if !self.take_from_folder(inside, decide_finding_without_place(tell_place_row(inside)), &inside_path) {
                is_empty = false;
            }
        }
        if !is_empty {
            self.outcome.leave(path.to_owned(), UnresolvedReason::Blocked);
            self.outcome.hold(row.local_item_id);
            return false;
        }
        match self.writer.take_from_folder(row.local_item_id, finding, tell_binding(row)) {
            Ok(()) => {
                self.outcome.add(finding);
                true
            }
            Err(reason) => {
                self.outcome.leave(path.to_owned(), reason);
                self.outcome.hold(row.local_item_id);
                false
            }
        }
    }
}
