//! The stand-in for the cloud and for the folder: nothing but the commits of the steps
//! ([`ItemStore`](crate::ItemStore), `commit_…`), each given what the cloud or the disk would
//! plausibly answer. The cloud has what the rows say it has: a request is answered from them,
//! and its confirmation is written into them.

use std::ffi::OsStr;

use crate::item_store::tests::listed_drive::reference;
use crate::model::{CloudItemReference, ContentHash, ContentVersion, Item, ItemPlace, ItemVersion, LocalItemId};
use crate::{ConfirmedItem, FactStanding, FoldedName, FolderStep, ItemVersions, CloudStep, RowStep, StepCommitOutcome, SyncStep, TakenName, TreeError, TreeStore};

/// The tests' upload rule: a name that begins with `~` is ignored.
pub(crate) fn is_name_ignored(name: &OsStr) -> bool {
    name.as_encoded_bytes().starts_with(b"~")
}

/// What tells one content from another in these tests, whichever way a row tells it: the
/// hash the cloud gave, and for a content changed here the hash its bytes would have, which
/// the tests make of its size and its time.
pub(crate) fn hash_of(content: &ContentVersion) -> ContentHash {
    match content {
        ContentVersion::Hashed { hash: Some(hash), .. } => hash.clone(),
        ContentVersion::Hashed { size, mtime, .. } | ContentVersion::ChangedHere { size, mtime, .. } => format!("h{size}-{mtime}").into(),
    }
}

/// What became of a step given to the stand-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepOutcome {
    Written,
    RowsChanged,
    /// The cloud answered that the name is taken; the stand-in remembers the place.
    NameTaken,
    /// The cloud refused the request for another cause — the item is gone or changed —, or
    /// the step did not send it: nothing was done, and nothing is written.
    NotDone,
}

pub(crate) struct StepStandIn {
    answer_count: u64,
    /// How many requests the cloud answered that the name is taken: each is kept in the
    /// step memory, as the daemon's settlement keeps it ([`Self::remember_name_taken`]).
    pub(crate) names_answered_taken: usize,
}

fn local_place(item: &ItemVersions) -> ItemPlace {
    item.local.as_ref().and_then(|local| local.place.clone()).expect("a step that sends an item's place is of an item the folder shows")
}

impl StepStandIn {
    pub(crate) fn new() -> Self {
        Self { answer_count: 0, names_answered_taken: 0 }
    }

    fn next_answer(&mut self) -> u64 {
        self.answer_count += 1;
        self.answer_count
    }

    /// The content the cloud answers an upload of `local` with.
    fn confirm_content(&mut self, local: Option<&ItemVersion>) -> Option<ContentVersion> {
        let content = local?.content.as_ref()?;
        let hash = hash_of(content);
        Some(ContentVersion::Hashed { size: content.size(), mtime: content.mtime().0, mtime_nsec: 0, content_tag: Some(format!("c-{}", hash.as_str()).into()), hash: Some(hash) })
    }

    /// Whether the cloud has another item than `item` under `name` in `parent`, as it
    /// compares names: it then answers a request for that name that the name is taken.
    fn is_name_taken(store: &mut TreeStore, item: LocalItemId, parent: &CloudItemReference, name: &OsStr) -> bool {
        // A step that ran for a while may find the directory gone: its commit says so.
        let Some(directory) = store.item_store().find_bound_item(parent).unwrap() else { return false };
        store.item_store().list_children_in_cloud_with_folded_name(directory.local_item_id, &FoldedName::of(name, crate::folded_name::ONEDRIVES)).unwrap().iter().any(|holder| holder.local_item_id != item)
    }

    /// The cloud's answer for the item of `row` as the cloud has it, with `content` and a new
    /// item tag.
    fn confirm_where_it_is(&mut self, store: &mut TreeStore, row: &Item, content: Option<ContentVersion>) -> Option<ConfirmedItem> {
        let place = row.cloud.as_ref().and_then(|cloud| cloud.place.clone())?;
        let parent = store.item_store().find_item(place.parent_local_item_id).unwrap().and_then(|parent| parent.cloud_item)?;
        Some(ConfirmedItem { web_link_extension: None, item: row.cloud_item.clone()?, parent, name: place.name, content, item_tag: format!("e-{}", self.next_answer()).into() })
    }

