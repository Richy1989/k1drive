//! A directory one side removed, and what the other side has in it.
//!
//! Removed here: its removal is sent on a positive condition — all the rows say the cloud has below
//! it, at any depth, was shown here and removed here by the user, and none of it is a file whose
//! content the cloud changed since ([`decide_directory_removal`]). It is then one removal in the
//! cloud for all of that, and stands where the cloud renamed or moved those items since. An item an
//! upload of this folder left below it with other content than was sent is the folder's own, not
//! what the user never saw: it goes with the directory, and keeps no removal from being sent. Where
//! the cloud has anything below it that the folder never showed — it cannot be shown, it was not
//! shown yet, another client put it there — or a content the folder never showed — that of a file
//! that was removed here and that the cloud changed, which by itself comes back —, the removal is
//! of the folder alone: what was agreed on of the directory is forgotten, it is an item the cloud
//! has that the folder does not show, and each item the user did remove below it is decided by
//! itself. A removal thus takes with a directory only what its own removal would take. The same
//! function is asked by the plan, by the step before its request leaves and by the step's commit
//! ([`ItemStore::can_directory_removal_be_sent`](crate::ItemStore::can_directory_removal_be_sent)).
//!
//! The removal of a shortcut's directory removes the shortcut alone, from the account's files,
//! and nothing of the shared folder it points to, which is its owner's
//! (`docs/design/shared-folders.md` §3.5, §9 question 2): it is sent whatever the cloud has
//! below it, and what is below is forgotten with it
//! ([`decide_shortcut_removal`](crate::sync_plan::removed_directory::decide_shortcut_removal)).
//! A directory of the account's files that holds a shortcut takes the shortcut alone too: what
//! the shared folder has that was never shown keeps no removal of the directory from being sent.
//!
//! What the cloud has below a file is the file's inside, which the folder never shows (a OneNote
//! notebook's sections), and is not asked of: the file stands for it
//! ([`leave_out_inside_of_files`]). An `rm -r` of a directory that holds a notebook removes the
//! directory in the cloud, and the notebook's inside with it; and the mount's `rmdir` asks the
//! same of what was never shown.
//!
//! While the removal of a directory is still to be sent, nothing the cloud has below it,
//! and the folder does not show, has a removal or any other step of its own: it waits for
//! the directory, the outermost of those removed in one another. But below a directory of a
//! shared folder whose removal waits for the person's answer
//! (`sync_plan/shared_removal`) each item is decided by itself, and waits for
//! that answer itself.
//!
//! Inside a shared folder, a folder that has a shortcut of its own in the account's files is shown
//! there and not here: it is the owner's still, and no directory above it is removed in the cloud.
//!
//! Removed in the cloud: it goes here once the folder shows nothing in it; where what it
//! holds is the user's own, it stays, gives up its binding and is sent again. A directory
//! that has a binding and that no listing told of gives its binding up in the same order.

use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};

use super::item_decision::{find_hold, ItemAnswers, ItemCase, ItemDecision, LocalPlaceAvailability, CloudContentOrigin, Overruling};
use super::side_change::{ContentChange, SideChange};
use super::plan_items::PlanItems;
use super::sync_step::{FolderStep, ItemVersions, RowStep, SyncStep};
use super::WaitReason;
use crate::model::{Item, ItemKind, ItemPlace, LocalItemId};

/// Whether `item` is a directory that was removed here and that the cloud has.
pub(crate) fn is_directory_removed_here(item: &Item) -> bool {
    item.kind == ItemKind::Directory && item.local.is_none() && item.cloud.is_some() && item.synced_place.is_some()
}

/// Whether a directory the cloud has above `item`, at any depth, was removed here.
pub(crate) fn is_in_directory_removed_here(items: &PlanItems<'_>, item: &Item) -> bool {
    let directory_of = |item: &Item| item.cloud.as_ref().and_then(|cloud| cloud.place.as_ref()).and_then(|place| items.find(place.parent_local_item_id));
    let mut above = directory_of(item);
    for _ in 0..items.count() {
        match above {
            Some(directory) if is_directory_removed_here(directory) => return true,
            Some(directory) => above = directory_of(directory),
            None => return false,
        }
    }
    false
}

