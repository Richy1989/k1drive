//! Every change of a place in the backing directory, and every open of a backing file by
//! the path of a row: the one part through which the disk's names change and are read
//! while the mount is up.
//!
//! **State owned:** the count of place changes: raised when a change of the backing
//! directory's names begins — before the disk is touched, and for a content operation
//! that makes a backing file before its row is written — and raised again when it ended —
//! after its row was written and the disk has what the row says, or after it was undone.
//! Odd while one is under way. Raised by [`PlaceChange`], which only
//! [`PlaceChanges::begin`] hands out and which is the only thing that renames, makes,
//! links or sets aside an entry: a change of the disk's names that does not raise the
//! count cannot be written. Nothing else of `mount` calls `BackingDirectory`'s `rename`,
//! `make_*`, `land` or `remove_*`.
//!
//! **Answers for:**
//!
//! - *An open by path never gives a node another item's file.* The disk changes BEFORE
//!   the row (`docs/design/mount.md` §3.2), so a reader that reads a row, takes its path and opens it could
//!   meet one rename (a missing file) or two (another item's file). Every such reader
//!   goes through [`PlaceChanges::open_at_row_path`]: the count is read (and waited for
//!   while odd), then the row and its path in ONE read transaction, then the file is
//!   opened, then the count is read again; when it moved, what was opened is dropped and
//!   the whole is tried again. What is answered was opened at a moment at which the rows
//!   and the disk said the same of that path.
//! - *The retry ends.* After [`CROSSED_TRIES`] tries that a change crossed, the reader
//!   takes the lock `changes` for its next try, and [`PlaceChanges::begin`] takes that
//!   lock before it raises the count: the next change waits for one read and one open,
//!   and the reader's try cannot be crossed. Under a stream of changes (`tar x`, `rm -r`,
//!   a first listing's moves) a reader gets its file at the fourth try at the latest.
//! - *A stat never sleeps.* [`PlaceChanges::stat_at_row_path`] tries once more when the
//!   count moved and then answers `RowPathStat::Crossed`: a lookup or a getattr of a
//!   file on disk waits for no place change, and so for no job of the store behind one.
//!   A crossed stat costs the blocks of one answer.
//! - *One shape of "change a place, keep the undo, set aside"* for the mount's write
//!   operations, the steps towards the folder and the landing of a download: the name a
//!   set-aside entry gets, the directories made above a place and their marks, and
//!   nothing replaced that the rows do not say.
//!
//! **The names of entries set aside.** An entry is set aside under
//! `folder::disk::make_aside_entry_name` of its item, in the root: an entry no row says
//! (`is_rowless_entry_name`), which the mount hides. That name, in the root, is what the
//! caller's record of the change stores and what the check at start puts an entry back
//! from after a death. It is removed for good by [`PlaceChanges::discard`], after its
//! change ended; what is still there once the check at start has run — the leftover of
//! a failed discard — is removed by [`PlaceChanges::remove_aside_entries`], which the
//! mount's build calls AFTER the check and before the mount goes up. A
//! temporary name of an exchange is NOT one of them: it is a row's place, moved to by
//! [`PlaceChange::move_entry`] like any other, and the check reads it as that row's.
//!
//! **The record of a change is not this part's.** This part writes none and reads none.
//! A change that must be undone or finished after a death goes through
//! `RecordedPlaceChanges` (`recorded_place_changes`), which keeps its record in the store
//! in this order: the record written; [`PlaceChanges::begin`]; the disk, through the
//! place change; the row, written with the record's going in one transaction; the change
//! ended; [`PlaceChanges::discard`]. A death anywhere before the row leaves the record
//! and the disk as the record says it may be, the aside entry under its item's name in
//! the root among it.
//!
//! **The order of locks**, for everything of the mount over the rows. A later one may be
//! taken while an earlier is held, never the other way:
//!
//! 1. the folder's lease (the plan's task, around a step towards the folder);
//! 2. the folder's tree lock (each job of the write-operation thread; a step's commit);
//! 3. `changes`, this part's lock: taken by [`PlaceChanges::begin`] to raise the count
//!    (on the write-operation thread alone, so under 2) and let go at once; and taken by
//!    a reader for one whole try after its tries were crossed — a reader that holds none
//!    of 1 and 2, across one read closure (4) and one open;
//! 4. one job of the store's thread (`Store::call_blocking`), or one read closure of a
//!    reading connection — never holding 5;
//! 5. the leaf mutexes, each held for its own few lines and never across 1 to 4 nor
//!    across each other: `ItemHandles`, `RunningSteps`, `PublishedPlan`, `SendingHolds`
//!    (whose setters wake the plan after their own lock is let go), `SyncPlanWake`,
//!    `ItemDownloadStates`, the bridge's queue, the map of `ReadConnections`.
//!
//! A place change is open only inside one job of the write-operation thread, which waits
//! for the store by `call_blocking` and for nothing else: not for a mount thread, the
//! bridge or the kernel (announcements are queued after the end). [`open_at_row_path`]
//! is never called on the write-operation thread: with its own change open it would
//! sleep on itself. Both are asserted in debug builds by the thread's id, which this
//! part is given.
//!
//! [`open_at_row_path`]: PlaceChanges::open_at_row_path
//!
//! A read closure given to [`open_at_row_path`] may run under `changes` (its last try):
//! it reads through a reading connection and waits for nothing else — not for the tree
//! lock, nor for a job of the write-operation thread, which may itself be waiting for
//! `changes` in [`PlaceChanges::begin`] with the tree lock held.
//!
//! **Tested without the rest**, over a temporary backing directory:
// test: the_count_is_odd_from_the_begin_of_a_change_to_its_end
// test: a_reader_that_began_during_a_change_sleeps_until_its_end_and_is_woken
// test: a_reader_whose_open_was_crossed_by_a_change_tries_again_and_gets_the_file_of_the_row
// test: two_renames_between_a_readers_row_and_its_open_never_give_it_the_other_items_file
// test: after_three_crossed_tries_the_next_change_waits_for_the_readers_try
// test: a_stat_that_was_crossed_twice_answers_no_facts_and_does_not_sleep
// test: a_missing_file_at_a_moment_no_change_crossed_is_told_as_no_file
// test: a_move_to_a_place_held_on_disk_is_refused_and_replaces_nothing
// test: a_move_makes_the_directories_above_marked_and_its_undo_removes_those_it_made
// test: a_file_is_linked_under_its_name_with_nothing_replaced
// test: a_directory_made_where_one_is_on_disk_takes_it_and_marks_it_again
// test: the_entries_still_set_aside_after_the_check_are_removed_before_the_mount_goes_up
// test: an_entry_several_directories_down_is_set_aside_in_the_root_under_its_items_name
// test: a_temporary_name_is_moved_to_like_any_place_and_is_not_cleaned
// test: a_change_dropped_without_its_end_still_ends_the_count_and_wakes_the_sleepers
// test: readers_never_get_another_items_file_while_two_entries_are_renamed_back_and_forth
// test: a_file_is_opened_to_read
// test: a_stat_that_no_change_crossed_answers_the_facts_of_the_rows_file
// test: the_errno_and_the_trouble_of_an_open_are_told_per_case
// test: a_changer_that_panics_in_its_change_leaves_the_count_and_the_condition_usable
// test: a_reader_that_panics_under_the_lock_leaves_it_usable
// test: a_change_holds_the_lock_for_its_begin_alone_and_a_begin_waits_for_who_holds_it
// test: a_change_begun_off_the_write_operation_thread_is_a_fault
// test: an_open_by_a_rows_path_on_the_write_operation_thread_is_a_fault
// test: a_file_or_a_directory_is_made_with_the_directories_above_and_removed_by_its_undo
// test: an_entry_left_set_aside_by_a_failed_discard_gives_way_to_the_next_of_its_item
// test: a_move_over_what_is_not_on_disk_or_cannot_be_set_aside