    /// Runs `step` to its end: asks the cloud or changes the folder, as far as these tests
    /// have either, and commits.
    pub(crate) fn run(&mut self, store: &mut TreeStore, step: &SyncStep) -> StepOutcome {
        let outcome = match step {
            SyncStep::Cloud(step) => return self.run_cloud_step(store, step),
            SyncStep::Folder(step) => {
                let mut items = store.item_store();
                match step {
                    FolderStep::ShowItem { item } => items.commit_show_item(item, is_name_ignored(&item.cloud.as_ref().and_then(|cloud| cloud.place.clone()).expect("OneDrive has it").name)),
                    FolderStep::MoveItem { item } => items.commit_move_item(item, is_name_ignored(&item.cloud.as_ref().and_then(|cloud| cloud.place.clone()).expect("OneDrive has it").name), None),
                    FolderStep::TakeMoveBack { item } => items.commit_take_move_back(item, is_name_ignored(&item.cloud.as_ref().and_then(|cloud| cloud.place.clone()).expect("OneDrive has it").name), None),
                    FolderStep::TakeCloudContent { item } => items.commit_take_cloud_content(item, None),
                    FolderStep::RemoveItem { item } => items.commit_remove_item(item, None),
                    FolderStep::DownloadContent { item } => items.commit_download_content(item, None),
                    FolderStep::RenameToConflictCopy { item, name } => items.commit_rename_to_conflict_copy(item, name, is_name_ignored(name)),
                    FolderStep::MoveToTemporaryName { item, place } => items.commit_move_to_temporary_name(item, place, is_name_ignored(&place.name), None),
                }
            }
            SyncStep::Row(step) => {
                let mut items = store.item_store();
                match step {
                    RowStep::GiveUpBinding { item } => items.commit_give_up_binding(item, is_name_ignored(&local_place(item).name)),
                    RowStep::MergeItems { local, cloud } => items.commit_merge_items(local, cloud),
                    RowStep::AgreeOnRemoval { item } => items.commit_agree_on_removal(item),
                    RowStep::ForgetSyncedVersion { item } => items.commit_forget_synced_version(item),
                    RowStep::HashLocalContent { item } => items.commit_hash_local_content(item, &hash_of(item.local.as_ref().and_then(|local| local.content.as_ref()).expect("a file the folder shows"))),
                    RowStep::AgreeOnPlace { item } => items.commit_agree_on_place(item),
                    RowStep::AgreeOnContent { item } => items.commit_agree_on_content(item),
                }
            }
        };
        match outcome.unwrap_or_else(|error| panic!("the commit of {step:?} failed: {error}")) {
            StepCommitOutcome::Written => StepOutcome::Written,
            StepCommitOutcome::RowsChanged => StepOutcome::RowsChanged,
        }
    }

    /// The cloud answered the request of `step`, which sends `name`, that the name is
    /// taken: the step memory keeps the place the folder showed the item at, as the daemon's
    /// settlement keeps it (`StepMemory::remember_taken_name`), with `name` as the holder's,
    /// one name to the cloud. Not kept when the item changed since the step was planned, nor
    /// when its row went: the store refuses that, and the daemon's settlement goes on.
    fn remember_taken(&mut self, store: &mut TreeStore, item: &ItemVersions, name: &OsStr) {
        self.names_answered_taken += 1;
        let taken_name = TakenName { place: local_place(item), holder_name: name.to_owned() };
        match store.step_memory().remember_taken_name(item.local_item_id, item.unsent_since, &taken_name) {
            Ok(FactStanding::StillSaid | FactStanding::VersionGone) | Err(TreeError::Refused(_)) => {}
            Err(error) => panic!("the store cannot keep the name taken of item {}: {error}", item.local_item_id),
        }
    }

    /// The cloud answered the request of `step` that the name is taken.
    pub(crate) fn remember_name_taken(&mut self, store: &mut TreeStore, step: &CloudStep) {
        match step {
            CloudStep::MakeDirectory { item, name, .. } | CloudStep::SendNewFile { item, name, .. } | CloudStep::SendMove { item, name, .. } => self.remember_taken(store, item, name),
            CloudStep::SendContent { .. } | CloudStep::SendFileRemoval { .. } | CloudStep::SendDirectoryRemoval { .. } | CloudStep::SendShortcutRemoval { .. } => {
                panic!("OneDrive answered that a name is taken to a step that sends none: {step:?}")
            }
        }
    }

