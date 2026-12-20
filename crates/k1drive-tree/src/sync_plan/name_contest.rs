//! A name of a directory that an item of the folder is to have in the cloud, and what else
//! has or wants that name there, as the cloud compares names: what frees a name goes before
//! what takes it, two new items of one name are one, and otherwise the user's own item
//! steps aside under a conflict copy's name. It is never one with a shortcut, whose folder
//! is its owner's.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;

use super::conflict_copy_name::find_free_conflict_copy_name;
use super::item_decision::{ItemAnswers, ItemCase, ItemDecision, OverruledAnswers, Overruling};
use super::plan_items::PlanItems;
use super::side_change::{compare_local_content, ContentChange, PlaceChange, SideChange};
use super::sync_step::{FolderStep, ItemVersions, CloudStep, RowStep, SyncStep};
use super::{PlanFault, WaitReason};
use crate::folded_name::FoldedName;
use crate::model::{FolderVisibility, Item, ItemKind, ItemPlace, ItemVersion, LocalItemId};

/// The other item the cloud has under the name an item is to have there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameHolder<'a> {
    /// It leaves the name by a sending of its own, a move or a removal: which item.
    Leaves(LocalItemId),
    /// It stays under the name: its row.
    Stays(&'a Item),
    /// It is held back, a step running for it or the check at start not having decided it:
    /// which item. Whether it leaves the name or stays under it is known once that ended.
    IsHeldBack(LocalItemId),
    /// An upload of this folder left it there with other content than was sent, and it
    /// waits to be removed in the cloud: the file whose upload left it, none when that
    /// file's row went. What the claimant's own upload left is no holder, and is passed
    /// over where the holder is found ([`settle_name_contests`]).
    IsLeftByUpload { file: Option<LocalItemId> },
}

/// An item whose place here is to be its place in the cloud, and what stands against it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NameClaim<'a> {
    pub(crate) claimant: &'a Item,
    /// The claimant is left here, and so never sent.
    pub(crate) is_left_here: bool,
    pub(crate) holder: Option<NameHolder<'a>>,
    /// Another item of the folder is to have the name in the cloud too, and came to be
    /// unsent earlier.
    pub(crate) has_earlier_rival: bool,
    /// The cloud answered the sending of the claimant to this name that the name is taken.
    pub(crate) is_answered_taken: bool,
    /// The folder cannot show the holder as the cloud has it.
    pub(crate) holder_cannot_be_shown: bool,
    /// A shared folder is shown at the holder.
    pub(crate) holder_is_shortcut: bool,
    /// The cloud has the claimant in that directory already, under a name that is this one
    /// as the plan compares names: the claimant is renamed here within that fold.
    pub(crate) has_the_name_in_cloud: bool,
    pub(crate) is_listing_under_way: bool,
}

/// What becomes of an item that is to have a name in the cloud.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameContestOutcome {
    /// Nothing else has or wants the name.
    NameIsFree,
    /// It waits for the item that leaves the name.
    WaitsFor(LocalItemId),
    /// A listing is being written, and may yet say the holder is elsewhere.
    WaitsForListing,
    /// It waits for the holder to be removed in the cloud by the daemon by itself: an item
    /// an upload left, of a file whose row went.
    WaitsForRemovalOfHolder,
    /// It and the holder, a new item of the cloud, are one item.
    MergesWith(LocalItemId),
    /// Whether it and the holder are one file is known once its content is hashed.
    HashesLocalContent,
    /// It is renamed here to a conflict copy's name.
    StepsAside,
}

