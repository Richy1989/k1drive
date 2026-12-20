use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use k1drive_fs::placeholder::{self, State, XATTR_CLOUD_FILE_SYSTEM, XATTR_CONTENT_TAG, XATTR_ITEM_ID, XATTR_STATE};
use k1drive_tree::{
    make_sync_plan, ChangeCursor, ChangePageEnd, CloudChange, CloudContent, CloudItemKind, CloudItemState, ContentPresence, ContentVersion, DriveId, FileSyncState, Item, ItemKind, ItemPlace, LocalItemId,
    LocalVersionChange, CloudItemId, CloudItemReference, CloudStep, CloudFileSystemId, Placement, SyncPlan, SyncPlanInput, SyncStep, TreeStore,
};

use super::{BackingDirectoryCheck, DiskFinding, DiskFindings, UnresolvedReason};
use crate::mount::backing_directory::BackingDirectory;
use crate::mount::upload_rules::tests::rules;
use crate::mount::upload_rules::UploadRules;

mod changes_made_by_hand;
mod convergence;
mod cost;
mod own_marks;
mod place_change_deaths;
mod rebuilt_store;
mod table_rows;
mod unread_parts;

const ROOT: LocalItemId = LocalItemId::ROOT;

/// The time every file of a test is last modified at, unless the test says another.
const MTIME: i64 = 1_700_000_000;

/// A backing directory under no mount and a store in memory: what the check is run over.
pub(super) struct Folder {
    dir: tempfile::TempDir,
    backing_directory: BackingDirectory,
    pub(super) store: TreeStore,
    upload_rules: UploadRules,
    drive_id: DriveId,
}

pub(super) fn folder() -> Folder {
    let dir = tempfile::tempdir().unwrap();
    let backing_directory = BackingDirectory::open(dir.path()).unwrap();
    Folder { dir, backing_directory, store: store_with_listed_root(), upload_rules: rules(), drive_id: DriveId::new("d1").unwrap() }
}

/// A store in memory that knows its drive, `d1`, whose root, `ROOT`, a full listing told of
/// and ended: nothing else has a row.
fn store_with_listed_root() -> TreeStore {
    let mut store = TreeStore::in_memory().unwrap();
    store.set_drive_id("d1").unwrap();
    let listing = store.item_store().begin_full_listing(CloudFileSystemId::OWN).unwrap();
    let root = CloudChange::Root(listed_state("ROOT", None, "", None, "e-R"));
    let outcome = store.item_store().write_listed_changes(listing.id, &[root], listing.began_at_count, &ChangePageEnd::UpToDate(ChangeCursor::new("link-0"))).unwrap();
    assert!(outcome.is_cursor_written());
    store
}

/// The item `id` of `d1` as a listing gives it: in `parent` under `name`, a file with
/// `content` or else a directory, with the item tag `item_tag`, placed.
fn listed_state(id: &str, parent: Option<&str>, name: &str, content: Option<CloudContent>, item_tag: &str) -> CloudItemState {
    CloudItemState {
        item: reference("d1", id),
        parent: parent.map(|parent| reference("d1", parent)),
        name: name.to_owned(),
        kind: if content.is_some() { CloudItemKind::File } else { CloudItemKind::Directory },
        content,
        item_tag: Some(item_tag.into()),
        placement: Placement::Placed,
        child_count: None,
        created_at: None,
        web_link_extension: None,
        shortcut_target: None,
    }
}

pub(super) fn reference(drive: &str, id: &str) -> CloudItemReference {
    CloudItemReference { drive_id: DriveId::new(drive).unwrap(), item_id: CloudItemId::new(id) }
}

pub(super) fn set_mtime(path: &Path, seconds: i64) {
    let file = fs::File::open(path).unwrap();
    placeholder::set_mtime(&file, UNIX_EPOCH + Duration::from_secs(seconds as u64)).unwrap();
}

/// The findings a check wrote, each with how many, without those it has none of.
pub(super) fn found(findings: &DiskFindings) -> Vec<(DiskFinding, usize)> {
    DiskFinding::ALL.into_iter().map(|finding| (finding, findings.count(finding))).filter(|(_, count)| *count > 0).collect()
}