/// One item the rows say the cloud has below a directory that was removed here, at any
/// depth: what the removal of that directory would take from the cloud with it. The first
/// that holds, in the order of [`of`](Self::of): shown, held back, shown at a shortcut, a content
/// changed in the cloud, removed here, left by an upload, in a shared folder below it, never shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ItemBelowRemovedDirectory {
    /// The folder shows it: it was moved out of the directory here, or the cloud moved it
    /// into the directory, where the folder cannot follow. Its place here is unsent.
    ShownHere(LocalItemId),
    /// It is held back: a request of this client about it, or one that sends an item into
    /// it, is not settled, or the check at start could not decide it.
    IsHeldBack(LocalItemId),
    /// A folder inside the shared folder the directory is in, which the folder shows at a shortcut
    /// of its own ([`Item::is_shown_at_shortcut`]).
    ShownAtShortcut(LocalItemId),
    /// A file the folder showed, which the user removed here, and whose content the cloud changed
    /// since — not this folder's own upload, which is no change of the cloud's: by itself it comes
    /// back ([`decide_existence`](super::item_decision::decide_existence)), and the content the
    /// cloud alone has is not removed with a directory either.
    ContentChangedInCloud(LocalItemId),
    /// The folder showed it, and the user removed it here: its versions. Something is
    /// agreed on of it still, and its own removal would be sent — the cloud did nothing to
    /// it since, or moved it, into the directory too.
    RemovedHere(ItemVersions),
    /// The folder never showed it, and an upload of this folder left it in the cloud with
    /// other content than was sent
    /// ([`SyncPlanInput::items_left_by_uploads`](super::SyncPlanInput::items_left_by_uploads)):
    /// it waits to be removed there, and the removal of the directory takes it too.
    LeftByUpload(LocalItemId),
    /// The folder never showed it, and it is in the shared folder of a shortcut below the
    /// directory: the removal takes the shortcut, and nothing of its owner's.
    InSharedFolder(LocalItemId),
    /// The folder never showed it, as the rows say: nothing is agreed on of it. The cloud
    /// made it there or moved it there since, the folder cannot show it, or the plan took
    /// it off the folder because it could not.
    NeverShownHere(LocalItemId),
}

/// What is asked of an item below a directory that was removed here beside its row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct BelowRemovedDirectoryFacts {
    /// Something holds the item back.
    pub(crate) is_held_back: bool,
    /// An upload of this folder left it in the cloud (`find_mismatched_item` of its binding).
    pub(crate) is_left_by_upload: bool,
    /// The content the cloud has of it is what an upload of this folder left in place of what
    /// it sent (`find_own_upload_content`): no change of the cloud's, so that a file
    /// removed here does not come back for it, and is removed here like any other.
    pub(crate) is_content_own_upload: bool,
    /// It is of another cloud file system than the directory, the one of a shortcut below it: the
    /// directory's removal takes nothing of it.
    pub(crate) is_in_shared_folder: bool,
}