/// What becomes of the claimant of `claim`. The first that holds:
///
/// - another item of the folder is to have the name too, and was unsent earlier: the
///   claimant steps aside;
/// - the cloud has the claimant and the holder in that directory already, each under a name
///   of this fold: the cloud has judged, and keeps the two apart. The name is free, once no
///   listing is under way that may yet say one of the two is elsewhere; should the cloud
///   refuse the move, that answer is kept, and decides the next plan;
/// - nothing in the cloud has the name, by the plan's rule for comparing names: it is free,
///   unless the cloud answered the claimant's sending that the name is taken. The cloud is
///   the judge: the claimant then steps aside, once no listing is under way that may yet
///   bring the item that has the name;
/// - the holder leaves the name: the claimant waits for it; one that is left here, and so
///   never sent, waits for nothing;
/// - the holder is held back: the claimant waits for it, and the plan made once that ended
///   decides;
/// - the holder is what an upload of another file left: the claimant is neither one with
///   it nor steps aside for it. It waits for that file, whose sending removes the holder
///   first; where that file's row went, for the removal the daemon sends by itself; and
///   for nothing where the claimant is left here;
/// - the holder stays, and a listing is under way: the claimant waits for the listing;
/// - the holder stays, and both are new, each on its side, and of one kind: two
///   directories are one item, and so are two files of one content; where only hashing the
///   local content says whether they are, it is hashed first. An item that is left here is
///   never one with an item of the cloud, and nothing is one with an item the folder cannot
///   show: what the user made would leave the folder with it. Nor is a directory one with a
///   shortcut: what the user made in it would go into the folder of the shortcut's owner;
/// - otherwise the claimant steps aside.
pub(crate) fn decide_name_contest(claim: &NameClaim<'_>) -> NameContestOutcome {
    let claimant = claim.claimant;
    if claim.has_earlier_rival {
        return NameContestOutcome::StepsAside;
    }
    if claim.has_the_name_in_cloud && claim.holder.is_some() && !claim.is_answered_taken {
        return if claim.is_listing_under_way { NameContestOutcome::WaitsForListing } else { NameContestOutcome::NameIsFree };
    }
    let holder = match claim.holder {
        None if claim.is_answered_taken && !claim.is_left_here => return if claim.is_listing_under_way { NameContestOutcome::WaitsForListing } else { NameContestOutcome::StepsAside },
        None => return NameContestOutcome::NameIsFree,
        Some(NameHolder::Leaves(_)) if claim.is_left_here => return NameContestOutcome::NameIsFree,
        Some(NameHolder::Leaves(holder)) => return NameContestOutcome::WaitsFor(holder),
        Some(NameHolder::IsHeldBack(_)) if claim.is_left_here => return NameContestOutcome::NameIsFree,
        Some(NameHolder::IsHeldBack(holder)) => return NameContestOutcome::WaitsFor(holder),
        Some(NameHolder::IsLeftByUpload { .. }) if claim.is_left_here => return NameContestOutcome::NameIsFree,
        // A file that cannot remove its leftover any more — it came to be left here, or has a binding — holds it no longer: the schema takes the leftover to the daemon's own removals then (the trigger `mismatched_item_file_unable`), and the holder is one with no file.
        Some(NameHolder::IsLeftByUpload { file: Some(file) }) => return NameContestOutcome::WaitsFor(file),
        Some(NameHolder::IsLeftByUpload { file: None }) => return NameContestOutcome::WaitsForRemovalOfHolder,
        Some(NameHolder::Stays(_)) if claim.is_listing_under_way => return NameContestOutcome::WaitsForListing,
        Some(NameHolder::Stays(holder)) => holder,
    };
    let is_new_in_cloud = holder.local.is_none() && holder.synced_place.is_none() && holder.synced_content.is_none();
    if claim.is_left_here || claimant.cloud_item.is_some() || !is_new_in_cloud || claim.holder_cannot_be_shown || claim.holder_is_shortcut || claimant.kind != holder.kind {
        return NameContestOutcome::StepsAside;
    }
    let content = |version: &'_ Option<ItemVersion>| version.as_ref().and_then(|version| version.content.clone());
    match (claimant.kind, compare_local_content(content(&claimant.local).as_ref(), content(&holder.cloud).as_ref())) {
        (ItemKind::Directory, _) | (ItemKind::File, ContentChange::Same) => NameContestOutcome::MergesWith(holder.local_item_id),
        (ItemKind::File, ContentChange::NotKnownWithoutHash) => NameContestOutcome::HashesLocalContent,
        (ItemKind::File, ContentChange::Changed) => NameContestOutcome::StepsAside,
    }
}

/// Whether the place the folder shows `item` at is to be its place in the cloud, by what the
/// plan answers for it: a new item of the folder, and an item whose move is sent.
fn claims_its_name(item: &Item, decision: Option<&ItemDecision>) -> bool {
    item.local.is_some() && (item.cloud_item.is_none() || matches!(decision, Some(ItemDecision::Step(SyncStep::Cloud(CloudStep::SendMove { .. })))))
}

/// Whether `holder`, which the cloud has under the name `name` of `directory`, leaves that
/// name by a sending of its own, by what the plan answers for it: its move elsewhere or its
/// removal is a step, or waits. A file removed here that waits for another item comes back
/// instead, and stays.
fn leaves_its_name(items: &PlanItems<'_>, holder: &Item, decision: Option<&ItemDecision>, directory: LocalItemId, name: &FoldedName) -> bool {
    let is_elsewhere_here = holder.local.as_ref().and_then(|local| local.place.as_ref()).is_some_and(|place| place.parent_local_item_id != directory || items.fold(&place.name) != *name);
    match decision {
        Some(ItemDecision::Step(SyncStep::Cloud(step))) => match step {
            CloudStep::SendMove { .. } => is_elsewhere_here,
            CloudStep::SendFileRemoval { .. } | CloudStep::SendDirectoryRemoval { .. } | CloudStep::SendShortcutRemoval { .. } => true,
            CloudStep::MakeDirectory { .. } | CloudStep::SendNewFile { .. } | CloudStep::SendContent { .. } => false,
        },
        Some(ItemDecision::Wait(reason)) => match SideChange::of_local(holder) {
            SideChange::Removed => match reason {
                WaitReason::AnotherItem(_) => false,
                WaitReason::ItemNotGiven(_) | WaitReason::Time { .. } | WaitReason::User(_) | WaitReason::RunningStep | WaitReason::StartUpCheck | WaitReason::Listing | WaitReason::ItemsInDirectoryNotGiven(_) => true,
            },
            SideChange::IsThere { place: PlaceChange::Moved, .. } => is_elsewhere_here,
            SideChange::IsThere { place: PlaceChange::Same, .. } | SideChange::NeverWas => false,
        },
        // A step towards the folder or of the rows alone sends nothing.
        Some(ItemDecision::Step(SyncStep::Folder(_) | SyncStep::Row(_)) | ItemDecision::NothingToDo | ItemDecision::Exclusion(_) | ItemDecision::Fault(_)) | None => false,
    }
}