impl Folder {
    pub(super) fn disk(&self, rel: impl AsRef<Path>) -> PathBuf {
        self.dir.path().join(rel)
    }

    // What a person does by hand in the backing directory while no daemon runs.

    /// A file with these bytes, last modified at [`MTIME`].
    pub(super) fn write(&self, rel: impl AsRef<Path>, bytes: &[u8]) {
        let path = self.disk(rel);
        let _ = fs::remove_file(&path);
        fs::write(&path, bytes).unwrap();
        set_mtime(&path, MTIME);
    }

    pub(super) fn make_directory(&self, rel: impl AsRef<Path>) {
        fs::create_dir(self.disk(rel)).unwrap();
    }

    pub(super) fn rename(&self, from: impl AsRef<Path>, to: impl AsRef<Path>) {
        fs::rename(self.disk(from), self.disk(to)).unwrap();
    }

    /// Marks the file as the whole copy of the cloud file `id`, of the content tag `c-<id>`.
    pub(super) fn mark_copy(&self, rel: impl AsRef<Path>, id: &str) {
        let path = self.disk(rel);
        xattr::set(&path, XATTR_ITEM_ID, id.as_bytes()).unwrap();
        xattr::set(&path, XATTR_STATE, State::Hydrated.as_str().as_bytes()).unwrap();
        xattr::set(&path, XATTR_CONTENT_TAG, format!("c-{id}").as_bytes()).unwrap();
    }

    /// A copy of the file at `from` made at `to` as `cp -a` makes it: the bytes, the time
    /// and the marks.
    pub(super) fn copy_with_marks(&self, from: impl AsRef<Path>, to: impl AsRef<Path>) {
        let (from, to) = (self.disk(from), self.disk(to));
        fs::copy(&from, &to).unwrap();
        fs::set_permissions(&to, fs::Permissions::from_mode(0o644)).unwrap();
        for mark in [XATTR_ITEM_ID, XATTR_STATE, XATTR_CONTENT_TAG] {
            if let Some(value) = xattr::get(&from, mark).unwrap() {
                xattr::set(&to, mark, &value).unwrap();
            }
        }
        set_mtime(&to, fs::metadata(&from).unwrap().mtime());
    }

    /// One more name of the file at `from`, as `ln` makes it.
    pub(super) fn link(&self, from: impl AsRef<Path>, to: impl AsRef<Path>) {
        fs::hard_link(self.disk(from), self.disk(to)).unwrap();
    }

    /// Whether the file is marked whole, and the content tag it is marked with.
    pub(super) fn copy_marks_of(&self, rel: impl AsRef<Path>) -> (bool, Option<String>) {
        let path = self.disk(rel);
        let is_whole = xattr::get(&path, XATTR_STATE).unwrap().as_deref() == Some(State::Hydrated.as_str().as_bytes());
        (is_whole, xattr::get(&path, XATTR_CONTENT_TAG).unwrap().map(|content_tag| String::from_utf8(content_tag).unwrap()))
    }

    pub(super) fn mark_directory(&self, rel: impl AsRef<Path>, id: &str) {
        xattr::set(self.disk(rel), XATTR_ITEM_ID, id.as_bytes()).unwrap();
    }

    /// The shared folder the directory at `rel` is marked as showing.
    pub(super) fn shared_folder_mark_of(&self, rel: impl AsRef<Path>) -> Option<String> {
        xattr::get(self.disk(rel), XATTR_CLOUD_FILE_SYSTEM).unwrap().map(|mark| String::from_utf8(mark).unwrap())
    }

    pub(super) fn mark_shared_folder(&self, rel: impl AsRef<Path>, mark: &str) {
        xattr::set(self.disk(rel), XATTR_CLOUD_FILE_SYSTEM, mark.as_bytes()).unwrap();
    }

    pub(super) fn mark_of(&self, rel: impl AsRef<Path>) -> Option<String> {
        xattr::get(self.disk(rel), XATTR_ITEM_ID).unwrap().map(|id| String::from_utf8(id).unwrap())
    }

    // The rows.

    pub(super) fn item(&mut self, id: LocalItemId) -> Item {
        self.store.item_store().find_item(id).unwrap().unwrap_or_else(|| panic!("item {id} has no row"))
    }

