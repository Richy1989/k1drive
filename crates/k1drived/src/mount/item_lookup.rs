//! What the kernel's reading requests are answered from: the rows, read on the asking
//! thread's own connection.
//!
//! **State owned:** none; it holds the parts it reads through. A node is a row, and the
//! row's place is the only place.
//!
//! **Answers for:** lookup, getattr, the directory readings and the extended attributes
//! (`docs/design/mount.md` §4.1): one row by parent and name, or by local item id; the
//! local version alone says what the folder contains, with the three named exceptions of
//! `docs/design/sync.md` §3. A request that carries an open handle whose row is gone is
//! answered from the handle's file: getattr takes the `fh`.
//!
//! The rows of an answer are read in ONE read closure (`ReadConnections::read`), so one
//! read transaction; what it then stats in the backing directory it stats through
//! `PlaceChanges::stat_at_row_path`, a second closure, which never sleeps: a lookup and a
//! getattr wait for no place change, no listing's page and no step's commit. A stat that a
//! change crossed twice answers `RowPathStat::Crossed`: no blocks for that one answer.
//!
//! **Tested without the rest**, over the fixture (`item_fixture`):
// test: a_name_is_looked_up_by_one_read_of_the_local_place
// test: a_name_that_is_not_utf8_is_looked_up_as_it_was_given
// test: a_node_whose_row_is_gone_is_answered_from_the_file_of_the_handle_the_request_carries
// test: a_row_at_a_name_of_the_daemons_own_is_not_shown
// test: a_directory_lists_what_the_rows_show_in_it_and_reads_no_disk
// test: the_attributes_of_a_file_open_for_writing_are_read_from_its_writers_file
// test: the_state_attribute_is_the_rows_sync_state_and_whether_it_is_downloading
// test: the_item_id_attribute_is_the_bindings_and_absent_without_one
// test: the_sync_mark_is_read_from_the_row_the_running_steps_and_the_plans_answer
// test: a_lookup_in_a_node_that_is_no_shown_directory_has_the_directorys_errno
// test: a_lookup_while_a_place_change_is_under_way_does_not_wait_and_answers_no_blocks
// test: a_lookup_racing_renames_never_answers_the_blocks_of_another_items_file
// test: a_directory_has_the_time_of_the_backing_directory_when_it_is_on_disk_else_the_mounts_start
// test: a_file_on_disk_has_the_blocks_of_its_backing_file_and_one_not_on_disk_none
// test: a_directory_lists_neither_hidden_names_nor_what_the_folder_does_not_show_and_lists_ignored_names
// test: the_folders_own_attributes_are_the_roots_alone
// test: a_shortcuts_directory_says_the_access_to_its_shared_folder_and_nothing_else_does
// test: the_pin_attribute_of_a_directory_says_an_exception_below_it
// test: the_sync_mark_per_case
// test: the_state_attribute_of_a_directory_per_case
// test: the_sync_mark_of_a_directory_per_case
// test: a_directory_is_answered_by_what_is_below_it
// test: no_attribute_is_named_in_a_list_though_each_is_read_by_its_name

use std::ffi::OsStr;
use std::fs::File;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use fuser::{Errno, FileAttr};
use k1drive_fs::placeholder::{State, XATTR_DRIVE, XATTR_ITEM_ID, XATTR_PIN, XATTR_ROOT, XATTR_SHARED, XATTR_STATE, XATTR_SYNC};
use k1drive_tree::{CloudFileSystemId, ContentPresence, CountsBelow, FileSyncState, Item, ItemKind, LocalItemId, TreeError};

use super::access_mode_switch::{AccessMode, AccessModeSwitch};
use super::backing_directory::{BackingDirectory, EntryKind};
use super::directories_with_downloads::DirectoriesWithDownloads;
use super::item_attributes::{to_item_attributes, to_open_file_attributes, to_vanishing_attributes, BackingFileFacts, OpenFileFacts, SizeAndTimes};
use super::item_handles::OpenItemFile;
use super::place_changes::RowPathStat;
use crate::folder::disk::is_hidden_name;
use super::item_download_states::ItemDownloadStates;
use super::item_handles::ItemHandles;
use super::item_handles::Fh;
use super::place_changes::PlaceChanges;
use super::read_connections::ReadConnections;
use super::shared_folder_writability::{decide_item_writability, find_file_system_inside};
use crate::sync_parts::published_plan::{decide_is_shown_blocked, ItemAnswer, PublishedPlan};
use crate::sync_parts::running_steps::RunningSteps;
use crate::sync_parts::shared_folder_states::SharedFolderStates;