use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, MutexGuard, PoisonError};

use k1drive_tree::{LocalItemId, CloudItemId, TreeError};
use nix::fcntl::{renameat2, RenameFlags, AT_FDCWD};

use super::backing_directory::{BackingDirectory, DiskMetadata, EntryKind};
use crate::folder::disk::{make_aside_entry_name, ASIDE_ENTRY_PREFIX};
use crate::sync_parts::step_outcome::{StepFailure, StepObstacle, StepTrouble};

/// After how many tries that a change crossed a reader takes `changes` for its next try.
pub(super) const CROSSED_TRIES: u32 = 3;

/// How a change of the backing directory is taken back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PlaceUndo {
    /// Nothing was changed on disk.
    Nothing,
    /// An entry was made or linked: it is removed again, with the directories made above
    /// it.
    RemoveMade { path: PathBuf, directories_made: Vec<PathBuf> },
    /// A directory that was on disk already was taken as the made one and marked: its
    /// mark is taken off again; the directory stays.
    UnmarkTaken { path: PathBuf },
    /// An entry was moved: back, and the directories made above the new place removed.
    MoveBack { from: PathBuf, to: PathBuf, directories_made: Vec<PathBuf> },
    /// An entry was moved over another, which was set aside first: the first back, the
    /// second put back under its name.
    MoveBackAndRestore { from: PathBuf, to: PathBuf, set_aside: PathBuf },
    /// An entry was set aside under its item's aside name: back under its name.
    Restore { set_aside: PathBuf, path: PathBuf },
    /// A directory that holds what no row says was left where it is, and the mark it
    /// carried taken off: the mark is put back.
    RestoreMark { path: PathBuf, mark: CloudItemId },
}