    /// The item the folder shows at `rel`.
    pub(super) fn row(&mut self, rel: impl AsRef<Path>) -> Option<Item> {
        let mut at = self.item(ROOT);
        for name in rel.as_ref().components() {
            at = self.store.item_store().find_item_at(at.local_item_id, name.as_os_str()).unwrap()?;
        }
        Some(at)
    }

    pub(super) fn id(&mut self, rel: impl AsRef<Path>) -> LocalItemId {
        let rel = rel.as_ref();
        self.row(rel).unwrap_or_else(|| panic!("no row at {rel:?}")).local_item_id
    }

    pub(super) fn rows(&mut self) -> Vec<Item> {
        self.store.item_store().list_items().unwrap()
    }

    pub(super) fn place(&mut self, rel: &Path) -> ItemPlace {
        let parent = self.id(rel.parent().unwrap());
        ItemPlace { parent_local_item_id: parent, name: rel.file_name().unwrap().to_owned() }
    }

    /// The row a write operation of the mount makes for what is at `rel`: an item the cloud
    /// does not have, a file with the size and time the disk has.
    pub(super) fn make_row(&mut self, rel: impl AsRef<Path>, kind: ItemKind, content: Option<ContentVersion>) -> LocalItemId {
        let place = self.place(rel.as_ref());
        let is_name_ignored = self.upload_rules.is_name_ignored(&place.name);
        self.store.item_store().apply(&LocalVersionChange::Made { kind, place, content, is_name_ignored, replaced: None }).unwrap()
    }

    /// The row of `id` as it is once the cloud has the item as `cloud_id` and the two
    /// sides agree: bound, its synced place and its place in the cloud the local one, and for
    /// a file one hashed content of the content tag `c-<cloud_id>` on all three. Written as it
    /// is: the listing and the commits that write these are not the check's to run.
    pub(super) fn agree(&mut self, id: LocalItemId, cloud_id: &str) {
        self.agree_in(id, "d1", cloud_id);
    }

    /// [`agree`](Self::agree) for an item of another drive than the folder's own.
    pub(super) fn agree_in(&mut self, id: LocalItemId, drive: &str, cloud_id: &str) {
        self.store.item_store().bind_item(id, &reference(drive, cloud_id)).unwrap();
        let content = if self.item(id).kind == ItemKind::File {
            format!(
                ", local_hash = 'h-{cloud_id}', local_content_tag = 'c-{cloud_id}', local_change_count = NULL, local_mtime_nsec = 0, \
                 synced_size = local_size, synced_mtime = local_mtime, synced_mtime_nsec = 0, synced_hash = 'h-{cloud_id}', synced_content_tag = 'c-{cloud_id}', \
                 cloud_size = local_size, cloud_mtime = local_mtime, cloud_mtime_nsec = 0, cloud_hash = 'h-{cloud_id}', cloud_content_tag = 'c-{cloud_id}'"
            )
        } else {
            String::new()
        };
        self.store
            .bench_sql(&format!(
                "UPDATE items SET synced_parent_id = local_parent_id, synced_name = local_name, \
                     cloud_parent_id = local_parent_id, cloud_name = local_name, cloud_folded_name = local_folded_name, cloud_item_tag = 'e-{cloud_id}'{content} \
                   WHERE local_item_id = {id}"
            ))
            .unwrap();
    }

    /// A file of the user's own, on disk and in the rows.
    pub(super) fn own_file(&mut self, rel: &str, bytes: &[u8]) -> LocalItemId {
        self.write(rel, bytes);
        let content = ContentVersion::ChangedHere { size: bytes.len() as u64, mtime: MTIME, mtime_nsec: 0, change_count: 1 };
        self.make_row(rel, ItemKind::File, Some(content))
    }

    pub(super) fn own_directory(&mut self, rel: &str) -> LocalItemId {
        self.make_directory(rel);
        self.make_row(rel, ItemKind::Directory, None)
    }

