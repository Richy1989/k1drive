//! The changes a program makes to the folder, each made in the backing directory and
//! written into the item's row in the order of `docs/design/mount.md` §3.3, on the write-operation thread
//! under the folder's tree lock.
//!
//! **State owned:** none; [`ItemWriteOperations`] holds the parts an operation goes
//! through and nothing else. Nothing is "recorded for upload": the difference from the
//! synced version is the record (`docs/design/sync.md` §2.5).
//!
//! **Every operation that changes a name**, in this order:
//!
//! 1. ONE job of the store's thread reads everything the operation decides from — its
//!    case (`read_make_case`, `read_rename_case`, `read_remove_case`), with the paths —
//!    through the writer, so that it sees the thread's own last write;
//! 2. the decision, a pure function of the case, in the operation's module;
//! 3. the record: what is about to be done to the disk's names is written to the store
//!    (`RecordedPlaceChanges::record`, one job of the store, a transaction of its own),
//!    before the disk is touched (`docs/design/mount.md` §3.4). An operation that changes
//!    no name on disk — an item with nothing there — writes none;
//! 4. `PlaceChanges::begin` (`RecordedPlaceChange::change_disk`): from here a reader that
//!    opens by path waits or tries again;
//! 5. the disk, through the place change, which keeps the undo; a place the rows say is
//!    free and the disk holds is `EEXIST`, and nothing is replaced; a refusal takes the
//!    record, or leaves it and asks for the take-down when an entry set aside could not be
//!    put back;
//! 6. the row ([`write_row`](ItemWriteOperations::write_row), `DiskChange::commit`), which
//!    takes the record in the row's own transaction
//!    (`ItemStore::settle_place_change_record`); refused or failed: the undo, and then the
//!    record taken by itself; an undo that fails: `MountTakeDown::ask`, and the record
//!    stands for the check at start;
//! 7. the place change ended; then what was set aside removed for good
//!    (`PlaceChanges::discard`, outside the change, with no record: it went with the
//!    row); the plan woken (`WakeCause::LocalVersionWritten`).
//!
//! Steps 3 to 6 and their failures are `RecordedPlaceChanges`' (`recorded_place_changes`):
//! an operation gives it its record, its change of the disk and its row, and turns what
//! it answers into an errno ([`decide_place_errno`], [`decide_commit_errno`]).
//!
//! A daemon that dies between 3 and 6 leaves the record, and the check at start finishes
//! or undoes exactly that change from it (`backing_directory_check`'s
//! `standing_place_changes`): a made entry gets its row, a moved or set-aside entry goes
//! back where its row says it is.
//!
//! **A file's content** goes the other way (`docs/design/mount.md` §3.3): the row first — the first
//! writer's open writes `OpenedForWriting`, and then bytes go to disk with no row touched
//! per write; the last close writes the size and the times read from the backing file,
//! and only then the writer leaves the handles.
//!
//! **Tested without the rest**, over the fixture (`item_fixture`), with no mount (the
//! tests of each operation are listed in its module):
// test: a_refusal_of_the_store_is_the_errno_of_its_rule
// test: a_place_held_on_disk_is_eexist_and_any_other_refusal_the_disks_own_errno
// test: a_row_that_was_not_written_is_the_errno_of_its_refusal
// test: a_death_at_each_point_of_each_operation_is_settled_by_the_check_at_start
// test: every_operation_wakes_the_plan_after_its_row_and_never_before
// test: a_read_only_folder_refuses_every_operation_before_anything_is_read
// test: a_folder_shared_to_view_only_refuses_every_change_in_it_and_its_shortcut_is_renamed
// test: a_rename_between_two_cloud_file_systems_is_exdev_and_of_a_shortcut_eperm
// test: a_reader_that_opens_by_path_during_an_operation_gets_the_file_of_its_row

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fuser::Errno;
use k1drive_dbus::NameObstacle;
use k1drive_tree::{CloudFileSystemId, ItemKind, ItemReader, LocalItemId, PlaceChangeRecord, PlaceChangeRecordId, Placement, RowRefusalReason, SkipReason, Store, TreeError, TreeStore};