/// Why a change of the backing directory was not made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PlaceRefusal {
    /// The place is held on disk by what the rows do not say (`EEXIST` to a program; a
    /// step ends `StepObstacle::PlaceHeldOnDisk`).
    PlaceHeld { path: PathBuf },
    /// The disk refused: the errno.
    Disk { errno: i32, path: PathBuf },
    /// The disk refused (the errno), and the entry of `path` that was set aside for the
    /// change could not be put back: it is under its aside name, and its row says it is
    /// at `path`. The disk is NOT as it was. The caller keeps its record of the change,
    /// from which the check at start puts the entry back, and asks for the mount's
    /// take-down, as after an undo that failed.
    NotPutBack { errno: i32, path: PathBuf },
}

/// What a directory made above a place is marked with: the item id of its binding, for
/// each directory of the path that has one, the outermost first
/// (`ItemReader::find_path_with_marks`).
pub(crate) type DirectoryMarks = Vec<Option<CloudItemId>>;

/// Why an open at a row's path failed.
#[derive(Debug)]
pub(super) enum OpenAtRowError {
    /// The store failed under the read closure.
    Store(TreeError),
    /// The row says the path, and at a moment no change crossed the disk has nothing
    /// there: a row that says on disk over a missing file.
    NoFile { path: PathBuf },
    /// Any other error of the disk, at the path the row says.
    Disk { error: std::io::Error, path: PathBuf },
}

/// What one `stat` at a row's path answered, with the row where one was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RowPathStat<T> {
    /// `find_path` answered none: no row, or one with no path.
    NoRow,
    /// A place change was under way, or began between the read and the stat, at both
    /// tries: nothing is known of the disk. The row of the last try, when one was read
    /// (none while a change was under way throughout); it was read in one read
    /// transaction and is as good as any, only its path was not looked at.
    Crossed { row: Option<T> },
    /// At a moment no change crossed, the disk has no file and no directory at the path
    /// the row says.
    NothingOnDisk { row: T },
    /// What the disk says of the file or directory at the row's path, at a moment no
    /// change crossed.
    Facts { facts: DiskMetadata, row: T },
}

/// The errno a program gets for `error`: `EIO` for the store, the disk's own otherwise;
/// `ENOENT` for no file, which the open request first tries to mend
/// (`ItemFreeUp::mend_missing_copy`). Pure.
pub(super) fn decide_open_errno(error: &OpenAtRowError) -> i32 {
    match error {
        OpenAtRowError::Store(_) => libc::EIO,
        OpenAtRowError::NoFile { .. } => libc::ENOENT,
        OpenAtRowError::Disk { error, .. } => error.raw_os_error().unwrap_or(libc::EIO),
    }
}

/// What a step that opens a file by its row answers for `error`: no file is
/// `StepObstacle::BackingFileMissing`, anything else a failure. Pure.
pub(super) fn decide_open_trouble(error: &OpenAtRowError) -> StepTrouble {
    match error {
        OpenAtRowError::NoFile { .. } => StepTrouble::Obstacle(StepObstacle::BackingFileMissing),
        OpenAtRowError::Store(error) => StepTrouble::Failure(StepFailure::Store { detail: error.to_string() }),
        OpenAtRowError::Disk { error, path } => StepTrouble::Failure(StepFailure::Disk { errno: error.raw_os_error().unwrap_or(libc::EIO), path: path.clone() }),
    }
}

/// The place changes of one mount.
pub(crate) struct PlaceChanges {
    backing_directory: Arc<BackingDirectory>,
    count: AtomicU64,
    /// Lock 3 of the order: held by `begin` while it raises the count, and by a reader
    /// for one whole try after `CROSSED_TRIES` crossed ones; also what a reader that met a
    /// change under way sleeps under, with `ended` — it reads the count again under it
    /// before it waits, and an end notifies under it, so that no wake is lost.
    changes: std::sync::Mutex<()>,
    /// Told at every end of a place change.
    ended: std::sync::Condvar,
    /// The write-operation thread's id, for the two debug assertions.
    write_operation_thread_id: std::thread::ThreadId,
    /// How many readers sleep on `ended` now. Raised and lowered under `changes`, so a
    /// reader counted here has let `changes` go: nothing decides by it, a test waits for
    /// it in place of a sleep.
    sleeper_count: AtomicUsize,
}

/// One change of the backing directory's names, from before the disk is touched until its
/// row is written or it is undone. Dropping it ends it.
pub(crate) struct PlaceChange<'a> {
    place_changes: &'a PlaceChanges,
}

/// What is at a path that is to be set aside.
enum EntryToSetAside {
    Nothing,
    /// A file, or a directory with nothing in it: it is moved to its aside name.
    Movable,
    /// A directory that holds what no row says: it stays where it is.
    HeldDirectory,
}

fn to_refusal(error: &io::Error, path: &Path) -> PlaceRefusal {
    PlaceRefusal::Disk { errno: error.raw_os_error().unwrap_or(libc::EIO), path: path.to_owned() }
}