    /// The clean downloaded copy of the cloud file `cloud_id`, on disk and in the rows.
    pub(super) fn copy(&mut self, rel: &str, bytes: &[u8], cloud_id: &str) -> LocalItemId {
        let id = self.own_file(rel, bytes);
        self.mark_copy(rel, cloud_id);
        self.agree(id, cloud_id);
        assert_eq!(self.item(id).file_sync_state(), Some(FileSyncState::Synced));
        id
    }

    /// A directory of the cloud, on disk and in the rows.
    pub(super) fn cloud_directory(&mut self, rel: &str, cloud_id: &str) -> LocalItemId {
        let id = self.own_directory(rel);
        self.mark_directory(rel, cloud_id);
        self.agree(id, cloud_id);
        id
    }

    /// A file of the cloud whose content is not on disk: a row, and nothing in the backing
    /// directory.
    pub(super) fn not_downloaded(&mut self, rel: &str, size: u64, cloud_id: &str) -> LocalItemId {
        let content = ContentVersion::ChangedHere { size, mtime: MTIME, mtime_nsec: 0, change_count: 1 };
        let id = self.make_row(rel, ItemKind::File, Some(content));
        self.agree(id, cloud_id);
        self.store.item_store().set_content_presence(id, ContentPresence::NotOnDisk).unwrap();
        assert_eq!(self.item(id).file_sync_state(), Some(FileSyncState::RemoteOnly));
        id
    }

    /// A file of the item `cloud_id` of the drive `drive`, the two sides agreeing: a clean
    /// copy on disk with the bytes `twin`, or one that is not downloaded.
    pub(super) fn file_of_drive(&mut self, rel: &str, drive: &str, cloud_id: &str, on_disk: bool) -> LocalItemId {
        let item = if on_disk { self.own_file(rel, b"twin") } else { self.make_row(rel, ItemKind::File, changed_here(4, 1)) };
        if on_disk {
            self.mark_copy(rel, cloud_id);
        }
        self.agree_in(item, drive, cloud_id);
        if !on_disk {
            self.store.item_store().set_content_presence(item, ContentPresence::NotOnDisk).unwrap();
        }
        item
    }

    /// The directory of `id`, of the cloud, is the shortcut that shows the folder `target` of the
    /// drive `drive`.
    pub(super) fn make_shortcut(&mut self, id: LocalItemId, drive: &str, target: &str) {
        self.store.item_store().show_shared_folder_by_mark(id, &reference(drive, target)).unwrap();
    }

    /// A directory of the drive `drive`, on disk and in the rows: a shared folder is another
    /// drive's than the folder it is in.
    pub(super) fn directory_of_drive(&mut self, rel: &str, drive: &str, cloud_id: &str) -> LocalItemId {
        let id = self.own_directory(rel);
        self.mark_directory(rel, cloud_id);
        self.agree_in(id, drive, cloud_id);
        id
    }

    /// The item at `from` is moved to `to` as a rename through the mount does it: on disk,
    /// and in its row. What was agreed on for it stays: an item of the cloud in a directory
    /// the cloud does not have was moved into it, and its move is not sent.
    pub(super) fn move_through_the_mount(&mut self, from: &str, to: &str) {
        let item = self.id(from);
        // An item with nothing on disk is moved in its row alone.
        if self.disk(from).exists() {
            self.rename(from, to);
        }
        let place = self.place(Path::new(to));
        let is_name_ignored = self.upload_rules.is_name_ignored(&place.name);
        self.store.item_store().apply(&LocalVersionChange::Moved { item, place, is_name_ignored }).unwrap();
    }

    // The cloud, and the plan.

    /// What the cloud has, as the rows say it: each item a listing would name, a directory
    /// before what is in it.
    pub(super) fn list_cloud(&mut self) -> Vec<CloudChange> {
        let rows = self.rows();
        let cloud_id = |id: LocalItemId| rows.iter().find(|row| row.local_item_id == id).and_then(|row| row.cloud_item.as_ref()).map(|reference| reference.item_id.as_str().to_owned());
        let mut listed = Vec::new();
        for row in &rows {
            let (Some(reference), Some(cloud)) = (&row.cloud_item, &row.cloud) else { continue };
            let Some(place) = &cloud.place else { continue };
            let content = (row.kind == ItemKind::File).then(|| match &cloud.content {
                Some(ContentVersion::Hashed { size, mtime, hash, content_tag, .. }) => CloudContent { size: Some(*size), mtime: *mtime, hash: hash.clone(), content_tag: content_tag.clone(), mime: None },
                _ => CloudContent { size: Some(0), mtime: 0, hash: None, content_tag: None, mime: None },
            });
            let parent = cloud_id(place.parent_local_item_id).expect("the cloud has the directory it is in");
            let listed_item = listed_state(reference.item_id.as_str(), Some(&parent), place.name.to_str().unwrap(), content, "");
            listed.push(CloudChange::Present(CloudItemState { item_tag: row.cloud_item_tag.clone(), ..listed_item }));
        }
        listed
    }