impl ItemBelowRemovedDirectory {
    /// What `row` is, a row the cloud has below a directory that was removed here, `facts`
    /// being what the rows do not say of it.
    pub(crate) fn of(row: &Item, facts: BelowRemovedDirectoryFacts) -> Self {
        let comes_back_when_changed = !facts.is_content_own_upload && !facts.is_in_shared_folder;
        if row.local.is_some() {
            ItemBelowRemovedDirectory::ShownHere(row.local_item_id)
        } else if facts.is_held_back {
            ItemBelowRemovedDirectory::IsHeldBack(row.local_item_id)
        } else if row.is_shown_at_shortcut() && !facts.is_in_shared_folder {
            ItemBelowRemovedDirectory::ShownAtShortcut(row.local_item_id)
        } else if comes_back_when_changed && row.kind == ItemKind::File && matches!((SideChange::of_local(row), SideChange::of_cloud(row)), (SideChange::Removed, SideChange::IsThere { content: ContentChange::Changed | ContentChange::NotKnownWithoutHash, .. })) {
            ItemBelowRemovedDirectory::ContentChangedInCloud(row.local_item_id)
        } else if row.synced_place.is_some() || row.synced_content.is_some() {
            ItemBelowRemovedDirectory::RemovedHere(ItemVersions::of(row))
        } else if facts.is_left_by_upload {
            ItemBelowRemovedDirectory::LeftByUpload(row.local_item_id)
        } else if facts.is_in_shared_folder {
            ItemBelowRemovedDirectory::InSharedFolder(row.local_item_id)
        } else {
            ItemBelowRemovedDirectory::NeverShownHere(row.local_item_id)
        }
    }
}

/// The rows of `below`, all the rows say the cloud has below a directory, but for the inside of
/// its files: what the cloud has below a file, at any depth, and the folder never showed
/// (`docs/design/cloud-services.md` §6.4.1). The file is among `below` and stands for it: shown,
/// removed here or never shown, as the file is; a removal of the directory takes it with the
/// file. An item the folder showed that the cloud moved there is asked of as any. In the order
/// given.
pub(crate) fn leave_out_inside_of_files<R: Borrow<Item>>(below: &[R]) -> Vec<&Item> {
    let rows = || below.iter().map(Borrow::borrow);
    let files: HashSet<LocalItemId> = rows().filter(|row| row.kind == ItemKind::File).map(|row| row.local_item_id).collect();
    let parent_of = |row: &Item| row.cloud.as_ref().and_then(|cloud| cloud.place.as_ref()).map(|place| place.parent_local_item_id);
    let mut inside: HashSet<LocalItemId> = HashSet::new();
    // A level of what is in the files a round; no more rounds than rows.
    for _ in 0..below.len() {
        let found: Vec<LocalItemId> = rows()
            .filter(|row| !inside.contains(&row.local_item_id) && parent_of(row).is_some_and(|parent| files.contains(&parent) || inside.contains(&parent)))
            .map(|row| row.local_item_id)
            .collect();
        if found.is_empty() {
            break;
        }
        inside.extend(found);
    }
    let was_shown = |row: &Item| row.local.is_some() || row.synced_place.is_some() || row.synced_content.is_some();
    rows().filter(|row| !inside.contains(&row.local_item_id) || was_shown(row)).collect()
}

/// What becomes of the removal of a directory that was removed here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DirectoryRemovalOutcome {
    /// It is sent, one removal for all the cloud has below the directory: what was removed
    /// here with it.
    IsSent { removed_with_it: Vec<ItemVersions> },
    /// It is of the folder alone, and nothing is sent: the cloud has below the directory
    /// what the folder never showed — an item, or the content of a file that was removed
    /// here — or shows at a shortcut of its own.
    IsOfFolderAlone,
    /// It waits for this item, which it would take with it.
    WaitsFor(LocalItemId),
    /// It waits for the listing under way to end: the rows may be behind the cloud.
    WaitsForListing,
    /// The directory is a shortcut's: the removal of the shortcut is sent, and what the rows
    /// say the cloud has below it is forgotten with it.
    IsShortcutRemoval,
}