impl PlaceChanges {
    /// The place changes of `backing_directory`; none is under way. Made by the mount's
    /// build, after the write-operation thread, before anything that changes or opens by
    /// path.
    pub(super) fn new(backing_directory: Arc<BackingDirectory>, write_operation_thread_id: std::thread::ThreadId) -> Self {
        PlaceChanges { backing_directory, count: AtomicU64::new(0), changes: std::sync::Mutex::new(()), ended: std::sync::Condvar::new(), write_operation_thread_id, sleeper_count: AtomicUsize::new(0) }
    }

    /// Removes every entry of the root that is still set aside
    /// (`folder::disk::ASIDE_ENTRY_PREFIX`): what a failed discard left, and what a death
    /// left after its row was written. How many. Called by the mount's build AFTER the
    /// check at start, never before: a death between a set-aside and its row leaves the
    /// person's entry under its aside name, and the check puts it back from the record of
    /// the change; cleaning first would delete it. What the check did not put back no row
    /// says and no record asks for.
    pub(crate) fn remove_aside_entries(&self) -> std::io::Result<usize> {
        let mut removed = 0;
        for entry in self.backing_directory.read_directory(Path::new(""))? {
            let name = entry?.file_name();
            if name.as_bytes().starts_with(ASIDE_ENTRY_PREFIX.as_bytes()) {
                self.remove_aside_entry(Path::new(&name))?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// A place change begins: `changes` is taken, the count raised, `changes` let go; the
    /// count is odd from now until the answer is dropped. Called on the write-operation
    /// thread alone (asserted), under the tree lock, before the disk is touched — and by
    /// a content operation that makes a backing file, before its row is written; never
    /// while another is under way.
    pub(crate) fn begin(&self) -> PlaceChange<'_> {
        debug_assert_eq!(std::thread::current().id(), self.write_operation_thread_id, "a place change begins on the write-operation thread alone");
        let held = crate::panic::lock(&self.changes);
        debug_assert_eq!(self.count.load(Ordering::SeqCst) % 2, 0, "a place change begins while none is under way");
        self.count.fetch_add(1, Ordering::SeqCst);
        drop(held);
        PlaceChange { place_changes: self }
    }

    /// Opens to read the backing file at the path `find_path` answers, with what else it answers
    /// (the row, a content version), such that no place change came between the two:
    /// while a change is under way it sleeps on `ended`; then calls `find_path` — which
    /// reads the row and its path in ONE read closure (`ReadConnections::read` or
    /// `Store::read_items_blocking`) — opens, and tries again from the start when the
    /// count moved meanwhile. After `CROSSED_TRIES` crossed tries the next try holds
    /// `changes`, which no change can begin under: it is the last. `None` when
    /// `find_path` answers none. `OpenAtRowError::NoFile` when the disk has nothing there
    /// at a moment no change crossed.
    ///
    /// Called by every open of a backing file outside the write-operation thread: the open
    /// request's read branch, a read whose content landed since, `ItemContentFiles`.
    /// Never on the write-operation thread (asserted).
    pub(super) fn open_at_row_path<T>(&self, mut find_path: impl FnMut() -> Result<Option<(PathBuf, T)>, TreeError>) -> Result<Option<(File, T)>, OpenAtRowError> {
        debug_assert_ne!(std::thread::current().id(), self.write_operation_thread_id, "a backing file is opened by a row's path off the write-operation thread, which would sleep on its own change");
        let mut crossed_tries = 0;
        loop {
            // The last try holds `changes` from before its read until after its open: no
            // change begins under it.
            let (count, held) = match crossed_tries >= CROSSED_TRIES {
                true => {
                    let (count, held) = self.sleep_until_no_change(crate::panic::lock(&self.changes));
                    (count, Some(held))
                }
                false => (self.wait_for_no_change(), None),
            };
            let Some((path, row)) = find_path().map_err(OpenAtRowError::Store)? else { return Ok(None) };
            let opened = self.backing_directory.open_to_read(&path);
            if self.count.load(Ordering::SeqCst) != count {
                // A change began since the count was read: what was opened may be another
                // item's file, and a missing one may only have moved.
                crossed_tries += 1;
                continue;
            }
            drop(held);
            return match opened {
                Ok(file) => Ok(Some((file, row))),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Err(OpenAtRowError::NoFile { path }),
                Err(error) => Err(OpenAtRowError::Disk { error, path }),
            };
        }
    }

    /// One `stat` at the path `find_path` answers: the blocks a file takes on disk, a
    /// directory's time. It never sleeps: while a change is under way, or when the count
    /// moved between the read and the stat, it tries once more, and then answers
    /// `RowPathStat::Crossed` — no facts, which the attributes are made without, from the
    /// row it gives back when one was read. `find_path` is not called while a change is
    /// under way. May be called on any thread.
    pub(crate) fn stat_at_row_path<T>(&self, mut find_path: impl FnMut() -> Result<Option<(PathBuf, T)>, TreeError>) -> Result<RowPathStat<T>, TreeError> {
        let mut crossed_row = None;
        for _try in 0..2 {
            let count = self.count.load(Ordering::SeqCst);
            if count % 2 == 1 {
                // A change is under way. Not waited for: the other try comes at once.
                std::thread::yield_now();
                continue;
            }
            let Some((path, row)) = find_path()? else { return Ok(RowPathStat::NoRow) };
            let facts = self.read_facts(&path);
            if self.count.load(Ordering::SeqCst) == count {
                return Ok(match facts {
                    Some(facts) => RowPathStat::Facts { facts, row },
                    None => RowPathStat::NothingOnDisk { row },
                });
            }
            crossed_row = Some(row);
        }
        Ok(RowPathStat::Crossed { row: crossed_row })
    }

    /// The row was written and the change ended: removes for good what `undo` kept set
    /// aside. Outside every change: an aside name is no row's path, so no reader needs the
    /// count for it, and the unlink of a large file holds up no opener. A failure is
    /// logged and left for [`remove_aside_entries`](Self::remove_aside_entries). Whether
    /// nothing is set aside any more: a free-up counts by it what it freed.
    pub(crate) fn discard(&self, undo: PlaceUndo) -> bool {
        let (PlaceUndo::Restore { set_aside, .. } | PlaceUndo::MoveBackAndRestore { set_aside, .. }) = undo else { return true };
        match self.remove_aside_entry(&set_aside) {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!("cannot remove {} from the backing directory, which was set aside: {error}; it goes at the next start", set_aside.display());
                false
            }
        }
    }

    /// The count at a moment at which no change is under way: sleeps on `ended` while one
    /// is. `changes` is taken only to sleep.
    fn wait_for_no_change(&self) -> u64 {
        let count = self.count.load(Ordering::SeqCst);
        if count % 2 == 0 {
            return count;
        }
        self.sleep_until_no_change(crate::panic::lock(&self.changes)).0
    }

    /// Sleeps on `ended`, under `held`, until no change is under way: the count then, and
    /// the lock, still held. The count is read under the lock before each wait, and an
    /// end raises it and notifies under the lock: no wake is lost.
    fn sleep_until_no_change<'a>(&self, mut held: MutexGuard<'a, ()>) -> (u64, MutexGuard<'a, ()>) {
        loop {
            let count = self.count.load(Ordering::SeqCst);
            if count % 2 == 0 {
                return (count, held);
            }
            self.sleeper_count.fetch_add(1, Ordering::SeqCst);
            held = self.ended.wait(held).unwrap_or_else(PoisonError::into_inner);
            self.sleeper_count.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// What the disk says of the file or directory at `path`; `None` when nothing is
    /// there, and for what is neither.
    fn read_facts(&self, path: &Path) -> Option<DiskMetadata> {
        DiskMetadata::from_filesystem(&self.backing_directory.read_metadata(path)?)
    }

    fn is_directory(&self, path: &Path) -> bool {
        self.backing_directory.read_metadata(path).is_some_and(|metadata| metadata.is_dir())
    }

    /// Removes the entry at the aside name `aside`, with what is below it.
    fn remove_aside_entry(&self, aside: &Path) -> io::Result<()> {
        match self.is_directory(aside) {
            true => std::fs::remove_dir_all(self.backing_directory.resolve_path(aside)),
            false => self.backing_directory.remove_file(aside),
        }
    }

    /// Moves the entry at `from` to `to`, never over anything (`RENAME_NOREPLACE`).
    fn rename_without_replacing(&self, from: &Path, to: &Path) -> io::Result<()> {
        let (from, to) = (self.backing_directory.resolve_path(from), self.backing_directory.resolve_path(to));
        renameat2(AT_FDCWD, &from, AT_FDCWD, &to, RenameFlags::RENAME_NOREPLACE).map_err(io::Error::from)
    }

    /// Makes the directories above `path` that are not on disk, and marks each directory
    /// above `path` with the id `directory_marks` has for it. The directories it made, the
    /// outermost first. When it is refused, what it made is removed again.
    fn make_directories_above(&self, path: &Path, directory_marks: &DirectoryMarks) -> Result<Vec<PathBuf>, PlaceRefusal> {
        let mut directories_made = Vec::new();
        let mut directory = PathBuf::new();
        for (index, name) in path.parent().unwrap_or(Path::new("")).components().enumerate() {
            directory.push(name);
            let made = match self.backing_directory.make_directory(&directory) {
                Ok(()) => {
                    directories_made.push(directory.clone());
                    Ok(())
                }
                // What is there must be a directory: a file in the way is the user's own.
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => match self.is_directory(&directory) {
                    true => Ok(()),
                    false => Err(PlaceRefusal::PlaceHeld { path: directory.clone() }),
                },
                Err(error) => Err(to_refusal(&error, &directory)),
            };
            if let Err(refusal) = made.and_then(|()| self.mark_directory(&directory, directory_marks.get(index)).map(|_| ())) {
                self.remove_directories(&directories_made);
                return Err(refusal);
            }
        }
        Ok(directories_made)
    }

    /// Marks the directory at `directory` with `mark`, when it has one and is not marked
    /// with it already. Whether a mark was written.
    fn mark_directory(&self, directory: &Path, mark: Option<&Option<CloudItemId>>) -> Result<bool, PlaceRefusal> {
        let Some(Some(mark)) = mark else { return Ok(false) };
        if self.backing_directory.read_cloud_id(directory).as_deref() == Some(mark.as_str()) {
            return Ok(false);
        }
        self.backing_directory.mark_with_cloud_id(directory, mark.as_str()).map_err(|error| to_refusal(&error, directory))?;
        Ok(true)
    }

    /// Removes `directories`, the innermost first: what a change made above its place,
    /// after it was refused. What cannot be removed is left and logged.
    fn remove_directories(&self, directories: &[PathBuf]) {
        if let Err(error) = self.try_remove_directories(directories) {
            tracing::warn!("cannot remove a directory made in the backing directory for a change that was refused: {error}");
        }
    }

    fn try_remove_directories(&self, directories: &[PathBuf]) -> io::Result<()> {
        directories.iter().rev().try_for_each(|directory| self.backing_directory.remove_directory(directory))
    }

    /// Syncs the directory at `directory` (`""` is the backing directory itself): a name
    /// made in it is on disk for good.
    fn sync_directory(&self, directory: &Path) -> io::Result<()> {
        File::open(self.backing_directory.resolve_path(directory))?.sync_all()
    }

    fn inspect_entry_to_set_aside(&self, path: &Path) -> io::Result<EntryToSetAside> {
        let Some(metadata) = self.backing_directory.read_metadata(path) else { return Ok(EntryToSetAside::Nothing) };
        if metadata.is_dir() && self.backing_directory.read_directory(path)?.next().is_some() {
            return Ok(EntryToSetAside::HeldDirectory);
        }
        Ok(EntryToSetAside::Movable)
    }

    /// Moves the entry at `path` to the aside name `aside`. What a failed discard left
    /// under that name gives way: one item has one entry set aside at most.
    fn move_aside(&self, path: &Path, aside: &Path) -> io::Result<()> {
        match self.rename_without_replacing(path, aside) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                self.remove_aside_entry(aside)?;
                self.rename_without_replacing(path, aside)
            }
            moved => moved,
        }
    }
}