    /// The store is lost and made again, as at a change of its schema: no row but the
    /// root's. What the cloud had, for the listing that follows the check.
    pub(super) fn rebuild_store(&mut self) -> Vec<CloudChange> {
        let listed = self.list_cloud();
        self.store = store_with_listed_root();
        listed
    }

    /// A listing of changes that says `changes` in one page and ends.
    pub(super) fn write_listing(&mut self, changes: &[CloudChange]) {
        let listing = self.store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
        let outcome = self.store.item_store().write_listed_changes(listing.id, changes, listing.began_at_count, &ChangePageEnd::UpToDate(ChangeCursor::new("link"))).unwrap();
        assert!(outcome.is_cursor_written(), "the listing left something to read again: {outcome:?}");
    }

    /// The plan made from every row there is: the set is closed, nothing is left to ask
    /// for. A read-write folder whose user confirmed every removal, so that no guard holds
    /// a removal back from being seen here.
    pub(super) fn plan(&mut self) -> SyncPlan {
        let rows = self.rows();
        let items = self.store.item_store();
        let directories = || rows.iter().filter(|row| row.kind == ItemKind::Directory);
        let input = SyncPlanInput {
            folder_visibility: rows.iter().filter(|row| row.cloud.is_some()).map(|row| (row.local_item_id, items.find_folder_visibility(row.local_item_id).unwrap())).collect(),
            ignored_items: rows.iter().filter(|row| items.is_ignored(row.local_item_id).unwrap()).map(|row| row.local_item_id).collect(),
            name_refusals: Default::default(),
            items_open_for_writing: Default::default(),
            quiet_until: Default::default(),
            items_with_running_step: Default::default(),
            destinations_of_running_steps: Default::default(),
            pinned_items: Default::default(),
            cloud_file_systems: items.reader().read_cloud_file_systems().unwrap(),
            listings_under_way: items.reader().list_listings_under_way().unwrap().into_iter().map(|listing| listing.file_system).collect(),
            full_listings_to_end: std::collections::BTreeSet::new(),
            is_cloud_full: false,
            computer_name: "pc".to_owned(),
            places_taken_in_cloud: Default::default(),
            items_left_by_uploads: Default::default(),
            temporary_names: Default::default(),
            own_upload_contents: Default::default(),
            now: 0,
            next_tries: Default::default(),
            sending_refusals: Default::default(),
            items_left_by_start_up_check: Default::default(),
            cloud_item_count_below: directories().map(|row| (row.local_item_id, items.list_below_in_cloud(row.local_item_id).unwrap().len() as u64)).collect(),
            shown_item_count_in: directories().map(|row| (row.local_item_id, items.list_children(row.local_item_id).unwrap().len() as u64)).collect(),
            items: rows.clone(),
            name_rule: k1drive_cloud::NameRule::Unique(k1drive_cloud::NameFold::LowerCaseComposed),
            shared_folder_holds: Default::default(),
            confirmed_removals: Default::default(),
        };
        make_sync_plan(&input)
    }

    /// The promise of the check, asked of the plan: nothing was removed or moved through
    /// the mount, so no step towards the cloud is a removal or a move.
    pub(super) fn assert_plan_sends_no_removal_or_move(&mut self, said: &str) {
        let plan = self.plan();
        for step in &plan.steps {
            let is_removal_or_move = matches!(step, SyncStep::Cloud(CloudStep::SendMove { .. } | CloudStep::SendFileRemoval { .. } | CloudStep::SendDirectoryRemoval { .. } | CloudStep::SendShortcutRemoval { .. }));
            assert!(!is_removal_or_move, "{said}: the plan sends what nobody did through the mount: {step:?}");
        }
    }