/// How the path of an item's local version is read: on the connection of the calling
/// thread of the mount, or through the writer, for the write-operation thread.
pub(super) type FindPath<'a> = &'a dyn Fn(LocalItemId) -> Result<Option<PathBuf>, TreeError>;

/// How the cloud file system inside a directory is read
/// (`shared_folder_writability::find_file_system_inside`), as [`FindPath`] is.
pub(super) type FindFileSystemInside<'a> = &'a dyn Fn(LocalItemId) -> Result<CloudFileSystemId, TreeError>;

/// What the rows say of a node id the kernel asks by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum NodeRow {
    /// The folder shows the item.
    Shown(Item),
    /// The row is there and has no local version: removed here and not sent yet, or an
    /// item of the cloud the folder does not show.
    NotShown,
    /// No row has the id.
    Gone,
}

/// The errno of a request by a node id whose row is `row`; `None` for a shown item. Pure.
/// `ESTALE` for a row that is gone and for one with no local version
/// (`docs/design/sync.md` §2.4): to the kernel the node is gone either way.
pub(super) fn decide_node_errno(row: &NodeRow) -> Option<Errno> {
    match row {
        NodeRow::Shown(_) => None,
        NodeRow::NotShown | NodeRow::Gone => Some(Errno::ESTALE),
    }
}

/// The errno of a lookup in a node whose row is `row`, before any name is looked at;
/// `None` for a directory the folder shows. The node's own errno ([`decide_node_errno`]),
/// and `ENOTDIR` for a file. Pure.
pub(super) fn decide_directory_errno(row: &NodeRow) -> Option<Errno> {
    match row {
        NodeRow::Shown(item) if item.kind == ItemKind::File => Some(Errno::ENOTDIR),
        row => decide_node_errno(row),
    }
}

/// What a row says of the folder's view of it.
pub(super) fn to_node_row(item: Option<Item>) -> NodeRow {
    match item {
        Some(item) if item.local.is_some() => NodeRow::Shown(item),
        Some(_) => NodeRow::NotShown,
        None => NodeRow::Gone,
    }
}

/// An error of the store under a reading request: logged, and `EIO` to the program.
fn to_store_errno(error: TreeError) -> Errno {
    tracing::warn!("the rows could not be read for a request of the kernel: {error}");
    Errno::EIO
}

/// What `fstat` says of the file a handle holds.
fn read_open_file_facts(file: &File) -> std::io::Result<OpenFileFacts> {
    let metadata = file.metadata()?;
    Ok(OpenFileFacts { size: metadata.size(), mtime: metadata.mtime(), mtime_nsec: metadata.mtime_nsec() as u32, blocks: metadata.blocks() })
}

/// What the rows and the daemon say of an item beside its row, for its extended
/// attributes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct XattrFacts {
    /// A pin holds for it: its own, or that of a directory above it.
    pub(super) is_pinned: bool,
    /// Of a directory a pin holds for: an item below it has an exception from the pin
    /// (`ItemReader::has_exception_below`).
    pub(super) has_exception_below: bool,
    /// It is left here: its name, or that of a directory above it, is ignored.
    pub(super) is_ignored: bool,
    /// Its whole content is being downloaded.
    pub(super) is_downloading: bool,
    /// A step runs for it.
    pub(super) has_running_step: bool,
    /// The plan's last answer for it.
    pub(super) answer: Option<ItemAnswer>,
    /// The step memory keeps a refusal for good of it as it is (`ItemMemory::refusal`).
    pub(super) has_refusal_for_good: bool,
    /// Of a directory: what its row counts below it (`ItemReader::find_counts_below`).
    pub(super) counts_below: CountsBelow,
    /// Of a directory: a file below it is being downloaded
    /// (`DirectoriesWithDownloads::is_downloading_below`).
    pub(super) is_downloading_below: bool,
    /// Of a directory: an item below it is shown as blocked
    /// (`PublishedPlan::is_blocked_below`).
    pub(super) is_blocked_below: bool,
    /// Of a shortcut's directory: the account's access to its shared folder
    /// (`SharedFolderStates::find`), `Unknown` until read; `None` for any other item.
    pub(super) shared_access: Option<k1drive_cloud::ItemAccess>,
}

/// The names of the attributes an item may have: each is read by its name, and `listxattr`
/// names none of them ([`ItemLookup::list_xattr_names`]).
const ITEM_XATTR_NAMES: [&str; 5] = [XATTR_ITEM_ID, XATTR_STATE, XATTR_PIN, XATTR_SYNC, XATTR_SHARED];
/// The names of the folder's own attributes: on the root alone, read from the backing
/// directory, where the folder's registration wrote them.
const FOLDER_XATTR_NAMES: [&str; 2] = [XATTR_ROOT, XATTR_DRIVE];