/// What was decided of the names of a directory of the cloud.
pub(crate) struct NameContests {
    pub(crate) overrulings: Vec<Overruling>,
    /// The steps towards the cloud that now wait for a name another item leaves, by item:
    /// what waits in a circle goes through a temporary name
    /// ([`name_exchange`](super::name_exchange)).
    pub(crate) sendings_that_wait: BTreeMap<LocalItemId, CloudStep>,
}

/// Decides every item whose place here is to be its place in the cloud against what else has
/// or wants that name there ([`decide_name_contest`]), the items by their ids. An item
/// that is left here is decided too: it steps aside for an item of the cloud that stays at
/// its name, the same byte for byte — it is never sent, so a name of the cloud that only
/// folds to its own takes nothing from it, and the folder shows both. An item that is held back — a step is running for it, a program holds it open
/// for writing — is not decided, and as a holder it is waited for.
/// `places_taken_in_cloud` is what the cloud answered is taken, and
/// `items_left_by_uploads` the items an upload of this folder left in the cloud, each with
/// the file it was left by ([`SyncPlanInput`](super::SyncPlanInput)). `moves_taken_back` are the items whose move here does not stand
/// ([`move_cycle`](super::move_cycle)): such a holder stays at its name in the cloud.
pub(crate) fn settle_name_contests(
    cases: &[ItemCase<'_>],
    items: &PlanItems<'_>,
    answers: &ItemAnswers,
    computer_name: &str,
    places_taken_in_cloud: &BTreeMap<LocalItemId, ItemPlace>,
    items_left_by_uploads: &BTreeMap<LocalItemId, Option<LocalItemId>>,
    moves_taken_back: &BTreeSet<LocalItemId>,
) -> NameContests {
    let mut answers = OverruledAnswers::of(answers);
    let case_of: BTreeMap<LocalItemId, &ItemCase<'_>> = cases.iter().map(|case| (case.item.local_item_id, case)).collect();
    let is_left_here = |item: LocalItemId| case_of.get(&item).is_some_and(|case| case.sending.is_ignored);
    let cannot_be_shown = |item: LocalItemId| case_of.get(&item).is_some_and(|case| case.folder_visibility == FolderVisibility::CannotBeShown);
    let is_shortcut = |item: LocalItemId| case_of.get(&item).is_some_and(|case| case.is_shortcut);
    let mut sendings_that_wait = BTreeMap::new();
    let mut names_given: BTreeSet<(LocalItemId, FoldedName)> = BTreeSet::new();
    for (id, case) in &case_of {
        let (id, item) = (*id, case.item);
        let Some(place) = item.local.as_ref().and_then(|local| local.place.as_ref()) else { continue };
        let decision = answers.find(id).cloned();
        if answers.is_held(id) || !(is_left_here(id) || claims_its_name(item, decision.as_ref())) {
            continue;
        }
        let (directory, name) = (place.parent_local_item_id, items.fold(&place.name));
        let in_cloud = items.list_in_cloud_with_name(directory, &name);
        // An item that is left here is never sent: how the cloud compares names says nothing
        // of it, and only an item the cloud has under its very name needs its place.
        let has_the_place = |holder: &&Item| !is_left_here(id) || holder.cloud.as_ref().and_then(|cloud| cloud.place.as_ref()).is_some_and(|in_cloud| in_cloud.name == place.name);
        // What the claimant's own upload left is no holder: the step that sends the
        // claimant again removes it first. An answer of the cloud that the name is taken is
        // never of it: while such an answer stands the claimant is not sent to the name,
        // and an upload that went through leaves it.
        let is_own_leftover = |holder: &LocalItemId| items_left_by_uploads.get(holder) == Some(&Some(id));
        let holder = in_cloud.iter().filter(|holder| **holder != id && !is_own_leftover(holder)).filter_map(|holder| items.find(*holder)).find(has_the_place);
        let holder_cannot_be_shown = holder.is_some_and(|holder| cannot_be_shown(holder.local_item_id));
        let holder_is_shortcut = holder.is_some_and(|holder| is_shortcut(holder.local_item_id));
        let holder = holder.map(|holder| {
            if answers.is_held(holder.local_item_id) {
                NameHolder::IsHeldBack(holder.local_item_id)
            } else if let Some(file) = items_left_by_uploads.get(&holder.local_item_id) {
                NameHolder::IsLeftByUpload { file: *file }
            } else if !moves_taken_back.contains(&holder.local_item_id) && leaves_its_name(items, holder, answers.find(holder.local_item_id), directory, &name) {
                NameHolder::Leaves(holder.local_item_id)
            } else {
                NameHolder::Stays(holder)
            }
        });
        let is_earlier_rival = |rival: &&Item| {
            let rival_id = rival.local_item_id;
            rival_id != id && !in_cloud.contains(&rival_id) && !is_left_here(rival_id) && claims_its_name(rival, answers.find(rival_id)) && (rival.unsent_since, rival_id) < (item.unsent_since, id)
        };
        let has_earlier_rival = !is_left_here(id) && items.list_shown_with_name(directory, &name).into_iter().filter_map(|rival| items.find(rival)).any(|rival| is_earlier_rival(&rival));
        let claim = NameClaim {
            claimant: item,
            is_left_here: is_left_here(id),
            holder,
            has_earlier_rival,
            is_answered_taken: places_taken_in_cloud.get(&id) == Some(place),
            holder_cannot_be_shown,
            holder_is_shortcut,
            has_the_name_in_cloud: in_cloud.contains(&id),
            is_listing_under_way: case.is_listing_under_way,
        };
        let sending = match &decision {
            Some(ItemDecision::Step(SyncStep::Cloud(step @ (CloudStep::MakeDirectory { .. } | CloudStep::SendNewFile { .. } | CloudStep::SendMove { .. })))) => Some(step.clone()),
            _ => None,
        };
        match (decide_name_contest(&claim), sending) {
            (NameContestOutcome::NameIsFree, _) | (NameContestOutcome::WaitsFor(_) | NameContestOutcome::WaitsForListing | NameContestOutcome::WaitsForRemovalOfHolder, None) => {}
            (NameContestOutcome::WaitsFor(holder), Some(sending)) => {
                sendings_that_wait.insert(id, sending);
                answers.overrule(id, ItemDecision::Wait(WaitReason::AnotherItem(holder)));
            }
            (NameContestOutcome::WaitsForListing, Some(_)) => answers.overrule(id, ItemDecision::Wait(WaitReason::Listing)),
            // No step of the claimant runs: it waits for the request by which the daemon
            // removes the holder by itself, which is not settled yet. That lasts seconds,
            // and of the reasons a wait has, a running step says it nearest. A wait for
            // the holder itself would end at an item a rule leaves out, a fault.
            (NameContestOutcome::WaitsForRemovalOfHolder, Some(_)) => answers.overrule(id, ItemDecision::Wait(WaitReason::RunningStep)),
            (NameContestOutcome::MergesWith(holder), _) => {
                let Some(cloud) = items.find(holder) else { continue };
                answers.overrule(id, ItemDecision::Step(SyncStep::Row(RowStep::MergeItems { local: ItemVersions::of(item), cloud: ItemVersions::of(cloud) })));
                answers.overrule(holder, ItemDecision::Wait(WaitReason::AnotherItem(id)));
            }
            (NameContestOutcome::HashesLocalContent, _) => {
                if !matches!(decision, Some(ItemDecision::Wait(WaitReason::Time { .. }))) {
                    answers.overrule(id, ItemDecision::Step(SyncStep::Row(RowStep::HashLocalContent { item: ItemVersions::of(item) })));
                }
            }
            (NameContestOutcome::StepsAside, _) => {
                let is_taken = |candidate: &OsStr| {
                    let candidate = items.fold(candidate);
                    !items.list_shown_with_name(directory, &candidate).is_empty() || !items.list_in_cloud_with_name(directory, &candidate).is_empty() || names_given.contains(&(directory, candidate))
                };
                let decision = match find_free_conflict_copy_name(&place.name, item.cloud_web_link_extension.as_deref(), computer_name, is_taken) {
                    Some(name) => {
                        names_given.insert((directory, items.fold(&name)));
                        ItemDecision::Step(SyncStep::Folder(FolderStep::RenameToConflictCopy { item: ItemVersions::of(item), name }))
                    }
                    None => ItemDecision::Fault(PlanFault::NoFreeName(id)),
                };
                answers.overrule(id, decision);
            }
        }
    }
    NameContests { overrulings: answers.into_overrulings(), sendings_that_wait }
}

#[cfg(test)]
mod tests;
