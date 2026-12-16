//! The items the rows say the cloud has under one name of a directory.
//!
//! Under the same name, byte for byte, OneDrive has one item: two rows that say otherwise
//! are rows of a listing that is being written, page by page — the page that moves the
//! first away is still to come — or rows a full listing mends. Google Drive holds any
//! number of items under one name (`NameRule::NotUnique`): the listing that ends gives
//! every one but the first a duplicate number (`item_store`'s `duplicate_numbers`), and
//! until it ended the second waits for it.
//!
//! Under two names the plan's own rule folds to one (`FoldedName`), the cloud is the
//! judge: once no listing is under way it has listed both, so they are two items, and each
//! is shown under its own name. While a listing is being written the second waits for it,
//! as the first may only have been renamed.

use konedrive_cloud::NameRule;

use super::item_decision::{ItemAnswers, ItemCase, ItemDecision, Overruling};
use super::plan_items::PlanItems;
use super::sync_step::{FolderStep, SyncStep};
use super::{PlanFault, WaitReason};
use crate::model::LocalItemId;

/// What stands against an item coming to the place the cloud has it at, among the other
/// items the cloud is said to have there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EarlierNameHolder {
    /// No row with a lower id has a name that folds to the item's.
    None,
    /// One has the very name.
    OfSameName,
    /// One has another name that folds to the item's.
    OfNameFoldedToOne,
}

/// What becomes of an item that comes to the cloud's place here, when another row says
/// the cloud has an item under that name; `None` when it comes.
///
/// - While a listing is under way it waits for the listing, whichever way the names are
///   one.
/// - With none under way, the very name on two rows is, under a rule of one item per name,
///   what the cloud cannot have: a full listing mends the rows. Under
///   `NameRule::NotUnique` it is two items, and the second waits for the next listing's
///   end, which gives it its number: one a step of this folder confirmed since the last.
///   Two names that fold to one are two items.
pub(crate) fn decide_second_holder(item: LocalItemId, earlier: EarlierNameHolder, is_listing_under_way: bool, rule: NameRule) -> Option<ItemDecision> {
    match (earlier, is_listing_under_way, rule) {
        (EarlierNameHolder::None, ..) => None,
        (EarlierNameHolder::OfSameName | EarlierNameHolder::OfNameFoldedToOne, true, _) => Some(ItemDecision::Wait(WaitReason::Listing)),
        (EarlierNameHolder::OfSameName, false, NameRule::Unique(_)) => Some(ItemDecision::Fault(PlanFault::FullListingNeeded(item))),
        (EarlierNameHolder::OfSameName, false, NameRule::NotUnique) => Some(ItemDecision::Wait(WaitReason::Listing)),
        (EarlierNameHolder::OfNameFoldedToOne, false, _) => None,
    }
}

/// Of the items the cloud is said to have under one name of a directory, the one with the
/// lowest id is shown or moved here to that place by this plan; what becomes of every other
/// one is [`decide_second_holder`].
pub(crate) fn bring_one_holder_of_each_name_here(cases: &[ItemCase<'_>], items: &PlanItems<'_>, answers: &ItemAnswers) -> Vec<Overruling> {
    let mut overrulings = Vec::new();
    for case in cases {
        let id = case.item.local_item_id;
        let comes_to_clouds_place = matches!(answers.find(id), Some(ItemDecision::Step(SyncStep::Folder(FolderStep::ShowItem { .. } | FolderStep::MoveItem { .. } | FolderStep::TakeMoveBack { .. }))));
        let Some(place) = case.item.cloud.as_ref().and_then(|cloud| cloud.place.as_ref()).filter(|_| comes_to_clouds_place) else { continue };
        let earlier: Vec<LocalItemId> = items.list_in_cloud_with_name(place.parent_local_item_id, &items.fold(&place.name)).into_iter().filter(|holder| *holder < id).collect();
        let has_same_name = |holder: &LocalItemId| items.find(*holder).and_then(|row| row.cloud.as_ref()).and_then(|cloud| cloud.place.as_ref()).is_some_and(|held| held.name == place.name);
        let earlier = match (earlier.is_empty(), earlier.iter().any(has_same_name)) {
            (true, _) => EarlierNameHolder::None,
            (false, true) => EarlierNameHolder::OfSameName,
            (false, false) => EarlierNameHolder::OfNameFoldedToOne,
        };
        overrulings.extend(decide_second_holder(id, earlier, case.is_listing_under_way, items.name_rule()).map(|decision| Overruling::of(id, decision)));
    }
    overrulings
}