/// What becomes of the removal of a directory that was removed here, `below` being all the
/// rows say the cloud has below it. The first that holds:
///
/// - a listing is under way: nothing is decided, as a later page may say an item is
///   elsewhere, or is another one;
/// - the folder shows an item of `below`, or one is held back: the removal waits for the
///   first such item — its place here is sent first, or what holds it ends first;
/// - the folder never showed an item of `below`, or the cloud changed the content of a
///   file of `below` that was removed here: the removal is of the folder alone. An
///   unguarded removal takes all that is in the directory, and what the user never saw
///   here — an item, or the content a file has now — is not theirs to have removed; so it is
///   with a folder of `below` that is shown at a shortcut of its own;
/// - otherwise all of `below` was shown here and removed here, as the cloud still has it
///   but for its place, or is what an upload of this folder left there: the removal is
///   sent, and stands where the cloud renamed or moved those items since. What an upload
///   left goes with the directory, and is not among what was removed here with it; nor is
///   what is in a shared folder below it, of which nothing goes.
pub(crate) fn decide_directory_removal(is_listing_under_way: bool, below: &[ItemBelowRemovedDirectory]) -> DirectoryRemovalOutcome {
    if is_listing_under_way {
        return DirectoryRemovalOutcome::WaitsForListing;
    }
    let mut removed_with_it = Vec::new();
    let mut is_anything_never_shown = false;
    for item in below {
        match item {
            ItemBelowRemovedDirectory::ShownHere(kept) | ItemBelowRemovedDirectory::IsHeldBack(kept) => return DirectoryRemovalOutcome::WaitsFor(*kept),
            ItemBelowRemovedDirectory::RemovedHere(versions) => removed_with_it.push(versions.clone()),
            ItemBelowRemovedDirectory::LeftByUpload(_) | ItemBelowRemovedDirectory::InSharedFolder(_) => {}
            ItemBelowRemovedDirectory::ContentChangedInCloud(_) | ItemBelowRemovedDirectory::NeverShownHere(_) | ItemBelowRemovedDirectory::ShownAtShortcut(_) => is_anything_never_shown = true,
        }
    }
    if is_anything_never_shown {
        DirectoryRemovalOutcome::IsOfFolderAlone
    } else {
        DirectoryRemovalOutcome::IsSent { removed_with_it }
    }
}

/// What becomes of the removal of a shortcut's directory that was removed here, `below` being
/// all the rows say the cloud has below it. It waits for the first item the folder shows or
/// that is held back, as a directory's does; otherwise the removal of the shortcut is sent,
/// whatever else is below: it takes nothing of the shared folder, and what was removed here
/// below it was the shared folder's removal from the account's files, not of its items from
/// the owner's. No listing is waited for: what the shared folder holds decides nothing of it.
pub(crate) fn decide_shortcut_removal(below: &[ItemBelowRemovedDirectory]) -> DirectoryRemovalOutcome {
    for item in below {
        if let ItemBelowRemovedDirectory::ShownHere(kept) | ItemBelowRemovedDirectory::IsHeldBack(kept) = item {
            return DirectoryRemovalOutcome::WaitsFor(*kept);
        }
    }
    DirectoryRemovalOutcome::IsShortcutRemoval
}