    // The check.

    pub(super) fn check(&mut self) -> DiskFindings {
        let check = BackingDirectoryCheck::new(&self.backing_directory, &self.upload_rules, &self.drive_id);
        check.run(&mut self.store.item_store()).unwrap()
    }

    /// Every entry of the backing directory, by its path, without the daemon's own.
    pub(super) fn walk_disk(&self) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut directories = vec![PathBuf::new()];
        while let Some(directory) = directories.pop() {
            for entry in fs::read_dir(self.disk(&directory)).unwrap() {
                let entry = entry.unwrap();
                let is_set_aside = directory.as_os_str().is_empty() && entry.file_name().to_string_lossy().starts_with(crate::folder::disk::ASIDE_ENTRY_PREFIX);
                if crate::folder::disk::daemon_owned(&entry.file_name()) || is_set_aside {
                    continue;
                }
                let rel = directory.join(entry.file_name());
                if entry.file_type().unwrap().is_dir() {
                    directories.push(rel.clone());
                }
                found.push(rel);
            }
        }
        found.sort();
        found
    }

    /// The rows say what the disk has: every entry on disk has a row at its path with its
    /// kind, and a file's with its size and time; every row whose content is on disk, and
    /// every item the cloud does not have, has its entry.
    pub(super) fn assert_rows_say_the_disk(&mut self) {
        self.assert_rows_say_the_disk_but(&[]);
    }

    /// [`assert_rows_say_the_disk`](Self::assert_rows_say_the_disk), but for the paths the
    /// check said it left: what is at those has no row, or a row that is as it was.
    pub(super) fn assert_rows_say_the_disk_but(&mut self, left: &[PathBuf]) {
        for rel in self.walk_disk() {
            if left.iter().any(|left| rel.starts_with(left)) {
                continue;
            }
            let metadata = fs::symlink_metadata(self.disk(&rel)).unwrap();
            let row = self.row(&rel).unwrap_or_else(|| panic!("{rel:?} is on disk and has no row"));
            let kind = if metadata.is_dir() { ItemKind::Directory } else { ItemKind::File };
            assert_eq!(row.kind, kind, "{rel:?}");
            if kind == ItemKind::File {
                let content = row.local.as_ref().unwrap().content.as_ref().unwrap();
                assert_eq!((content.size(), content.mtime().0), (metadata.size(), metadata.mtime()), "{rel:?}");
                assert_eq!(row.content_presence, ContentPresence::OnDisk, "{rel:?}");
            }
        }
        for row in self.rows() {
            let Some(place) = row.local.as_ref().and_then(|local| local.place.as_ref()) else { continue };
            let path = self.store.item_store().find_path(row.local_item_id).unwrap().unwrap();
            assert_eq!(path.file_name(), Some(place.name.as_os_str()));
            // A row the check left as it is, and what is below it, says what it said.
            if left.iter().any(|left| path.starts_with(left)) {
                continue;
            }
            let on_disk = fs::symlink_metadata(self.disk(&path)).ok();
            if row.content_presence == ContentPresence::OnDisk || row.cloud_item.is_none() {
                let on_disk = on_disk.unwrap_or_else(|| panic!("the row of {path:?} has no entry on disk: {row:?}"));
                assert_eq!(on_disk.is_dir(), row.kind == ItemKind::Directory, "{path:?}");
            }
            assert_eq!(row.content_before_write, None, "{path:?}");
        }
    }

    /// The check is done: the rows say the disk, and a second run finds nothing changed
    /// anywhere and writes nothing.
    pub(super) fn assert_settled(&mut self) {
        self.assert_settled_but(&[]);
    }

    /// [`assert_settled`](Self::assert_settled), but for the paths the check said it left:
    /// a second run leaves the same.
    pub(super) fn assert_settled_but(&mut self, left: &[PathBuf]) {
        self.assert_rows_say_the_disk_but(left);
        let before = self.rows();
        let again = self.check();
        assert!(found(&again).iter().all(|(finding, _)| *finding == DiskFinding::NothingChanged), "a second run found {:?}", found(&again));
        // A path may be left for two reasons: it is one path.
        let mut left_again: Vec<PathBuf> = again.unresolved().iter().map(|left| left.path.clone()).collect();
        left_again.dedup();
        assert_eq!(left_again, left);
        assert_eq!(self.rows(), before, "a second run wrote");
    }
}