use super::access_mode_switch::{AccessMode, AccessModeSwitch};
use super::backing_directory::BackingDirectory;
use super::item_download_states::ItemDownloadStates;
use super::item_handles::ItemHandles;
use super::mount_take_down::MountTakeDown;
use super::place_changes::{PlaceChanges, PlaceRefusal};
use super::read_connections::ReadConnections;
use super::recorded_place_changes::{CommitRefusal, DiskChange, RecordedPlaceChange, RecordedPlaceChanges, RowsCommit};
use super::shared_folder_writability::{decide_item_writability, decide_rename_across, find_file_system_inside, find_file_system_of, RenameAcross, RenamedItem};
use super::upload_rules::UploadRules;
use crate::status::report::Report;
use crate::sync_parts::running_steps::RunningSteps;
use crate::sync_parts::shared_folder_states::SharedFolderStates;
use crate::sync_parts::sync_plan_wake::{SyncPlanWake, WakeCause};

/// A file's content: open for writing, truncate, the time set, the last close.
mod content_write;
/// Make: mkdir, mknod, create.
mod make;
/// Remove: unlink, rmdir.
mod remove;
/// Rename.
mod rename;
#[cfg(test)]
mod tests;

pub(super) use content_write::FileToFill;
pub(super) use make::MadeKind;
pub(super) use rename::RenameMode;

/// The errno a program gets when the store refuses a change of a local version
/// (`TreeError::Refused`) or fails. Pure. A refusal names its reason where a program goes
/// on by the errno — `mkdir -p`, `rm -r`, `mv` and a save by rename, when another program
/// or a step changed the rows between an operation's read and its row: the item is gone
/// (`ESTALE`), the place is taken (`EEXIST`), the directory is not empty (`ENOTEMPTY`),
/// there is no such directory (`ENOENT`). Any other rule (a place deeper than the walks
/// of the rows go, a writer that holds the file) and a failure of SQLite or the disk are
/// `EIO`.
pub(super) fn decide_store_errno(error: &TreeError) -> Errno {
    match error {
        TreeError::Refused(refusal) => match refusal.reason {
            RowRefusalReason::ItemGone => Errno::ESTALE,
            RowRefusalReason::PlaceTaken => Errno::EEXIST,
            RowRefusalReason::DirectoryNotEmpty => Errno::ENOTEMPTY,
            RowRefusalReason::NoDirectory => Errno::ENOENT,
            RowRefusalReason::AnotherRule => Errno::EIO,
        },
        TreeError::Sql(_) | TreeError::Io(_) | TreeError::Schema(_) => Errno::EIO,
    }
}

/// The errno a program gets when the backing directory refuses a change: `EEXIST` for a
/// place the disk holds though the rows say it is free, `EIO` when the change left an
/// entry set aside that could not be put back, else the disk's own. Pure.
pub(super) fn decide_place_errno(refusal: &PlaceRefusal) -> Errno {
    match refusal {
        PlaceRefusal::PlaceHeld { .. } => Errno::EEXIST,
        PlaceRefusal::Disk { errno, .. } => Errno::from_i32(*errno),
        PlaceRefusal::NotPutBack { .. } => Errno::EIO,
    }
}

/// The errno a program gets when the row of its change was not written, by
/// `RecordedPlaceChanges`' refusal: that of [`decide_store_errno`] for the store's refusal
/// or failure, after the disk was taken back; `EIO` when it could not be (the take-down was
/// asked for); `ESTALE` for rows not those the change was made for, which no write
/// operation's row answers — its store refuses with a reason instead. Pure.
pub(super) fn decide_commit_errno(refusal: &CommitRefusal) -> Errno {
    match refusal {
        CommitRefusal::RowsChanged => Errno::ESTALE,
        CommitRefusal::Store(error) => decide_store_errno(error),
        CommitRefusal::UndoFailed(_) => Errno::EIO,
    }
}

/// An item the cloud has under the name a make or a rename asks for, which the folder does
/// not show under it (`ItemReader::list_items_not_shown_at`): it holds the name in the cloud
/// though the folder shows nothing there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HolderNotShown {
    pub(super) item: LocalItemId,
    pub(super) reason: NotShownReason,
    pub(super) name_match: NameMatch,
    pub(super) owner: HolderOwner,
}