/// The value of the attribute `name` of `item`, which the folder shows; `None` for an
/// attribute the item has not. Pure.
///
/// - its cloud item id: an item with a binding has it;
/// - its state: a file with a binding has it ([`decide_state_attribute`]), and a
///   directory with one, by what is below it ([`decide_directory_state`]);
/// - its pin: on what a pin holds for, `partial` on a directory with an exception below it
///   and `1` on everything else; absent where no pin holds;
/// - its sync mark: [`decide_sync_mark`], and a directory's by what is below it too
///   ([`decide_directory_sync_mark`]);
/// - its share: on a shortcut's directory, the account's access to the shared folder.
pub(super) fn decide_xattr_value(name: &str, item: &Item, facts: &XattrFacts) -> Option<Vec<u8>> {
    let own_sync_mark = || decide_sync_mark(item, facts.is_ignored, facts.has_running_step, facts.answer.as_ref(), facts.has_refusal_for_good);
    let value: &str = match (name, item.kind) {
        (XATTR_ITEM_ID, _) => item.cloud_item.as_ref()?.item_id.as_str(),
        (XATTR_STATE, ItemKind::File) => decide_state_attribute(item.file_sync_state(), facts.is_downloading)?.as_str(),
        (XATTR_STATE, ItemKind::Directory) => decide_directory_state(item.cloud_item.is_some(), facts.is_pinned, facts.is_downloading_below, facts.counts_below)?.as_str(),
        (XATTR_PIN, ItemKind::Directory) if facts.is_pinned && facts.has_exception_below => "partial",
        (XATTR_PIN, _) if facts.is_pinned => "1",
        (XATTR_SYNC, ItemKind::File) => own_sync_mark()?.as_str(),
        (XATTR_SYNC, ItemKind::Directory) => decide_directory_sync_mark(own_sync_mark(), facts.is_blocked_below, facts.counts_below.unsent_items)?.as_str(),
        (XATTR_SHARED, ItemKind::Directory) => facts.shared_access?.as_str(),
        _ => return None,
    };
    Some(value.as_bytes().to_vec())
}

/// What `user.k1drive.state` says of an item whose row says `sync_state`
/// (`Item::file_sync_state`): `None` for what is no file of the cloud (a directory, a file
/// with no binding, an item the folder does not show); `hydrating` while its whole
/// content is being downloaded; else `online-only` for content that is not on disk and
/// `hydrated` for content that is. Pure. Of the two facts both its callers have: the
/// attribute's answer from the row, and the status of a path for the bus
/// (`ItemPathStatus::find_state_attribute`), which keeps no row.
pub(super) fn decide_state_attribute(sync_state: Option<FileSyncState>, is_downloading: bool) -> Option<State> {
    match sync_state? {
        FileSyncState::LocalOnly => None,
        _ if is_downloading => Some(State::Hydrating),
        FileSyncState::Synced | FileSyncState::ModifiedHere => Some(State::Hydrated),
        FileSyncState::RemoteOnly => Some(State::OnlineOnly),
    }
}

/// What `user.k1drive.state` says of a directory the folder shows, by what is below it
/// at any depth (`docs/design/desktop.md` §11.1): `None` for one with no binding, which
/// the cloud has not yet; `hydrating` while a file below it is being downloaded
/// (`is_downloading_below`); else `online-only` while files below it are not on disk; else
/// `hydrated`: every file below it is on disk. An empty one, with no file of the cloud below
/// it, keeps nothing on this device: `online-only`, but `hydrated` where a pin holds for it
/// (`is_pinned`), which keeps on disk whatever comes. Pure.
pub(super) fn decide_directory_state(is_bound: bool, is_pinned: bool, is_downloading_below: bool, below: CountsBelow) -> Option<State> {
    match below {
        _ if !is_bound => None,
        _ if is_downloading_below => Some(State::Hydrating),
        CountsBelow { online_only_files: 1.., .. } => Some(State::OnlineOnly),
        CountsBelow { files: 0, .. } if !is_pinned => Some(State::OnlineOnly),
        _ => Some(State::Hydrated),
    }
}

/// An item the folder shows: the attributes it is answered with.
#[derive(Debug, Clone)]
pub(super) struct ShownEntry {
    pub(super) attributes: FileAttr,
}

impl ShownEntry {
    /// The item's local item id: the node id it is answered with.
    #[cfg(test)]
    pub(super) fn local_item_id(&self) -> LocalItemId {
        LocalItemId::new(self.attributes.ino.0 as i64)
    }
}

