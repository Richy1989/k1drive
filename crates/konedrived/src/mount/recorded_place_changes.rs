//! The recipe of a change of the backing directory's names that goes to the disk before its
//! rows: on record from before the disk is touched until the rows are written, or until the
//! disk is taken back; and the mount's take-down when it cannot be taken back
//! (`docs/design/mount.md` §3.3, §3.4).
//!
//! **State owned:** none in memory. A change's record is a row of the store
//! (`place_change_records`): this part alone writes it, has it taken with the change's rows,
//! takes it by itself, or leaves it standing for the check at start — for the steps towards
//! the folder (`folder_steps`), the mount's write operations and the landing of a download.
//!
//! **The order**, for every such change:
//!
//! 1. the record written (`ItemStore::record_place_change`), in a job of the store and a
//!    transaction of its own ([`RecordedPlaceChanges::record`]), or in the job of the
//!    caller's read of the rows ([`RecordedPlaceChanges::record_after`]); none for a change
//!    that touches no name on disk ([`RecordedPlaceChanges::record_if_any`]);
//! 2. `PlaceChanges::begin`, and the disk changed through the place change
//!    ([`RecordedPlaceChange::change_disk`]). A disk that refuses: the change ended, and
//!    then the record taken by itself (`ItemStore::forget_place_change_record`); but when
//!    an entry set aside for the change could not be put back (`PlaceRefusal::NotPutBack`),
//!    the disk is not what the rows say: the record stands for the check at start, and the
//!    mount's take-down is asked for (`MountTakeDown::ask`);
//! 3. the rows, given the record, written in one job of the store, which takes the record in
//!    their transaction ([`DiskChange::commit`]);
//! 4. written: the change ended, and then what was set aside removed for good
//!    (`PlaceChanges::discard`). Not written — the rows are not those the change was made
//!    for, or the store refused or failed —: the disk taken back, then the record taken by
//!    itself, then the change ended;
//! 5. an undo that fails: the record stands for the check at start, and the mount's
//!    take-down is asked for (`TakeDownCause::UndoFailed`).
//!
//! A death anywhere before 3 leaves the record, and the disk as the record says it may be:
//! the check at start settles it (`backing_directory_check`'s `standing_place_changes`).
//!
//! **Never dropped in a normal flow.** A [`RecordedPlaceChange`] ends by its change of the
//! disk, by being taken, or by a take-down; a [`DiskChange`] by its commit or its undo.
//! Dropped, the record stands and the place change ends, as a death leaves them: only a
//! panic drops one.
//!
//! **What the callers keep:** their reads, the record they write, their change of the disk,
//! their commit, what they answer (`StepOutcome`, `Errno`, `ItemLandingOutcome`) and what
//! they log of a record or a commit the store refused. A backing file made for a writer goes
//! the other way — record, row, file (`item_write_operations::content_write`) — and only
//! writes and takes its record here, or leaves it standing for a take-down
//! ([`RecordedPlaceChange::forget`], [`RecordedPlaceChange::ask_take_down`]).
//!
//! **Tested without the rest**, over the fixture (`item_fixture`):
// test: a_change_whose_rows_are_written_takes_its_record_and_removes_what_was_set_aside
// test: a_change_the_disk_refuses_leaves_no_record
// test: a_change_refused_with_an_entry_not_put_back_keeps_its_record_and_asks_for_the_take_down
// test: a_commit_that_finds_the_rows_changed_or_fails_takes_the_disk_back_and_the_record
// test: an_undo_that_fails_keeps_the_record_and_asks_for_the_take_down
// test: a_change_with_no_record_writes_none_and_commits_without_one
// test: a_record_written_after_a_read_is_written_only_when_the_read_asks_for_it

use std::path::PathBuf;
use std::sync::Arc;

use konedrive_tree::{PlaceChangeRecord, PlaceChangeRecordId, StepCommitOutcome, Store, TreeError, TreeStore};

use super::mount_take_down::{MountTakeDown, TakeDownCause};
use super::place_changes::{PlaceChange, PlaceChanges, PlaceRefusal, PlaceUndo};

/// What the commit of a change's rows answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RowsCommit<T> {
    /// The rows say what the change did, and the record went with them: what the caller
    /// reads from its write.
    Written(T),
    /// The rows are not those the change was made for: nothing was written.
    RowsChanged,
}

impl From<StepCommitOutcome> for RowsCommit<()> {
    fn from(outcome: StepCommitOutcome) -> Self {
        match outcome {
            StepCommitOutcome::Written => RowsCommit::Written(()),
            StepCommitOutcome::RowsChanged => RowsCommit::RowsChanged,
        }
    }
}