/// Whose the item is that holds a name ([`HolderNotShown`]), by where the name is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HolderOwner {
    /// The account's own: the name is asked for in its own files.
    Account,
    /// Another person's: it is asked for in a folder shared with the account.
    AnotherPerson,
}

impl HolderNotShown {
    /// What holds the name: the code the user's words are of. In a folder shared with the
    /// account, renaming the item in the cloud would rename it for its owner.
    fn to_obstacle(&self) -> NameObstacle {
        let reason = self.reason.as_str().to_owned();
        match self.owner {
            HolderOwner::Account => NameObstacle::OwnItem { reason },
            HolderOwner::AnotherPerson => NameObstacle::OwnersItem { reason },
        }
    }
}

/// Why the folder shows nothing under the name a [`HolderNotShown`] has in the cloud.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NotShownReason {
    /// Its own placement says the folder cannot show it.
    CannotBeShown(SkipReason),
    /// It is a web link, shown under that name and its extension: where names are unique in the
    /// cloud, a OneNote notebook.
    ShownAsWebLink,
}

impl NotShownReason {
    /// The reason as a taken name's code says it ([`NameObstacle`]).
    fn as_str(self) -> &'static str {
        match self {
            NotShownReason::CannotBeShown(reason) => reason.as_str(),
            NotShownReason::ShownAsWebLink => "onenote",
        }
    }
}

/// How the name an item has in the cloud is the name asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NameMatch {
    /// Byte for byte.
    Same,
    /// Only as the cloud compares names (`FoldedName`).
    Folded,
}

/// Whether `holder` takes the name asked for: the very name always; one that only folds to
/// it unless the upload rules ignore the name asked for. An item that is sent cannot have a
/// name the cloud takes for the holder's; one with an ignored name is never sent, and only
/// the holder's very name is not to be had here — as the plan has it (`name_contest`,
/// `docs/design/sync.md` §6.4), which would rename the item to a conflict copy's name
/// after the fact. Pure.
pub(super) fn is_name_taken_by(holder: Option<&HolderNotShown>, is_name_ignored: bool) -> bool {
    holder.is_some_and(|holder| holder.name_match == NameMatch::Same || !is_name_ignored)
}

/// The item the cloud has under `name` in `directory` that the folder shows nothing of there,
/// other than `moved`, the item a rename moves (one the folder still shows though a listing
/// said it cannot be shown holds no name against itself): one under the very name before one
/// whose name only folds to it. Read in the job of an operation's case.
fn find_holder_not_shown(reader: &ItemReader<'_>, directory: LocalItemId, name: &OsStr, moved: Option<LocalItemId>) -> Result<Option<HolderNotShown>, TreeError> {
    let holders = reader.list_items_not_shown_at(directory, &reader.fold(name)?)?;
    if holders.is_empty() {
        return Ok(None);
    }
    let owner = match find_file_system_inside(reader, directory)? {
        CloudFileSystemId::OWN => HolderOwner::Account,
        _ => HolderOwner::AnotherPerson,
    };
    let holders = holders.into_iter().filter(|holder| Some(holder.local_item_id) != moved).filter_map(|holder| {
        let reason = match holder.placement {
            Placement::Skipped(reason) => NotShownReason::CannotBeShown(reason),
            Placement::Placed if holder.is_web_link() => NotShownReason::ShownAsWebLink,
            Placement::Placed => return None,
        };
        // A web link is found by its own name in the cloud, or, where it is not placed, by the one it would be shown under.
        let is_shown_name = holder.cloud.as_ref().and_then(|cloud| cloud.place.as_ref()).is_some_and(|place| place.name == name);
        let is_same_name = is_shown_name || k1drive_tree::name_in_cloud(&holder).is_some_and(|held| held == name);
        Some(HolderNotShown { item: holder.local_item_id, reason, name_match: if is_same_name { NameMatch::Same } else { NameMatch::Folded }, owner })
    });
    Ok(holders.min_by_key(|holder| holder.name_match == NameMatch::Folded))
}