/// The answers to the kernel's reading requests.
pub(super) struct ItemLookup {
    read_connections: Arc<ReadConnections>,
    place_changes: Arc<PlaceChanges>,
    item_handles: Arc<ItemHandles>,
    download_states: Arc<ItemDownloadStates>,
    /// Which directories have a download below them: a directory's `hydrating`.
    directories_with_downloads: Arc<DirectoriesWithDownloads>,
    access_mode_switch: Arc<AccessModeSwitch>,
    /// Which folders shared with the account take no change: what is below one has no write
    /// bit.
    shared_folder_states: Arc<SharedFolderStates>,
    /// Which steps run: the sync mark's `uploading`.
    running_steps: Arc<RunningSteps>,
    /// The plan's last answers: the sync mark's `blocked`.
    published_plan: Arc<PublishedPlan>,
    /// The folder's own attributes (`user.k1drive.root`, `user.k1drive.drive`) are
    /// read from it, and nothing else: every entry is reached through `place_changes`.
    backing_directory: Arc<BackingDirectory>,
    /// Unix seconds: the time of a directory that has none of its own.
    mount_started_at: i64,
}

impl ItemLookup {
    /// Made by the mount's build.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        read_connections: Arc<ReadConnections>,
        place_changes: Arc<PlaceChanges>,
        item_handles: Arc<ItemHandles>,
        download_states: Arc<ItemDownloadStates>,
        directories_with_downloads: Arc<DirectoriesWithDownloads>,
        access_mode_switch: Arc<AccessModeSwitch>,
        shared_folder_states: Arc<SharedFolderStates>,
        running_steps: Arc<RunningSteps>,
        published_plan: Arc<PublishedPlan>,
        backing_directory: Arc<BackingDirectory>,
        mount_started_at: i64,
    ) -> Self {
        Self { read_connections, place_changes, item_handles, download_states, directories_with_downloads, access_mode_switch, shared_folder_states, running_steps, published_plan, backing_directory, mount_started_at }
    }

    /// The cloud file system inside `directory`, on the connection of the calling thread.
    fn find_file_system_inside(&self, directory: LocalItemId) -> Result<CloudFileSystemId, TreeError> {
        self.read_connections.read(|reader| find_file_system_inside(reader, directory))
    }

    /// The access mode `item` is shown with: the folder's, and read-only in a folder shared with
    /// the account that takes no change (`decide_item_writability`): of a file by its row, of a
    /// directory by what is in it, read with `find_inside` only while some shared folder takes
    /// none. A reading that fails is logged and shows the folder's mode.
    fn find_access_mode(&self, item: &Item, find_inside: FindFileSystemInside<'_>) -> AccessMode {
        let folder = self.access_mode_switch.access_mode();
        let unwritable = self.shared_folder_states.list_unwritable();
        if folder == AccessMode::ReadOnly || unwritable.is_empty() {
            return folder;
        }
        let file_system = match item.kind {
            ItemKind::File => Ok(item.cloud_file_system),
            ItemKind::Directory => find_inside(item.local_item_id),
        };
        match file_system {
            Ok(file_system) => decide_item_writability(folder, file_system, &unwritable),
            Err(error) => {
                tracing::warn!("the file system in directory {} could not be read for its write bits: {error}", item.local_item_id);
                folder
            }
        }
    }

    /// The row of `node`, as the folder shows it or not. Calls `ItemReader::find_item` on
    /// the thread's connection. An error of the store is `EIO`.
    pub(super) fn find_node_row(&self, node: LocalItemId) -> Result<NodeRow, Errno> {
        self.read_connections.read(|reader| reader.find_item(node)).map(to_node_row).map_err(to_store_errno)
    }

    /// The item the folder shows as `node`, or the errno [`decide_node_errno`] gives.
    pub(super) fn find_shown_item(&self, node: LocalItemId) -> Result<Item, Errno> {
        match self.find_node_row(node)? {
            NodeRow::Shown(item) => Ok(item),
            row => Err(decide_node_errno(&row).unwrap_or(Errno::ESTALE)),
        }
    }

    /// Lookup: the entry under `name` in `directory`. Calls `ItemReader::find_item_at`
    /// (one read of the index by parent and name), then [`describe`](Self::describe).
    /// `ENOENT` for no such name and for a name the mount hides
    /// (`folder::disk::is_hidden_name`: an entry no row says, a row the check at start set
    /// aside, a temporary name of an exchange); the directory's own errno when its row
    /// is not a shown directory (`docs/design/mount.md` §4.2).
    ///
    /// The directory's row and the name's are read in one read closure: of one moment.
    pub(super) fn find_entry(&self, directory: LocalItemId, name: &OsStr) -> Result<ShownEntry, Errno> {
        let (directory_row, item) = self
            .read_connections
            .read(|reader| {
                let directory_row = to_node_row(reader.find_item(directory)?);
                let item = match decide_directory_errno(&directory_row) {
                    None if !is_hidden_name(name) => reader.find_item_at(directory, name)?,
                    None | Some(_) => None,
                };
                Ok((directory_row, item))
            })
            .map_err(to_store_errno)?;
        if let Some(errno) = decide_directory_errno(&directory_row) {
            return Err(errno);
        }
        self.describe(item.ok_or(Errno::ENOENT)?)
    }

    /// The path of the local version of `node`, on the calling thread's connection: how a
    /// thread of the mount finds a backing file.
    fn find_path(&self, node: LocalItemId) -> Result<Option<PathBuf>, TreeError> {
        self.read_connections.read(|reader| reader.find_path(node))
    }

    /// Getattr: the attributes of `node`. A shown item: [`describe`](Self::describe). A
    /// row that is gone or not shown: when the request carries a handle with a file
    /// (`fh`: a writer's, a reader's backing file), the attributes of that file by
    /// `fstat`, under the node id asked; otherwise `ESTALE`.
    pub(super) fn find_attributes(&self, node: LocalItemId, fh: Option<Fh>) -> Result<FileAttr, Errno> {
        self.describe_node(self.find_node_row(node)?, node, fh, &|node| self.find_path(node), &|directory| self.find_file_system_inside(directory))
    }

    /// The attributes getattr answers for `node`, whose row was read as `row`, with the
    /// path of a backing file found by `find_path`
    /// ([`find_attributes`](Self::find_attributes) reads both on the connection of a
    /// thread of the mount). For the write-operation thread, which answers a truncation
    /// and a time set "as getattr answers" and reads its rows through the writer: it has
    /// no connection here, and must see the row it wrote a moment ago.
    pub(super) fn describe_node(&self, row: NodeRow, node: LocalItemId, fh: Option<Fh>, find_path: FindPath<'_>, find_inside: FindFileSystemInside<'_>) -> Result<FileAttr, Errno> {
        let row = match row {
            NodeRow::Shown(item) => return Ok(self.describe_through(item, find_path, find_inside)?.attributes),
            row => row,
        };
        let errno = decide_node_errno(&row).unwrap_or(Errno::ESTALE);
        // The handle's file, when the handle is one of this node's and has a file.
        let backing_file = match fh.and_then(|fh| self.item_handles.find_file(fh)) {
            Some(OpenItemFile::Writing { item, backing_file } | OpenItemFile::ReadingBackingFile { item, backing_file }) if item == node => backing_file,
            Some(_) | None => return Err(errno),
        };
        let facts = read_open_file_facts(&backing_file).map_err(|error| super::errno::to_errno(&error))?;
        Ok(to_open_file_attributes(node, self.access_mode_switch.access_mode(), &facts))
    }

    /// Readdir and readdirplus: what the folder shows in `directory`, by name, the
    /// names the mount hides left out. Calls `ItemReader::list_children`; the backing
    /// directory is not read (`docs/design/sync.md` §3). A node that is no directory lists nothing.
    /// The directory's row and its entries are read in one read closure. A node whose
    /// row is gone or shows nothing has the node's errno.
    pub(super) fn list_entries(&self, directory: LocalItemId) -> Result<Vec<Item>, Errno> {
        let (directory_row, mut listed) = self
            .read_connections
            .read(|reader| {
                let directory_row = to_node_row(reader.find_item(directory)?);
                let listed = match &directory_row {
                    NodeRow::Shown(item) if item.kind == ItemKind::Directory => reader.list_children(directory)?,
                    NodeRow::Shown(_) | NodeRow::NotShown | NodeRow::Gone => Vec::new(),
                };
                Ok((directory_row, listed))
            })
            .map_err(to_store_errno)?;
        if let Some(errno) = decide_node_errno(&directory_row) {
            return Err(errno);
        }
        listed.retain(|item| item.local.as_ref().and_then(|local| local.place.as_ref()).is_some_and(|place| !is_hidden_name(&place.name)));
        Ok(listed)
    }

    /// What the backing directory says of `item`, where the design lets it speak: the
    /// writer's file for size and times when `ItemHandles::find_writer_file` has one (an
    /// `fstat` of the handle, no path); the blocks of a file whose content is on disk and
    /// the time of a directory, by one `stat` through `PlaceChanges::stat_at_row_path`
    /// with `ItemReader::find_path` (`docs/design/mount.md` §3.2). Nothing is read for a file that is
    /// not on disk. Each answer of the stat is told apart (`place_changes::RowPathStat`):
    /// `Crossed` and `NoRow` answer no blocks; so does `NothingOnDisk` — a file the row
    /// says is on disk and the disk has not: the open says so, not the attributes.
    ///
    /// The blocks of a file open for writing are its writer's file's too, by the same
    /// `fstat`: no path is looked at for it. An error of the store or of the `fstat` is
    /// logged and answers no facts: the attributes are then the row's.
    ///
    /// The path of the item's local version is found by `find_path`: the one reading of
    /// these facts, for a thread of the mount and for the write-operation thread alike.
    pub(super) fn read_backing_file_facts(&self, item: &Item, find_path: FindPath<'_>) -> BackingFileFacts {
        let no_facts = BackingFileFacts { size_and_times: SizeAndTimes::OfLocalContent, blocks: 0, directory_mtime: None };
        if item.local.is_none() {
            return no_facts;
        }
        let node = item.local_item_id;
        if item.kind == ItemKind::File {
            if let Some(writer_file) = self.item_handles.find_writer_file(node) {
                match read_open_file_facts(&writer_file) {
                    Ok(facts) => return BackingFileFacts { size_and_times: SizeAndTimes::OfWritersFile { size: facts.size, mtime: facts.mtime, mtime_nsec: facts.mtime_nsec }, blocks: facts.blocks, directory_mtime: None },
                    Err(error) => tracing::warn!("the file a program writes item {node} into could not be asked for its size: {error}"),
                }
            }
            if item.content_presence == ContentPresence::NotOnDisk {
                return no_facts;
            }
        }
        let stat = self.place_changes.stat_at_row_path(|| Ok(find_path(node)?.map(|path| (path, ()))));
        match (stat, item.kind) {
            (Ok(RowPathStat::Facts { facts, row: () }), ItemKind::File) if facts.kind == EntryKind::File => BackingFileFacts { blocks: facts.blocks, ..no_facts },
            (Ok(RowPathStat::Facts { facts, row: () }), ItemKind::Directory) if facts.kind == EntryKind::Directory => {
                let modified = facts.modified.duration_since(UNIX_EPOCH).unwrap_or_default();
                BackingFileFacts { directory_mtime: Some((modified.as_secs() as i64, modified.subsec_nanos())), ..no_facts }
            }
            // An entry of the other kind is not the item's: the check at start says so.
            (Ok(RowPathStat::Facts { .. } | RowPathStat::NoRow | RowPathStat::Crossed { .. } | RowPathStat::NothingOnDisk { .. }), _) => no_facts,
            (Err(error), _) => {
                tracing::warn!("the path of item {node} could not be read for its attributes: {error}");
                no_facts
            }
        }
    }

    /// `item` with its attributes: [`read_backing_file_facts`](Self::read_backing_file_facts),
    /// the access mode, and `item_attributes::to_item_attributes`. Called for lookup,
    /// getattr and each name of a readdirplus.
    /// `ESTALE` for an item the folder does not show.
    pub(super) fn describe(&self, item: Item) -> Result<ShownEntry, Errno> {
        self.describe_through(item, &|node| self.find_path(node), &|directory| self.find_file_system_inside(directory))
    }

    /// [`describe`](Self::describe), with the path of the item's local version found by
    /// `find_path`: for the reply of a write operation, made on the write-operation
    /// thread.
    pub(super) fn describe_through(&self, item: Item, find_path: FindPath<'_>, find_inside: FindFileSystemInside<'_>) -> Result<ShownEntry, Errno> {
        let facts = self.read_backing_file_facts(&item, find_path);
        let attributes = to_item_attributes(&item, self.find_access_mode(&item, find_inside), &facts, self.mount_started_at).ok_or(Errno::ESTALE)?;
        Ok(ShownEntry { attributes })
    }

    /// The attributes the bridge's own lookup is answered for a name that is vanishing
    /// (`item_announcements::AnnouncedName::Vanishing`), in the folder's access mode. No
    /// row is read: the rows do not show the item at that name any more.
    pub(super) fn describe_vanishing(&self, item: LocalItemId, kind: ItemKind) -> FileAttr {
        to_vanishing_attributes(item, kind, self.access_mode_switch.access_mode(), self.mount_started_at)
    }

    /// The shown item `node` and what its attributes named `wanted` are decided from (all
    /// of them for `None`), the row's part in one read closure. What a name does not need
    /// is not read: the pin for the pin alone, whether the item is left here for the
    /// sync mark of an item that is unsent and has no binding (an item the cloud has is
    /// never left here), what is below a directory for its state and its sync mark, and the
    /// shared folder shown at a directory for the account's access to it.
    fn read_xattr_facts(&self, node: LocalItemId, wanted: Option<&str>) -> Result<(Item, XattrFacts), Errno> {
        let wants = |name: &str| wanted.is_none_or(|wanted| wanted == name);
        let (row, is_pinned, has_exception_below, is_ignored, has_refusal_for_good, counts_below, shared_folder) = self
            .read_connections
            .read(|reader| {
                let row = to_node_row(reader.find_item(node)?);
                let NodeRow::Shown(item) = &row else { return Ok((row, false, false, false, false, CountsBelow::default(), None)) };
                let is_directory = item.kind == ItemKind::Directory;
                let counts_below = match is_directory && (wants(XATTR_STATE) || wants(XATTR_SYNC)) {
                    true => reader.find_counts_below(node)?,
                    false => CountsBelow::default(),
                };
                // An empty directory's state is read from its pin too.
                let is_pinned = (wants(XATTR_PIN) || (is_directory && wants(XATTR_STATE) && counts_below.files == 0)) && reader.is_pinned(node)?;
                let has_exception_below = is_directory && wants(XATTR_PIN) && is_pinned && reader.has_exception_below(node)?;
                let is_ignored = wants(XATTR_SYNC) && item.unsent_since.is_some() && item.cloud_item.is_none() && reader.is_ignored(node)?;
                let has_refusal_for_good = wants(XATTR_SYNC) && item.unsent_since.is_some() && reader.find_item_memory(node)?.refusal.is_some();
                let shared_folder = match is_directory && wants(XATTR_SHARED) {
                    true => reader.read_cloud_file_systems()?.find_shown_at(node).map(|shared| shared.id),
                    false => None,
                };
                Ok((row, is_pinned, has_exception_below, is_ignored, has_refusal_for_good, counts_below, shared_folder))
            })
            .map_err(to_store_errno)?;
        let item = match row {
            NodeRow::Shown(item) => item,
            row => return Err(decide_node_errno(&row).unwrap_or(Errno::ESTALE)),
        };
        let is_unsent = wants(XATTR_SYNC) && item.unsent_since.is_some();
        let facts = XattrFacts {
            is_pinned,
            has_exception_below,
            is_ignored,
            is_downloading: wants(XATTR_STATE) && self.download_states.is_downloading(node),
            has_running_step: is_unsent && self.running_steps.has_running_step(node),
            answer: if is_unsent { self.published_plan.find_answer(node) } else { None },
            has_refusal_for_good,
            counts_below,
            is_downloading_below: item.kind == ItemKind::Directory && wants(XATTR_STATE) && self.directories_with_downloads.is_downloading_below(node),
            is_blocked_below: item.kind == ItemKind::Directory && wants(XATTR_SYNC) && self.published_plan.is_blocked_below(node),
            shared_access: shared_folder.map(|shared| self.shared_folder_states.find(shared).access.map_or(k1drive_cloud::ItemAccess::Unknown, |reading| reading.access)),
        };
        Ok((item, facts))
    }

    /// Getxattr: the value of the attribute `name` of `node`: the folder's own on the
    /// root; the binding's item id; the state, from `Item::file_sync_state` and
    /// `ItemDownloadStates::is_downloading`, and a directory's from what is below it; the
    /// pin, from `ItemReader::is_pinned`, and a directory's from
    /// `ItemReader::has_exception_below` too; the sync mark, from [`decide_sync_mark`] with
    /// `RunningSteps::has_running_step` and `PublishedPlan::find_answer`, and a
    /// directory's from what is below it too. `ENODATA` for an attribute the item has not.
    /// `ESTALE` for a node whose row is gone or shows nothing.
    pub(super) fn find_xattr(&self, node: LocalItemId, name: &OsStr) -> Result<Vec<u8>, Errno> {
        let name = name.to_str().ok_or(Errno::ENODATA)?;
        if node == LocalItemId::ROOT && FOLDER_XATTR_NAMES.contains(&name) {
            return self.backing_directory.read_folder_attribute(name).map(String::into_bytes).ok_or(Errno::ENODATA);
        }
        if !ITEM_XATTR_NAMES.contains(&name) {
            return Err(Errno::ENODATA);
        }
        let (item, facts) = self.read_xattr_facts(node, Some(name))?;
        decide_xattr_value(name, &item, &facts).ok_or(Errno::ENODATA)
    }

    /// Listxattr: no name, whatever `node` has. The attributes are the daemon's account of
    /// an item of THIS folder — its item of the cloud, its state, its pin, the folder's own
    /// registration — and are read by name ([`find_xattr`](Self::find_xattr)) by who knows
    /// them: Dolphin's plugin, `k1drivectl`. A program that copies a file with its
    /// attributes (`mv` to another filesystem, `cp -a`, an archiver) asks for the list and
    /// writes every name of it on the copy; a copy that carried them would say outside the
    /// folder, in another sync folder, or back in this one beside the original, that it is
    /// an item of the cloud which it is not. `ESTALE` for a node whose row is gone or shows
    /// nothing, as every request by a node.
    ///
    /// Only the row is read, for the `ESTALE`: `ls -l` and a file manager ask this of every
    /// file of a directory, and nothing an attribute is decided from (the pin above all) is
    /// worth reading for a list that names none.
    pub(super) fn list_xattr_names(&self, node: LocalItemId) -> Result<Vec<&'static str>, Errno> {
        match self.read_connections.read(|reader| reader.find_item(node)).map(to_node_row).map_err(to_store_errno)? {
            NodeRow::Shown(_) => Ok(Vec::new()),
            row => Err(decide_node_errno(&row).unwrap_or(Errno::ESTALE)),
        }
    }
}