    /// The commit of `step`, whose request the cloud confirmed with `confirmed`: the item as
    /// it has it now, or nothing for a removal.
    pub(crate) fn commit_confirmed(&mut self, store: &mut TreeStore, step: &CloudStep, confirmed: Option<&ConfirmedItem>) -> StepOutcome {
        let mut items = store.item_store();
        let outcome = match (step, confirmed) {
            (CloudStep::MakeDirectory { item, parent, name }, Some(made)) => items.commit_make_directory(item, parent, name, made),
            (CloudStep::SendNewFile { item, parent, name }, Some(made)) => items.commit_send_new_file(item, parent, name, made, None),
            (CloudStep::SendContent { item }, Some(sent)) => items.commit_send_content(item, sent, None),
            (CloudStep::SendMove { item, parent, name }, Some(moved)) => items.commit_send_move(item, parent, name, moved),
            (CloudStep::SendFileRemoval { item }, _) => items.commit_send_file_removal(item),
            (CloudStep::SendDirectoryRemoval { item, below }, _) => items.commit_send_directory_removal(item, below),
            (CloudStep::SendShortcutRemoval { item }, _) => items.commit_send_shortcut_removal(item),
            (_, None) => panic!("OneDrive confirmed {step:?} with no item"),
        };
        match outcome.unwrap_or_else(|error| panic!("the commit of {step:?} failed: {error}")) {
            StepCommitOutcome::Written => StepOutcome::Written,
            StepCommitOutcome::RowsChanged => StepOutcome::RowsChanged,
        }
    }

    fn run_cloud_step(&mut self, store: &mut TreeStore, step: &CloudStep) -> StepOutcome {
        let id = step.item().local_item_id;
        if let CloudStep::MakeDirectory { item, parent, name } | CloudStep::SendNewFile { item, parent, name } | CloudStep::SendMove { item, parent, name } = step {
            if Self::is_name_taken(store, id, parent, name) {
                self.remember_taken(store, item, name);
                return StepOutcome::NameTaken;
            }
        }
        // The row the cloud's answer is made from: the one that has the item's binding now,
        // which is another than the step's when a file was saved over it meanwhile. With
        // none, or one cloud does not have any more, the request is refused: the rows
        // changed.
        let row_of_binding = |store: &mut TreeStore, item: &ItemVersions| item.cloud_item.as_ref().and_then(|binding| store.item_store().find_bound_item(binding).unwrap());
        let outcome = match step {
            CloudStep::MakeDirectory { item, parent, name } | CloudStep::SendNewFile { item, parent, name } => {
                let answer = self.next_answer();
                let made = ConfirmedItem { web_link_extension: None, item: reference(&format!("N{answer}")), parent: parent.clone(), name: name.clone(), content: self.confirm_content(item.local.as_ref()), item_tag: format!("e-{answer}").into() };
                if made.content.is_some() {
                    store.item_store().commit_send_new_file(item, parent, name, &made, None)
                } else {
                    store.item_store().commit_make_directory(item, parent, name, &made)
                }
            }
            CloudStep::SendContent { item } => {
                let content = self.confirm_content(item.local.as_ref());
                let Some(sent) = row_of_binding(store, item).and_then(|row| self.confirm_where_it_is(store, &row, content)) else { return StepOutcome::RowsChanged };
                store.item_store().commit_send_content(item, &sent, None)
            }
            CloudStep::SendMove { item, parent, name } => {
                let Some(row) = row_of_binding(store, item) else { return StepOutcome::RowsChanged };
                let content = row.cloud.as_ref().and_then(|cloud| cloud.content.clone());
                let Some(moved) = self.confirm_where_it_is(store, &row, content) else { return StepOutcome::RowsChanged };
                let moved = ConfirmedItem { parent: parent.clone(), name: name.clone(), ..moved };
                store.item_store().commit_send_move(item, parent, name, &moved)
            }
            CloudStep::SendFileRemoval { item } => store.item_store().commit_send_file_removal(item),
            CloudStep::SendDirectoryRemoval { item, below } => store.item_store().commit_send_directory_removal(item, below),
            CloudStep::SendShortcutRemoval { item } => store.item_store().commit_send_shortcut_removal(item),
        };
        match outcome.unwrap_or_else(|error| panic!("the commit of {step:?} failed: {error}")) {
            StepCommitOutcome::Written => StepOutcome::Written,
            StepCommitOutcome::RowsChanged => StepOutcome::RowsChanged,
        }
    }
}