/// Why the rows of a change were not written.
#[derive(Debug)]
pub(crate) enum CommitRefusal {
    /// The commit found the rows not those the change was made for: the disk is as it was,
    /// the record taken.
    RowsChanged,
    /// The store refused the commit, or failed: the disk is as it was, the record taken.
    Store(TreeError),
    /// After either, the disk could not be taken back: the record stands, and the mount's
    /// take-down was asked for.
    UndoFailed(UndoFailure),
}

/// A change of the disk that could not be taken back.
#[derive(Debug)]
pub(crate) struct UndoFailure {
    /// Where the disk has what no row says (the path the take-down names).
    pub(crate) path: PathBuf,
    pub(crate) error: std::io::Error,
}

/// The path a take-down names when `undo` could not be taken back: where the disk has what
/// no row says. Pure.
fn find_undone_path(undo: &PlaceUndo) -> PathBuf {
    match undo {
        PlaceUndo::Nothing => PathBuf::new(),
        PlaceUndo::RemoveMade { path, .. } | PlaceUndo::UnmarkTaken { path } | PlaceUndo::Restore { path, .. } | PlaceUndo::RestoreMark { path, .. } => path.clone(),
        PlaceUndo::MoveBack { to, .. } | PlaceUndo::MoveBackAndRestore { to, .. } => to.clone(),
    }
}

/// The changes on record of one mount.
pub(crate) struct RecordedPlaceChanges {
    place_changes: Arc<PlaceChanges>,
    /// The writer: every record is written and taken in a job of the store's thread.
    store: Store,
    mount_take_down: Arc<MountTakeDown>,
}

/// One change whose record is written (`R`: its id; `Option` of it for a change that may
/// have none), with nothing of it on disk yet.
#[must_use = "dropped, the record stands as a death leaves it: change the disk, take the record, or ask for the take-down"]
pub(crate) struct RecordedPlaceChange<'a, R> {
    owner: &'a RecordedPlaceChanges,
    record: R,
}

/// One change made on disk under its record, whose rows are not written: the place change
/// is under way.
#[must_use = "dropped, the record stands as a death leaves it: commit the rows or take the disk back"]
pub(crate) struct DiskChange<'a, R> {
    owner: &'a RecordedPlaceChanges,
    change: PlaceChange<'a>,
    record: R,
    undo: PlaceUndo,
}

impl RecordedPlaceChanges {
    /// Made by the mount's build, over its place changes, with its writer and its take-down.
    pub(super) fn new(place_changes: Arc<PlaceChanges>, store: Store, mount_take_down: Arc<MountTakeDown>) -> Self {
        Self { place_changes, store, mount_take_down }
    }

    /// Writes `record`, in a job of the store and a transaction of its own: what a change is
    /// about to do to the disk's names, before the disk is touched. Called on the
    /// write-operation thread, under the tree lock.
    pub(crate) fn record(&self, record: PlaceChangeRecord) -> Result<RecordedPlaceChange<'_, PlaceChangeRecordId>, TreeError> {
        let record = self.store.call_blocking(move |store| store.item_store().record_place_change(&record))?;
        Ok(RecordedPlaceChange { owner: self, record })
    }

    /// As [`record`](Self::record), for a change that touches no name on disk when it has
    /// nothing there: `None` writes no record, and the change goes on with none.
    pub(crate) fn record_if_any(&self, record: Option<PlaceChangeRecord>) -> Result<RecordedPlaceChange<'_, Option<PlaceChangeRecordId>>, TreeError> {
        let record = match record {
            Some(record) => Some(self.record(record)?.record),
            None => None,
        };
        Ok(RecordedPlaceChange { owner: self, record })
    }

    /// Runs `read` and, in the same job of the store, writes the record it asks for, so
    /// that no other job of the store comes between what the change was decided from and
    /// its record. `Ok(Err(answer))`: the read decided no change, and nothing is written.
    pub(crate) fn record_after<T: Send + 'static, A: Send + 'static>(
        &self,
        read: impl FnOnce(&mut TreeStore) -> Result<Result<(PlaceChangeRecord, T), A>, TreeError> + Send + 'static,
    ) -> Result<Result<(RecordedPlaceChange<'_, PlaceChangeRecordId>, T), A>, TreeError> {
        let read = self.store.call_blocking(move |store| {
            Ok(match read(store)? {
                Ok((record, read)) => Ok((store.item_store().record_place_change(&record)?, read)),
                Err(answer) => Err(answer),
            })
        })?;
        Ok(read.map(|(record, read)| (RecordedPlaceChange { owner: self, record }, read)))
    }

    /// Takes `record` by itself: its change left the disk as it was. A failure is logged:
    /// the record then stands, and the check at start finds nothing left of its change.
    fn forget(&self, record: Option<PlaceChangeRecordId>) {
        let Some(record) = record else { return };
        if let Err(error) = self.store.call_blocking(move |store| store.item_store().forget_place_change_record(record)) {
            tracing::warn!("the record {record} of a change of the backing directory that was not made, or was taken back, could not be taken: {error}");
        }
    }

    /// Takes `undo` back through `change`, whose rows are not written, and then `record` by
    /// itself. An undo that fails asks for the mount's take-down and leaves the record
    /// standing for the check at start.
    fn take_back(&self, change: &PlaceChange<'_>, undo: PlaceUndo, record: Option<PlaceChangeRecordId>) -> Result<(), UndoFailure> {
        let path = find_undone_path(&undo);
        match change.undo(undo) {
            Ok(()) => {
                self.forget(record);
                Ok(())
            }
            Err(error) => {
                tracing::error!("{} could not be taken back in the backing directory, whose rows do not say it: {error}; the mount is taken down", path.display());
                self.mount_take_down.ask(TakeDownCause::UndoFailed { path: path.clone() });
                Err(UndoFailure { path, error })
            }
        }
    }
}