/// What the rows and the caller say of each item the cloud has below each directory of
/// `cases` that was removed here, each directory before what is in it: what its removal is
/// decided from, by the directory's id.
pub(crate) fn list_below_removed_directories(cases: &[ItemCase<'_>], items: &PlanItems<'_>) -> HashMap<LocalItemId, Vec<ItemBelowRemovedDirectory>> {
    let held: HashSet<LocalItemId> = cases.iter().filter(|case| find_hold(case).is_some()).map(|case| case.item.local_item_id).collect();
    let left_by_uploads: HashSet<LocalItemId> = cases.iter().filter(|case| case.is_left_by_upload).map(|case| case.item.local_item_id).collect();
    let own_upload_contents: HashSet<LocalItemId> = cases.iter().filter(|case| case.cloud_content_origin == CloudContentOrigin::OwnUpload).map(|case| case.item.local_item_id).collect();
    let describe = |row: &Item, directory: &Item| {
        let below = row.local_item_id;
        let facts = BelowRemovedDirectoryFacts {
            is_held_back: held.contains(&below),
            is_left_by_upload: left_by_uploads.contains(&below),
            is_content_own_upload: own_upload_contents.contains(&below),
            is_in_shared_folder: row.cloud_file_system != directory.cloud_file_system,
        };
        ItemBelowRemovedDirectory::of(row, facts)
    };
    cases
        .iter()
        .filter(|case| is_directory_removed_here(case.item))
        .map(|case| {
            let rows: Vec<&Item> = items.list_below_in_cloud(case.item.local_item_id).into_iter().filter_map(|below| items.find(below)).collect();
            (case.item.local_item_id, leave_out_inside_of_files(&rows).into_iter().map(|row| describe(row, case.item)).collect())
        })
        .collect()
}

/// How many directories the cloud has above `item`, as far as the rows given say.
fn count_directories_above_in_cloud(items: &PlanItems<'_>, item: &Item) -> usize {
    let directory_of = |item: &Item| item.cloud.as_ref().and_then(|cloud| cloud.place.as_ref()).and_then(|place| items.find(place.parent_local_item_id));
    let (mut above, mut count) = (directory_of(item), 0);
    while let Some(directory) = above.filter(|_| count < items.count()) {
        count += 1;
        above = directory_of(directory);
    }
    count
}

/// Lets what the cloud has below a directory that was removed here wait for that directory
/// while its removal is still to be sent: the outermost of the directories removed in one
/// another first. Each directory's removal is decided for it by itself, from what the rows
/// and the caller say of all the cloud has below it
/// ([`decide_item`](super::item_decision::decide_item)); here only what follows from it for
/// the items below.
///
/// - The directory's removal is of the folder alone
///   ([`ItemCase::is_removal_of_folder_alone`]): nothing below waits for it by this rule.
///   Each item below is decided by itself, a directory removed here among them by what is
///   below it in its turn.
/// - The directory is of a shared folder and its removal waits for the person's answer
///   ([`ItemCase::waits_for_answer`]): the same. Each item below waits for that answer by
///   itself, and one that has it goes.
/// - Otherwise — the removal is sent, it waits, the directory is held back, a rule keeps
///   it from being sent now, or the plan was not given all that is in it — everything
///   the cloud has below it that the folder does not show waits for the directory: what was
///   removed here with it, the directories among that too, and a file removed here whose
///   content the cloud changed, which comes back once the directory is decided. So none of
///   them has a step of its own while a directory above it is still to be removed. What
///   an upload left is left out by its own rule, and waits for nothing.
pub(crate) fn wait_for_removals_of_directories(cases: &[ItemCase<'_>], items: &PlanItems<'_>) -> Vec<Overruling> {
    let mut removed: Vec<&ItemCase<'_>> = cases.iter().filter(|case| is_directory_removed_here(case.item)).collect();
    removed.sort_by_key(|case| (count_directories_above_in_cloud(items, case.item), case.item.local_item_id));
    let mut waiting: HashSet<LocalItemId> = HashSet::new();
    let mut overrulings = Vec::new();
    for case in removed {
        let directory = case.item.local_item_id;
        if waiting.contains(&directory) || case.is_removal_of_folder_alone() || case.waits_for_answer() {
            continue;
        }
        for item in &case.below_in_cloud {
            let goes_with_it = match item {
                ItemBelowRemovedDirectory::ShownHere(_) | ItemBelowRemovedDirectory::LeftByUpload(_) => continue,
                ItemBelowRemovedDirectory::IsHeldBack(item)
                | ItemBelowRemovedDirectory::ShownAtShortcut(item)
                | ItemBelowRemovedDirectory::NeverShownHere(item)
                | ItemBelowRemovedDirectory::InSharedFolder(item)
                | ItemBelowRemovedDirectory::ContentChangedInCloud(item) => *item,
                ItemBelowRemovedDirectory::RemovedHere(item) => item.local_item_id,
            };
            if waiting.insert(goes_with_it) {
                overrulings.push(Overruling::of(goes_with_it, ItemDecision::Wait(WaitReason::AnotherItem(directory))));
            }
        }
    }
    overrulings
}

/// Whether the answer for a directory the folder shows and the cloud does not have is one
/// this module decides again from what the folder shows in it: it goes here, waiting for
/// what is in it, or gives up its binding. Every other answer stands.
fn is_decided_by_what_it_holds(answer: Option<&ItemDecision>) -> bool {
    match answer {
        Some(ItemDecision::Wait(WaitReason::AnotherItem(_)) | ItemDecision::Step(SyncStep::Row(RowStep::GiveUpBinding { .. }))) => true,
        // Nothing is shown in it, and it goes.
        Some(ItemDecision::Step(SyncStep::Folder(FolderStep::RemoveItem { .. }))) => false,
        // Held back, not judged yet, or not given with all that is in it.
        Some(ItemDecision::Wait(WaitReason::RunningStep | WaitReason::StartUpCheck | WaitReason::User(_) | WaitReason::Time { .. } | WaitReason::Listing | WaitReason::ItemNotGiven(_) | WaitReason::ItemsInDirectoryNotGiven(_))) => false,
        Some(ItemDecision::Step(_) | ItemDecision::NothingToDo | ItemDecision::Exclusion(_) | ItemDecision::Fault(_)) | None => false,
    }
}

/// Decides each directory the folder shows that the cloud does not have, though the directory
/// has a binding — the cloud removed it, or no listing told of it — and in which the folder
/// still shows something.
///
/// - An item in it that the two sides never agreed on in it (made in it, or moved into it
///   here) is the user's own and stays; and so does one they agreed on there whose place
///   here is to be sent, and waits for the directory to be in the cloud.
/// - While the folder shows anything else in it, the directory waits for that item: the
///   clean items go first, and an item whose content was changed here gives up its binding
///   first. A directory that gave up its binding before them would have them read as moved
///   here, and sent again.
/// - Once all the folder shows in it stays, the directory gives up its binding; the plan
///   made after it sends it as a new one, and then what is in it.
pub(crate) fn keep_directories_that_hold_the_users_own(cases: &[ItemCase<'_>], items: &PlanItems<'_>, answers: &ItemAnswers) -> Vec<Overruling> {
    let case_of: HashMap<LocalItemId, &ItemCase<'_>> = cases.iter().map(|case| (case.item.local_item_id, case)).collect();
    let mut overrulings = Vec::new();
    for case in cases {
        let (item, directory) = (case.item, case.item.local_item_id);
        let is_not_in_cloud = item.kind == ItemKind::Directory && item.local.is_some() && item.cloud.is_none() && item.cloud_item.is_some();
        if !is_not_in_cloud || !is_decided_by_what_it_holds(answers.find(directory)) {
            continue;
        }
        // Nothing of an item goes with the binding when neither side had it in the directory
        // when they last agreed and the cloud does not have it there now. An item that was
        // agreed on there stays only when it is sent into the directory again.
        let is_in_it = |place: Option<&ItemPlace>| place.is_some_and(|place| place.parent_local_item_id == directory);
        let waits_to_be_sent_into_it = |shown: LocalItemId| {
            matches!(answers.find(shown), Some(ItemDecision::Wait(WaitReason::AnotherItem(waited_for))) if *waited_for == directory)
                && case_of.get(&shown).is_some_and(|case| case.local_place_availability != LocalPlaceAvailability::NameTaken(directory))
        };
        let stays = |shown: &LocalItemId| {
            items.find(*shown).is_some_and(|row| (!is_in_it(row.synced_place.as_ref()) && !is_in_it(row.cloud.as_ref().and_then(|cloud| cloud.place.as_ref()))) || waits_to_be_sent_into_it(*shown))
        };
        let shown = items.list_shown_in(directory);
        let decision = match shown.iter().find(|shown| !stays(shown)) {
            Some(goes_first) => ItemDecision::Wait(WaitReason::AnotherItem(*goes_first)),
            None if shown.is_empty() => continue,
            None => ItemDecision::Step(SyncStep::Row(RowStep::GiveUpBinding { item: ItemVersions::of(item) })),
        };
        overrulings.push(Overruling::of(directory, decision));
    }
    overrulings
}

#[cfg(test)]
mod tests;