/// The size and the modification time of `file`, as a row keeps them.
fn read_size_and_time(file: &File) -> io::Result<(u64, i64, u32)> {
    let metadata = file.metadata()?;
    Ok((metadata.size(), metadata.mtime(), metadata.mtime_nsec() as u32))
}

/// The time a row keeps as `mtime` and `mtime_nsec`, as the disk takes it.
fn to_system_time(mtime: i64, mtime_nsec: u32) -> SystemTime {
    match u64::try_from(mtime) {
        Ok(seconds) => UNIX_EPOCH + Duration::new(seconds, mtime_nsec),
        Err(_) => UNIX_EPOCH - Duration::from_secs(mtime.unsigned_abs()) + Duration::from_nanos(mtime_nsec.into()),
    }
}

/// The write operations of one mount.
pub(super) struct ItemWriteOperations {
    /// For the one change of a name that writes its row before the disk: the backing
    /// file made for a writer (`content_write`).
    place_changes: Arc<PlaceChanges>,
    /// For every change of a name that goes to the disk before its row: make, rename,
    /// remove — the record, the disk, the row or the undo, the take-down.
    recorded_place_changes: Arc<RecordedPlaceChanges>,
    /// For what the write-operation thread does to a backing file by the path of its row,
    /// under the tree lock, where no place change runs beside it: the open of a file that
    /// is on disk, its write bit, its marks, and whether a directory is on disk. No name
    /// is changed through it: that is `place_changes`' alone.
    backing_directory: Arc<BackingDirectory>,
    /// The writer: every read and write of an operation is a job of the store's thread.
    store: Store,
    /// For the one read made on a thread of the mount, before a job is queued
    /// (`find_file_to_fill`): through that thread's own connection, so that it waits for
    /// neither the store's thread nor its one reading thread.
    read_connections: Arc<ReadConnections>,
    item_handles: Arc<ItemHandles>,
    download_states: Arc<ItemDownloadStates>,
    upload_rules: Arc<UploadRules>,
    access_mode_switch: Arc<AccessModeSwitch>,
    /// Whether a step runs for an item a made file would replace.
    running_steps: Arc<RunningSteps>,
    sync_plan_wake: Arc<SyncPlanWake>,
    /// Which folders shared with the account take no change (`shared_folder_writability`), and
    /// where a removal is noted for the quiet time of removals in them.
    shared_folder_states: Arc<SharedFolderStates>,
    /// For a content operation's file that cannot be changed after its row was written
    /// (`TakeDownCause::BackingFileBehindRow`): no change of a name.
    mount_take_down: Arc<MountTakeDown>,
    /// Where the user is told what an errno cannot say
    /// (`remove::tell_directory_not_removable`, `tell_name_taken_in_cloud`): the
    /// activity log, which announces it.
    report: Report,
    /// The folder's path, which is the mount: the activity log holds full paths.
    folder: PathBuf,
    /// The directories a refused `rmdir` was told of already
    /// (`remove::tell_directory_not_removable`): each is told once in a run of the mount.
    /// Changed by that function alone, on the write-operation thread. Nothing takes a
    /// directory out of it while the mount is up; the mount's stop ends it — no write
    /// operation runs after it, and the next run of the mount is built with write
    /// operations of its own, whose set is empty.
    directories_told_not_removable: std::sync::Mutex<std::collections::BTreeSet<LocalItemId>>,
    /// The items not shown that a refused make or rename was told of already, as holding
    /// the name it asked for ([`tell_name_taken_in_cloud`](Self::tell_name_taken_in_cloud)):
    /// each is told once in a run of the mount, as `directories_told_not_removable`.
    holders_told_not_shown: std::sync::Mutex<std::collections::BTreeSet<LocalItemId>>,
    /// What a test has run at the points of an operation between its record and its row.
    #[cfg(test)]
    operation_point_hook: tests::OperationPointHook,
}