impl<'a, R: Copy + Into<Option<PlaceChangeRecordId>>> RecordedPlaceChange<'a, R> {
    /// Begins the place change and changes the disk through it with `disk`, which answers
    /// what it made and how to take it back. A refusal: the change ended, and the record
    /// taken; an entry set aside and not put back (`PlaceRefusal::NotPutBack`) leaves the
    /// record standing and asks for the mount's take-down. The refusal is answered as it
    /// was given.
    pub(crate) fn change_disk<D>(self, disk: impl FnOnce(&PlaceChange<'a>) -> Result<(D, PlaceUndo), PlaceRefusal>) -> Result<(DiskChange<'a, R>, D), PlaceRefusal> {
        let RecordedPlaceChange { owner, record } = self;
        let change = owner.place_changes.begin();
        let refusal = match disk(&change) {
            Ok((made, undo)) => return Ok((DiskChange { owner, change, record, undo }, made)),
            Err(refusal) => refusal,
        };
        change.end();
        match &refusal {
            PlaceRefusal::PlaceHeld { .. } | PlaceRefusal::Disk { .. } => owner.forget(record.into()),
            PlaceRefusal::NotPutBack { path, errno } => {
                tracing::error!("{} was set aside in the backing directory for a change that failed (errno {errno}) and could not be put back; the mount is taken down", path.display());
                owner.mount_take_down.ask(TakeDownCause::UndoFailed { path: path.clone() });
            }
        }
        Err(refusal)
    }

    /// Takes the record by itself: the change was not made, or is finished without it.
    pub(crate) fn forget(self) {
        self.owner.forget(self.record.into());
    }

    /// The change cannot be finished and the disk is not what the rows say: the record
    /// stands for the check at start, and the mount's take-down is asked for, by `cause`.
    pub(crate) fn ask_take_down(self, cause: TakeDownCause) {
        self.owner.mount_take_down.ask(cause);
    }
}

impl<R: Copy + Send + 'static + Into<Option<PlaceChangeRecordId>>> DiskChange<'_, R> {
    /// Writes the change's rows with `commit`, given the record, in one job of the store:
    /// the commit takes the record in its transaction when it writes. Written: the change
    /// ended, then what was set aside removed for good, and what the commit answered.
    /// Not written: the disk taken back, then the record taken, then the change ended; an
    /// undo that fails leaves the record and asks for the take-down.
    pub(crate) fn commit<T: Send + 'static>(self, commit: impl FnOnce(&mut TreeStore, R) -> Result<RowsCommit<T>, TreeError> + Send + 'static) -> Result<T, CommitRefusal> {
        let DiskChange { owner, change, record, undo } = self;
        let refusal = match owner.store.call_blocking(move |store| commit(store, record)) {
            Ok(RowsCommit::Written(written)) => {
                change.end();
                owner.place_changes.discard(undo);
                return Ok(written);
            }
            Ok(RowsCommit::RowsChanged) => CommitRefusal::RowsChanged,
            Err(error) => CommitRefusal::Store(error),
        };
        let taken_back = owner.take_back(&change, undo, record.into());
        change.end();
        match taken_back {
            Ok(()) => Err(refusal),
            Err(failure) => Err(CommitRefusal::UndoFailed(failure)),
        }
    }

    /// Takes the disk back with no commit, then the record, then ends the change: what the
    /// caller made could not be finished. An undo that fails leaves the record and asks for
    /// the take-down.
    pub(crate) fn undo(self) -> Result<(), UndoFailure> {
        let DiskChange { owner, change, record, undo } = self;
        let taken_back = owner.take_back(&change, undo, record.into());
        change.end();
        taken_back
    }
}

#[cfg(test)]
impl<R: Copy> DiskChange<'_, R> {
    /// The change's record: for a test that writes the rows by itself, to see what a
    /// commit does with it.
    pub(crate) fn record(&self) -> R {
        self.record
    }
}

#[cfg(test)]
mod tests;