/// What `user.k1drive.sync` says of a file: what Dolphin's emblem reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SyncMark {
    /// Unsent, and nothing runs for it.
    Pending,
    /// A step towards the cloud runs for it.
    Uploading,
    /// It waits for the user.
    Blocked,
}

impl SyncMark {
    /// The attribute's value, as Dolphin's emblem plugin and `k1drivectl` read it.
    pub(super) fn as_str(self) -> &'static str {
        match self {
            SyncMark::Pending => "pending",
            SyncMark::Uploading => "uploading",
            SyncMark::Blocked => "blocked",
        }
    }
}

/// The sync mark of `item`, a file or a directory the folder shows, by itself alone: `None` for an item
/// that agrees (`unsent_since` is none) or is left here (`is_ignored`, or the plan's
/// answer leaves it out by a rule); `Uploading` while a step runs for it; `Blocked` by
/// the one rule the queue's word goes by too
/// (`sync_parts::published_plan::decide_is_shown_blocked`: a refusal for good the step
/// memory keeps, or a wait for the user that neither is held, nor waits for space, nor
/// goes up by itself); else `Pending` — a wait for a time, another item or a listing
/// among it, an item the check at start left, one the plan is at fault about (neither is
/// called blocked), and an item the last plan was not given.
/// Pure. The mount answers the attribute; nothing is written on disk
/// (`docs/design/mount.md` §3.5). Since nothing is written, a change of the
/// mark reaches whoever watches the folder only when it is announced
/// (`FolderSteps::announce_marks_changed`, by the plan's task).
///
/// `is_ignored` is `ItemReader::is_ignored`: the row alone says only whether the item's
/// OWN name is ignored, and the plan is not given an item that is left here, so it has
/// no answer to tell one below an ignored directory by.
pub(super) fn decide_sync_mark(item: &Item, is_ignored: bool, has_running_step: bool, answer: Option<&ItemAnswer>, has_refusal_for_good: bool) -> Option<SyncMark> {
    if item.local.is_none() || item.unsent_since.is_none() || is_ignored {
        return None;
    }
    match answer {
        Some(ItemAnswer::Excluded(_)) => None,
        _ if has_running_step => Some(SyncMark::Uploading),
        // The one rule the queue's word goes by too.
        _ if decide_is_shown_blocked(answer, has_refusal_for_good) => Some(SyncMark::Blocked),
        Some(ItemAnswer::Planned(_) | ItemAnswer::Waiting(_) | ItemAnswer::Fault(_)) | None => Some(SyncMark::Pending),
    }
}

/// The sync mark of a directory the folder shows, by its own (`own`, [`decide_sync_mark`])
/// and by what is below it at any depth (`docs/design/desktop.md` §11.1): `Blocked` when
/// it is blocked itself or an item below it is (`is_blocked_below`); else its own
/// `Uploading` or `Pending`; else `Pending` while `unsent_items_below` items below it
/// are unsent; else none. Pure.
pub(super) fn decide_directory_sync_mark(own: Option<SyncMark>, is_blocked_below: bool, unsent_items_below: u64) -> Option<SyncMark> {
    match (own, is_blocked_below, unsent_items_below) {
        (Some(SyncMark::Blocked), _, _) | (_, true, _) => Some(SyncMark::Blocked),
        (Some(own), false, _) => Some(own),
        (None, false, 0) => None,
        (None, false, _) => Some(SyncMark::Pending),
    }
}

#[cfg(test)]
mod tests;