pub(super) fn changed_here(size: u64, change_count: u64) -> Option<ContentVersion> {
    Some(ContentVersion::ChangedHere { size, mtime: MTIME, mtime_nsec: 0, change_count })
}

pub(super) fn content(row: &Item) -> Option<ContentVersion> {
    row.local.as_ref().and_then(|local| local.content.clone())
}

/// A folder with one of each thing the rows can say of a path, each as the disk has it.
pub(super) fn folder_of_each() -> Folder {
    let mut f = folder();
    f.cloud_directory("docs", "D");
    f.copy("docs/a.txt", b"aaa", "A");
    f.not_downloaded("docs/remote.bin", 9, "R");
    f.own_directory("mine");
    f.own_file("mine/own.txt", b"own");
    f.own_file("top.txt", b"top");
    f
}

/// What the check left, by path.
pub(super) fn left(findings: &DiskFindings) -> Vec<PathBuf> {
    let mut left: Vec<PathBuf> = findings.unresolved().iter().map(|left| left.path.clone()).collect();
    left.dedup();
    left
}

/// The rows of the items the cloud has, each with its binding: what no check may make less.
pub(super) fn bindings(rows: &[Item]) -> Vec<(LocalItemId, CloudItemReference)> {
    rows.iter().filter_map(|row| Some((row.local_item_id, row.cloud_item.clone()?))).collect()
}

/// An item of the cloud is at most not shown any more: after a check every binding there
/// was is still its item's, nothing of such an item is to be sent as removed or moved, and
/// an item that is still shown is where it was.
pub(super) fn assert_no_item_of_cloud_is_removed_or_moved(before: &[Item], after: &[Item]) {
    for row in before.iter().filter(|row| row.cloud_item.is_some()) {
        let now = after.iter().find(|now| now.local_item_id == row.local_item_id).unwrap_or_else(|| panic!("the row of an item of OneDrive is gone: {row:?}"));
        assert_eq!(now.cloud_item, row.cloud_item, "a binding changed");
        assert_eq!(now.cloud, row.cloud, "what OneDrive has changed");
        let place = |row: &Item| row.local.as_ref().and_then(|local| local.place.clone());
        match &now.local {
            Some(_) => {
                assert_eq!(place(now), place(row), "an item of OneDrive was moved: {row:?}");
                assert_eq!(now.synced_place, row.synced_place, "{row:?}");
            }
            // Not shown any more: nothing is agreed on, so nothing is to be sent — unless
            // it was not shown before either.
            None if row.local.is_some() => assert_eq!((now.synced_place.clone(), now.synced_content.clone(), now.unsent_since), (None, None, None), "a removal is to be sent: {now:?}"),
            None => assert_eq!(now, row),
        }
    }
}

#[test]
fn a_folder_that_agrees_with_its_rows_has_nothing_changed() {
    let mut f = folder_of_each();
    let before = f.rows();
    let findings = f.check();
    assert_eq!(found(&findings), [(DiskFinding::NothingChanged, 6)]);
    assert_eq!(findings.unresolved(), []);
    assert_eq!(findings.list_held_items(), []);
    assert!(!findings.has_unread_part());
    assert_eq!(f.rows(), before);
    f.assert_rows_say_the_disk();
}

#[test]
fn the_names_the_daemon_uses_for_itself_are_nothing_of_the_folder() {
    let mut f = folder_of_each();
    f.make_directory(format!("{}9", crate::folder::disk::NEW_PREFIX));
    f.write(format!("{}9/in.txt", crate::folder::disk::NEW_PREFIX), b"x");
    f.write(format!("{}9", crate::folder::disk::ASIDE_ENTRY_PREFIX), b"set aside");
    assert_eq!(found(&f.check()), [(DiskFinding::NothingChanged, 6)]);
}