impl PlaceChange<'_> {
    /// Makes a file or a directory at `path`, with the directories above it that are not
    /// on disk, each marked. A file is refused when something is at `path`. A directory
    /// that is on disk already — one a removal left there because it still held what no
    /// row says — is taken as the made one and marked again (`PlaceUndo::UnmarkTaken`;
    /// `PlaceUndo::Nothing` when no mark was written: none was given, or it carried that
    /// very mark).
    ///
    /// `directory_marks` is read against the names of `path`, the outermost first: its
    /// first mark is of the first name, and so on. Marks for the directories above `path`
    /// are enough (`find_path_with_marks` of the directory the entry is made in); a mark
    /// for the last name, when there is one, is the made directory's own
    /// (`find_path_with_marks` of the directory that is made), and is nothing to a file.
    /// A directory above that is on disk already is marked too when it is not.
    pub(super) fn make_entry(&self, path: &Path, kind: EntryKind, directory_marks: &DirectoryMarks) -> Result<(Option<File>, PlaceUndo), PlaceRefusal> {
        let place_changes = self.place_changes;
        let directories_made = place_changes.make_directories_above(path, directory_marks)?;
        let made = match kind {
            EntryKind::File => place_changes.backing_directory.make_file(path).map(Some),
            EntryKind::Directory => place_changes.backing_directory.make_directory(path).map(|()| None),
        };
        let own_mark = directory_marks.get(path.components().count().saturating_sub(1));
        let refusal = match made {
            Ok(file) => {
                let undo = PlaceUndo::RemoveMade { path: path.to_owned(), directories_made };
                match kind {
                    EntryKind::File => return Ok((file, undo)),
                    EntryKind::Directory => match place_changes.mark_directory(path, own_mark) {
                        Ok(_) => return Ok((None, undo)),
                        Err(refusal) => {
                            if let Err(error) = self.undo(undo) {
                                tracing::warn!("cannot remove {} from the backing directory, which could not be marked: {error}", path.display());
                            }
                            return Err(refusal);
                        }
                    },
                }
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && kind == EntryKind::Directory && place_changes.is_directory(path) => {
                // It was on disk, so the directories above it were: none was made. A mark
                // that was not written here is not the undo's to take off.
                return match place_changes.mark_directory(path, own_mark)? {
                    true => Ok((None, PlaceUndo::UnmarkTaken { path: path.to_owned() })),
                    false => Ok((None, PlaceUndo::Nothing)),
                };
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => PlaceRefusal::PlaceHeld { path: path.to_owned() },
            Err(error) => to_refusal(&error, path),
        };
        place_changes.remove_directories(&directories_made);
        Err(refusal)
    }

    /// Links the unnamed file `file` under `path`, with the directories above it that are
    /// not on disk made and marked, and syncs the directory. Nothing is replaced:
    /// `PlaceRefusal::PlaceHeld` when something is there. Undo: `RemoveMade`. What a
    /// landing of a download names its file by. The marks are read as
    /// [`make_entry`](Self::make_entry) reads them; every directory a name was made in is
    /// synced.
    pub(super) fn link_file(&self, file: &File, path: &Path, directory_marks: &DirectoryMarks) -> Result<PlaceUndo, PlaceRefusal> {
        let place_changes = self.place_changes;
        let directories_made = place_changes.make_directories_above(path, directory_marks)?;
        let linked = (|| {
            let unnamed = CString::new(k1drive_fs::proc_path(file).into_os_string().into_encoded_bytes())?;
            let named = CString::new(place_changes.backing_directory.resolve_path(path).into_os_string().into_encoded_bytes())?;
            // SAFETY: two paths this function owns.
            match unsafe { libc::linkat(libc::AT_FDCWD, unnamed.as_ptr(), libc::AT_FDCWD, named.as_ptr(), libc::AT_SYMLINK_FOLLOW) } {
                0 => Ok(()),
                _ => Err(io::Error::last_os_error()),
            }
        })();
        let refusal = match linked {
            Ok(()) => {
                // The directory the name is in, and each one a directory was made in.
                let synced = directories_made.iter().map(PathBuf::as_path).chain([path]).try_for_each(|made| place_changes.sync_directory(made.parent().unwrap_or(Path::new(""))));
                let undo = PlaceUndo::RemoveMade { path: path.to_owned(), directories_made };
                let Err(error) = synced else { return Ok(undo) };
                if let Err(error) = self.undo(undo) {
                    tracing::warn!("cannot remove {} from the backing directory, whose directory could not be synced: {error}", path.display());
                }
                return Err(to_refusal(&error, path));
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => PlaceRefusal::PlaceHeld { path: path.to_owned() },
            Err(error) => to_refusal(&error, path),
        };
        place_changes.remove_directories(&directories_made);
        Err(refusal)
    }

    /// Moves the entry at `from` to `to`, where the rows say nothing is: with
    /// `RENAME_NOREPLACE`, after making the directories above `to` that are not on disk,
    /// each marked. `PlaceRefusal::PlaceHeld` when the disk holds something there. A
    /// temporary name of an exchange is a `to` like any other. The marks are of the names
    /// of `to`, read as [`make_entry`](Self::make_entry) reads them; a moved directory is
    /// not marked again.
    pub(crate) fn move_entry(&self, from: &Path, to: &Path, directory_marks: &DirectoryMarks) -> Result<PlaceUndo, PlaceRefusal> {
        let place_changes = self.place_changes;
        let directories_made = place_changes.make_directories_above(to, directory_marks)?;
        match place_changes.rename_without_replacing(from, to) {
            Ok(()) => Ok(PlaceUndo::MoveBack { from: from.to_owned(), to: to.to_owned(), directories_made }),
            Err(error) => {
                place_changes.remove_directories(&directories_made);
                Err(self.describe_move_refusal(&error, from, to))
            }
        }
    }

    /// Moves the entry at `from` over the entry at `to`, which the rows say is there and
    /// is the entry of `replaced`: that one is set aside first.
    ///
    /// When nothing is at `to` on disk — the replaced item has no copy there — the move
    /// is a plain one (`PlaceUndo::MoveBack`), after the directories above `to` that are
    /// not on disk were made, each marked: the marks are of the names of `to`, read as
    /// [`make_entry`](Self::make_entry) reads them. A directory at `to` that holds what
    /// no row says is not set aside: the place is held. When the move fails the displaced
    /// entry is put back; when that fails too it stays under its aside name, and the
    /// refusal says so (`PlaceRefusal::NotPutBack`).
    pub(super) fn move_entry_over(&self, from: &Path, to: &Path, replaced: LocalItemId, directory_marks: &DirectoryMarks) -> Result<PlaceUndo, PlaceRefusal> {
        let place_changes = self.place_changes;
        let set_aside = PathBuf::from(make_aside_entry_name(replaced));
        match place_changes.inspect_entry_to_set_aside(to).map_err(|error| to_refusal(&error, to))? {
            // Nothing of the replaced item is on disk: a move to a place nothing is at.
            EntryToSetAside::Nothing => self.move_entry(from, to, directory_marks),
            EntryToSetAside::HeldDirectory => Err(PlaceRefusal::PlaceHeld { path: to.to_owned() }),
            // It is on disk, so the directories above it are: none is made.
            EntryToSetAside::Movable => {
                place_changes.move_aside(to, &set_aside).map_err(|error| to_refusal(&error, to))?;
                match place_changes.rename_without_replacing(from, to) {
                    Ok(()) => Ok(PlaceUndo::MoveBackAndRestore { from: from.to_owned(), to: to.to_owned(), set_aside }),
                    Err(error) => {
                        if let Err(put_back) = place_changes.rename_without_replacing(&set_aside, to) {
                            tracing::error!("cannot put {} back in the backing directory from {}, where it was set aside for a move that failed: {put_back}", to.display(), set_aside.display());
                            return Err(PlaceRefusal::NotPutBack { errno: error.raw_os_error().unwrap_or(libc::EIO), path: to.to_owned() });
                        }
                        Err(self.describe_move_refusal(&error, from, to))
                    }
                }
            }
        }
    }

    /// Sets the entry at `path`, the entry of `item`, aside under
    /// `folder::disk::make_aside_entry_name(item)` in the root: what a removal does first.
    /// `PlaceUndo::Nothing` when nothing is at `path`. A directory that is not empty on
    /// disk — it holds what no row says — is left where it is, with its mark taken off:
    /// `PlaceUndo::RestoreMark` with the mark it carried, which the undo puts back and a
    /// discard leaves off (`Nothing` when it carried none). A later directory made at
    /// that name takes it ([`make_entry`](Self::make_entry)), and nothing in it is ever
    /// removed by the daemon.
    pub(crate) fn set_aside(&self, path: &Path, item: LocalItemId) -> Result<PlaceUndo, PlaceRefusal> {
        let place_changes = self.place_changes;
        match place_changes.inspect_entry_to_set_aside(path).map_err(|error| to_refusal(&error, path))? {
            EntryToSetAside::Nothing => Ok(PlaceUndo::Nothing),
            EntryToSetAside::HeldDirectory => {
                let Some(mark) = place_changes.backing_directory.read_cloud_id(path) else { return Ok(PlaceUndo::Nothing) };
                place_changes.backing_directory.clear_cloud_id(path);
                Ok(PlaceUndo::RestoreMark { path: path.to_owned(), mark: CloudItemId::new(mark) })
            }
            EntryToSetAside::Movable => {
                let set_aside = PathBuf::from(make_aside_entry_name(item));
                place_changes.move_aside(path, &set_aside).map_err(|error| to_refusal(&error, path))?;
                Ok(PlaceUndo::Restore { set_aside, path: path.to_owned() })
            }
        }
    }

    /// Takes `undo` back. An error is the disk's: the caller asks for the mount's
    /// take-down (`MountTakeDown::ask`). Nothing is replaced by a move back either: what
    /// is in its way fails it.
    pub(crate) fn undo(&self, undo: PlaceUndo) -> std::io::Result<()> {
        let place_changes = self.place_changes;
        match undo {
            PlaceUndo::Nothing => Ok(()),
            PlaceUndo::RemoveMade { path, directories_made } => {
                match place_changes.is_directory(&path) {
                    true => place_changes.backing_directory.remove_directory(&path)?,
                    false => place_changes.backing_directory.remove_file(&path)?,
                }
                place_changes.try_remove_directories(&directories_made)
            }
            PlaceUndo::UnmarkTaken { path } => {
                place_changes.backing_directory.clear_cloud_id(&path);
                Ok(())
            }
            PlaceUndo::MoveBack { from, to, directories_made } => {
                place_changes.rename_without_replacing(&to, &from)?;
                place_changes.try_remove_directories(&directories_made)
            }
            PlaceUndo::MoveBackAndRestore { from, to, set_aside } => {
                place_changes.rename_without_replacing(&to, &from)?;
                place_changes.rename_without_replacing(&set_aside, &to)
            }
            PlaceUndo::Restore { set_aside, path } => place_changes.rename_without_replacing(&set_aside, &path),
            PlaceUndo::RestoreMark { path, mark } => place_changes.backing_directory.mark_with_cloud_id(&path, mark.as_str()),
        }
    }

    /// The change ended: its row is written and the disk has what the row says, or it was
    /// undone. The count is even again, and who sleeps on `ended` is woken, under
    /// `changes`. The same as dropping it; written out where the end must be seen.
    pub(crate) fn end(self) {
        drop(self);
    }

    /// Why a move from `from` to `to` failed with `error`: the place is held, or the
    /// disk's errno with the path it is about.
    fn describe_move_refusal(&self, error: &io::Error, from: &Path, to: &Path) -> PlaceRefusal {
        match error.kind() {
            io::ErrorKind::AlreadyExists => PlaceRefusal::PlaceHeld { path: to.to_owned() },
            io::ErrorKind::NotFound if self.place_changes.backing_directory.read_metadata(from).is_none() => to_refusal(error, from),
            _ => to_refusal(error, to),
        }
    }
}

impl Drop for PlaceChange<'_> {
    /// The end of the change, also when its job returned early or panicked.
    fn drop(&mut self) {
        let held = crate::panic::lock(&self.place_changes.changes);
        self.place_changes.count.fetch_add(1, Ordering::SeqCst);
        self.place_changes.ended.notify_all();
        drop(held);
    }
}

#[cfg(test)]
mod tests;