impl ItemWriteOperations {
    /// Made by the mount's build.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        place_changes: Arc<PlaceChanges>,
        recorded_place_changes: Arc<RecordedPlaceChanges>,
        backing_directory: Arc<BackingDirectory>,
        store: Store,
        read_connections: Arc<ReadConnections>,
        item_handles: Arc<ItemHandles>,
        download_states: Arc<ItemDownloadStates>,
        upload_rules: Arc<UploadRules>,
        access_mode_switch: Arc<AccessModeSwitch>,
        running_steps: Arc<RunningSteps>,
        sync_plan_wake: Arc<SyncPlanWake>,
        shared_folder_states: Arc<SharedFolderStates>,
        mount_take_down: Arc<MountTakeDown>,
        report: Report,
        folder: PathBuf,
    ) -> Self {
        Self {
            place_changes,
            recorded_place_changes,
            backing_directory,
            store,
            read_connections,
            item_handles,
            download_states,
            upload_rules,
            access_mode_switch,
            running_steps,
            sync_plan_wake,
            shared_folder_states,
            mount_take_down,
            report,
            folder,
            directories_told_not_removable: std::sync::Mutex::default(),
            holders_told_not_shown: std::sync::Mutex::default(),
            #[cfg(test)]
            operation_point_hook: tests::OperationPointHook::default(),
        }
    }

    /// Runs `job` as one job of the store's thread and waits for it; a refusal or a
    /// failure is logged as `what` and answered as the errno of [`decide_store_errno`].
    fn run_store_job<T: Send + 'static>(&self, what: &str, job: impl FnOnce(&mut TreeStore) -> Result<T, TreeError> + Send + 'static) -> Result<T, Errno> {
        self.store.call_blocking(job).map_err(|error| {
            tracing::warn!("{what}: {error}");
            decide_store_errno(&error)
        })
    }

    /// Writes `record` through the changes on record, in a job and a transaction of its
    /// own: what an operation is about to do to the disk's names, before it touches the
    /// disk. A refusal or a failure is logged and answered as the errno of
    /// [`decide_store_errno`].
    fn record(&self, record: PlaceChangeRecord) -> Result<RecordedPlaceChange<'_, PlaceChangeRecordId>, Errno> {
        self.recorded_place_changes.record(record).map_err(|error| {
            tracing::warn!("the record of a change of the backing directory could not be written: {error}");
            decide_store_errno(&error)
        })
    }

    /// `EROFS` when the cloud file system `read_file_system` reads is a shared folder that takes no
    /// change (`shared_folder_writability::decide_item_writability`): a folder shared to view only,
    /// or one whose changes are not listed. It is read only while some shared folder takes none.
    fn check_file_system_writable(&self, read_file_system: impl FnOnce() -> Result<CloudFileSystemId, Errno>) -> Result<(), Errno> {
        let unwritable = self.shared_folder_states.list_unwritable();
        if unwritable.is_empty() {
            return Ok(());
        }
        match decide_item_writability(AccessMode::ReadWrite, read_file_system()?, &unwritable) {
            AccessMode::ReadOnly => Err(Errno::EROFS),
            AccessMode::ReadWrite => Ok(()),
        }
    }

    /// [`check_file_system_writable`](Self::check_file_system_writable) of a change made in `directory`: an
    /// entry made, removed or renamed in it. Read through the writer.
    fn check_writable_within(&self, directory: LocalItemId) -> Result<(), Errno> {
        self.check_file_system_writable(|| self.run_store_job("the folder a change is made in could not be read", move |store| find_file_system_inside(&store.item_store().reader(), directory)))
    }

    /// [`check_file_system_writable`](Self::check_file_system_writable) of a change of `item` itself: its
    /// content or its attributes. Read through the writer.
    fn check_item_writable(&self, item: LocalItemId) -> Result<(), Errno> {
        self.check_file_system_writable(|| self.run_store_job("the folder a change is made in could not be read", move |store| find_file_system_of(&store.item_store().reader(), item)))
    }

    /// A rename of `name` from `directory` into `new_directory`: across two cloud file systems
    /// `EXDEV`, and `EPERM` for a shortcut's own directory and for one of the account's own files
    /// that holds a shortcut (`decide_rename_across`); `EROFS` in a shared folder that takes no
    /// change. All is read in one job, through the writer.
    fn check_rename_across(&self, directory: LocalItemId, name: &OsStr, new_directory: LocalItemId) -> Result<(), Errno> {
        let name = name.to_owned();
        let (renamed, source, target) = self.run_store_job("the folders of a rename could not be read", move |store| {
            let items = store.item_store();
            let reader = items.reader();
            let renamed = match reader.find_item_at(directory, &name)? {
                Some(row) if reader.read_cloud_file_systems()?.find_shown_at(row.local_item_id).is_some() => RenamedItem::Shortcut,
                Some(row) if row.kind == ItemKind::Directory && reader.is_shortcut_shown_below(row.local_item_id)? => RenamedItem::DirectoryWithShortcut,
                Some(_) | None => RenamedItem::DirectoryOrFile,
            };
            Ok((renamed, find_file_system_inside(&reader, directory)?, find_file_system_inside(&reader, new_directory)?))
        })?;
        match decide_rename_across(renamed, source, target) {
            RenameAcross::Within => self.check_file_system_writable(|| Ok(source)),
            RenameAcross::CopiedByProgram => Err(Errno::EXDEV),
            RenameAcross::Refused => Err(Errno::EPERM),
        }
    }

    /// The plan is made again: a local version was written.
    fn wake_plan(&self) {
        self.sync_plan_wake.wake(WakeCause::LocalVersionWritten);
    }

    /// Writes the row of `changed` with `write`, given its record, and wakes the plan.
    /// `write` is the row AND the going of the record, in one transaction:
    /// `ItemStore::settle_place_change_record(record, &PlaceChangeRowWrite::LocalVersion(change))`,
    /// never `apply` beside a record. `DiskChange::commit` ends the change and then removes
    /// what was set aside; a row the store refuses or fails is logged, the disk taken back
    /// and the record taken, and the errno is that of [`decide_commit_errno`] (`EIO` when
    /// the undo failed, which asked for the mount's take-down and left the record). Called
    /// by make, rename and remove after their change of the backing directory. Relies on
    /// the tree lock the thread's job holds: nothing else writes a local version in
    /// between.
    fn write_row<T: Send + 'static>(&self, changed: DiskChange<'_, PlaceChangeRecordId>, write: impl FnOnce(&mut TreeStore, PlaceChangeRecordId) -> Result<T, TreeError> + Send + 'static) -> Result<T, Errno> {
        let written = changed.commit(move |store, record| {
            write(store, record).map(RowsCommit::Written).inspect_err(|error| tracing::warn!("the row of a change of the backing directory could not be written, and the change is taken back: {error}"))
        });
        let written = written.map_err(|refusal| decide_commit_errno(&refusal))?;
        self.wake_plan();
        #[cfg(test)]
        self.reach(tests::OperationPoint::RowWritten);
        Ok(written)
    }

    /// Tells the user that `name` cannot be given in the directory at `directory_path`
    /// because the cloud has `holder` under it, which the folder does not show there: the make's
    /// or the rename's `EEXIST` says only that the name is taken, and the folder shows nothing
    /// there. One event of the activity log (`ActivityKind::NameTakenInCloud`, the full path of
    /// the name asked for, and what holds it, [`NameObstacle`]), recorded and announced through the
    /// mount's report — at most once per holder while the mount is up, so that a program that
    /// tries again says it once.
    /// A holder the folder cannot show is in the bus's list of what is not shown
    /// (`Folder.Skipped()`).
    /// Called by make and rename, on the write-operation thread, after the decision and
    /// before the errno is answered.
    fn tell_name_taken_in_cloud(&self, directory_path: &std::path::Path, name: &OsStr, holder: &HolderNotShown) {
        // Asked and kept on this thread alone, as `directories_told_not_removable`.
        if !crate::panic::lock(&self.holders_told_not_shown).insert(holder.item) {
            return;
        }
        let event = crate::status::activity::event(k1drive_tree::ActivityKind::NameTakenInCloud, self.folder.join(directory_path).join(name).display().to_string(), holder.to_obstacle().to_string());
        self.report.activity.record_blocking(vec![event]);
    }
}
