//! What the two sides' changes mean for one item by itself: the three tables of the sync
//! plan (whether the item exists, its place, its content), cell by cell. A decision of typed
//! cases: it is given the item's row and what the plan knows about it as values
//! ([`ItemCase`]) and answers one step, one wait, or that nothing is done. It reads no other
//! row and decides nothing between items.
//!
//! One step per item: where an item needs more than one (a move and new content), the
//! place goes first, and the plan made after it decides the rest.

use std::collections::{HashMap, HashSet};

use k1drive_reason::Reason;

use super::removed_directory::{decide_directory_removal, decide_shortcut_removal, is_directory_removed_here, DirectoryRemovalOutcome, ItemBelowRemovedDirectory};
use super::sending_obstacle::{find_sending_obstacle, SentPart, SendingConditions, SendingObstacle};
use super::shared_removal::{decide_shared_removal, SharedRemoval, SharedRemovalCase};
use super::side_change::{compare_local_content, is_same_content_but_for_time, ContentChange, PlaceChange, SideChange};
use super::sync_step::{FolderStep, ItemVersions, CloudStep, RowStep, SyncStep};
use super::{ExclusionReason, PlanFault, WaitReason};
use crate::model::{ContentPresence, FolderVisibility, Item, ItemKind, LocalItemId, CloudItemReference};

/// What the plan answers for one item by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ItemDecision {
    /// The two sides agree, or the row is no item: a row with a binding alone.
    NothingToDo,
    Step(SyncStep),
    Wait(WaitReason),
    /// A rule leaves the item out: nothing is done for it, and it waits for nothing.
    Exclusion(ExclusionReason),
    /// What the plan found of the item that must never be.
    Fault(PlanFault),
}

/// What a decision between items answers for one item, in place of what was answered for it
/// before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Overruling {
    pub(crate) item: LocalItemId,
    pub(crate) decision: ItemDecision,
}

impl Overruling {
    pub(crate) fn of(item: LocalItemId, decision: ItemDecision) -> Self {
        Self { item, decision }
    }
}

/// What the plan answers for each item it was given: the answer of every item by its id,
/// and the order the items were given in.
///
/// A decision between items reads it and changes nothing of it: it answers its
/// [`Overruling`]s, and [`make_sync_plan`](super::make_sync_plan) alone puts them in place
/// ([`overrule`](Self::overrule)). An item that is held back whatever its row and the other
/// items say — a step is running for it, a program holds it open for writing, the check at
/// start could not decide it ([`find_hold`]) — keeps that answer: no overruling takes its
/// place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ItemAnswers {
    order: Vec<LocalItemId>,
    by_item: HashMap<LocalItemId, ItemDecision>,
    held: HashSet<LocalItemId>,
}

impl ItemAnswers {
    /// What each of `cases` is answered by itself ([`decide_item`]).
    pub(crate) fn of(cases: &[ItemCase<'_>]) -> Self {
        let mut all = Self { order: Vec::new(), by_item: HashMap::new(), held: HashSet::new() };
        for case in cases {
            let (item, decision) = (case.item.local_item_id, decide_item(case));
            if find_hold(case).is_some_and(|hold| decision == ItemDecision::Wait(hold)) {
                all.held.insert(item);
            }
            if all.by_item.insert(item, decision).is_none() {
                all.order.push(item);
            }
        }
        all
    }

    /// The answer for `item`; `None` for an item that was not given.
    pub(crate) fn find(&self, item: LocalItemId) -> Option<&ItemDecision> {
        self.by_item.get(&item)
    }

    /// Whether `item` is held back whatever the other items say: its answer stands.
    pub(crate) fn is_held(&self, item: LocalItemId) -> bool {
        self.held.contains(&item)
    }

    /// The items, in the order they were given.
    pub(crate) fn items(&self) -> &[LocalItemId] {
        &self.order
    }

    /// Each of `overrulings` is the answer for its item from now on, in their order.
    /// Nothing for an item that was not given, and nothing for an item that is held back.
    pub(crate) fn overrule(&mut self, overrulings: Vec<Overruling>) {
        for Overruling { item, decision } in overrulings {
            if self.held.contains(&item) {
                continue;
            }
            if let Some(answer) = self.by_item.get_mut(&item) {
                *answer = decision;
            }
        }
    }

    /// Every item with its answer, in the order the items were given.
    pub(crate) fn into_ordered(mut self) -> Vec<(LocalItemId, ItemDecision)> {
        self.order.iter().filter_map(|item| self.by_item.remove(item).map(|decision| (*item, decision))).collect()
    }
}

/// The answers as one decision between items has them while it decides: those it was given,
/// with its own overrulings so far in place. A decision that settles one item after another
/// reads here what it answered for the earlier ones. Its overrulings are what it answers.
pub(crate) struct OverruledAnswers<'a> {
    given: &'a ItemAnswers,
    overrulings: Vec<Overruling>,
    overruled: HashMap<LocalItemId, ItemDecision>,
}

impl<'a> OverruledAnswers<'a> {
    pub(crate) fn of(given: &'a ItemAnswers) -> Self {
        Self { given, overrulings: Vec::new(), overruled: HashMap::new() }
    }

    /// The answer for `item` as it stands now; `None` for an item that was not given.
    pub(crate) fn find(&self, item: LocalItemId) -> Option<&ItemDecision> {
        self.overruled.get(&item).or_else(|| self.given.find(item))
    }

    pub(crate) fn is_held(&self, item: LocalItemId) -> bool {
        self.given.is_held(item)
    }

    pub(crate) fn items(&self) -> &[LocalItemId] {
        self.given.items()
    }

    /// `decision` is the answer for `item` from now on, as [`ItemAnswers::overrule`] will
    /// put it: not for an item that was not given, nor for one that is held back.
    pub(crate) fn overrule(&mut self, item: LocalItemId, decision: ItemDecision) {
        if self.given.find(item).is_none() || self.given.is_held(item) {
            return;
        }
        self.overruled.insert(item, decision.clone());
        self.overrulings.push(Overruling::of(item, decision));
    }

    pub(crate) fn into_overrulings(self) -> Vec<Overruling> {
        self.overrulings
    }
}

/// The directory the folder shows an item in, as the cloud knows that directory: where a
/// step towards the cloud sends the item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LocalDirectoryBinding {
    /// The cloud has the directory, as this item.
    Bound(CloudItemReference),
    /// The directory has no binding, or the cloud does not have it by its row: which
    /// directory.
    NotBound(LocalItemId),
    /// The directory's row was not given: which directory.
    NotGiven(LocalItemId),
    /// The directory is left here, and so never in the cloud: which directory.
    LeftHere(LocalItemId),
    /// The cloud has the directory where the folder cannot show it: which directory. What
    /// the user made is not sent into it.
    CannotBeShown(LocalItemId),
    /// The folder does not show the item.
    NoLocalPlace,
}

/// Whether the folder can take the place the cloud has an item at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalPlaceAvailability {
    /// The folder shows the directory, and nothing but the item itself has the name there.
    Free,
    /// The folder does not show the directory yet, or its row was not given: which directory.
    DirectoryNotShown(LocalItemId),
    /// The directory was removed here, or the cloud has it in one that was, and the folder
    /// will not show it: which.
    DirectoryRemovedHere(LocalItemId),
    /// The folder shows another item under that name there: which.
    NameTaken(LocalItemId),
    /// The name is not the name of a directory entry.
    NameUnusable,
    /// The cloud has no place for the item.
    NoCloudPlace,
    /// The place is the temporary name the item goes through in the cloud
    /// ([`TemporaryName`](crate::TemporaryName)), and the folder shows the item: the cloud
    /// has it there by this folder's own request, in the middle of an exchange of names.
    /// The folder never takes that place; the item's place here is sent.
    IsTemporaryName,
    /// The folder does not show the item, and the place is the temporary name another
    /// item goes through in the cloud, a new item of the folder that has no binding yet:
    /// which. A listing made this row of what that item's
    /// own request put there, before the request's commit was written. The folder never
    /// shows it there: that item's step takes the row over, or forgets the name.
    IsTemporaryNameOf(LocalItemId),
}

/// Whose the content is that the cloud has of a file, where it is not the one agreed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloudContentOrigin {
    /// The cloud's: another client or the cloud itself changed it.
    Cloud,
    /// What an upload of this folder into the item left there in place of what it sent
    /// ([`OwnUploadContent`](crate::OwnUploadContent)): no change of the cloud's. The local
    /// content stands.
    OwnUpload,
}

/// One item as the plan decides on it: its row, and what the plan was given or found among
/// the other rows about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ItemCase<'a> {
    pub(crate) item: &'a Item,
    /// Whether the folder can show the item as the cloud has it.
    pub(crate) folder_visibility: FolderVisibility,
    /// A listing is being written: what the rows say the cloud removed, or the folder
    /// cannot show, a later page may take back.
    pub(crate) is_listing_under_way: bool,
    /// The item is of a shared folder, and a full listing of that one or of another in its drive,
    /// asked for or under way, may say the owner has it there (`docs/design/shared-folders.md`
    /// §3.4). Only what the plan would do because the cloud no longer has the item waits for it.
    pub(crate) may_be_in_full_listing: bool,
    /// A shared folder is shown at the item.
    pub(crate) is_shortcut: bool,
    /// What the plan folds names by: the store's rule.
    pub(crate) name_rule: k1drive_cloud::NameRule,
    pub(crate) has_running_step: bool,
    pub(crate) is_open_for_writing: bool,
    /// The check of the backing directory at start could not decide the item, or a
    /// directory the folder shows it in or the two sides agreed it is in, at any depth.
    pub(crate) is_left_by_start_up_check: bool,
    /// A request that is not settled sends an item into the item, a directory.
    pub(crate) is_sent_into_by_running_step: bool,
    pub(crate) is_pinned: bool,
    pub(crate) local_directory: LocalDirectoryBinding,
    pub(crate) local_place_availability: LocalPlaceAvailability,
    /// An upload of this folder left the item in the cloud with other content than was
    /// sent, and it waits to be removed there.
    pub(crate) is_left_by_upload: bool,
    pub(crate) cloud_content_origin: CloudContentOrigin,
    /// One of the items the folder shows in the item, a directory.
    pub(crate) first_shown_in_it: Option<LocalItemId>,
    /// The item is no directory whose answer is made from what is in it, or the plan was
    /// given all of that: for a directory that was removed here, all the cloud has in it
    /// and below it; for one that leaves the folder or gives up its binding, all the
    /// folder shows in it.
    pub(crate) is_given_with_all_in_it: bool,
    /// The first directory above the item in the cloud, on the way up to the root, whose row
    /// was not given.
    pub(crate) cloud_directory_not_given: Option<LocalItemId>,
    /// The item is a directory in which the folder shows an item the two sides agreed is
    /// in it, or the cloud has in it: its binding is no guess, whatever its own row agrees
    /// on.
    pub(crate) holds_what_was_agreed_on_in_it: bool,
    /// For a directory that was removed here: what the rows and the caller say of each item
    /// the cloud has below it, at any depth. What its removal is decided from.
    pub(crate) below_in_cloud: Vec<ItemBelowRemovedDirectory>,
    /// For an item that was removed here: the case in which its removal is sent to the owner of
    /// the folder it is in, or waits ([`shared_removal`](super::shared_removal)).
    pub(crate) removal: SharedRemovalCase,
    pub(crate) sending: SendingConditions,
}

impl ItemCase<'_> {
    fn versions(&self) -> ItemVersions {
        ItemVersions::of(self.item)
    }

    /// What becomes of the removal of the item, a directory that was removed here
    /// ([`decide_directory_removal`]). `None` for any other item, and where the directory
    /// is answered before its removal is decided: it is held back, or the plan was not
    /// given all that is in it or the directories above it.
    pub(crate) fn find_directory_removal_outcome(&self) -> Option<DirectoryRemovalOutcome> {
        if !is_directory_removed_here(self.item) || find_hold(self).is_some() || !self.is_given_with_all_in_it || self.cloud_directory_not_given.is_some() {
            return None;
        }
        Some(self.decide_directory_removal())
    }

    /// What becomes of the removal of the item, a directory that was removed here: that of a
    /// shortcut ([`decide_shortcut_removal`]) or of a directory ([`decide_directory_removal`]),
    /// from what is below it.
    fn decide_directory_removal(&self) -> DirectoryRemovalOutcome {
        if self.is_shortcut {
            decide_shortcut_removal(&self.below_in_cloud)
        } else {
            decide_directory_removal(self.is_listing_under_way, &self.below_in_cloud)
        }
    }

    /// Whether the cloud's having the item no more is not known yet: a listing may say it has it,
    /// one under way, one asked for, or the next one of a shared folder that was not listed to its
    /// end or cannot be read now.
    pub(crate) fn may_be_listed_yet(&self) -> bool {
        self.is_listing_under_way || self.may_be_in_full_listing || self.sending.shared_folder_hold.is_some_and(|hold| !hold.is_folder_listed())
    }

    /// Whether the item is a directory that was removed here whose removal is of the folder
    /// alone: nothing is sent for it, and nothing below it waits for a removal.
    pub(crate) fn is_removal_of_folder_alone(&self) -> bool {
        self.find_directory_removal_outcome() == Some(DirectoryRemovalOutcome::IsOfFolderAlone)
    }

    /// Whether the item is a directory that was removed here in a shared folder and that could
    /// be sent, but waits for the person's answer, its own or that of an item below it: each item
    /// below it waits by itself.
    pub(crate) fn waits_for_answer(&self) -> bool {
        matches!(self.find_directory_removal_outcome(), Some(DirectoryRemovalOutcome::IsSent { .. })) && decide_shared_removal(self.removal) != SharedRemoval::IsSent
    }
}

/// The row of the item of `case`, or what the plan was given about it, says what no
/// operation leaves.
fn row_fault(case: &ItemCase<'_>) -> ItemDecision {
    ItemDecision::Fault(PlanFault::RowAgainstRules(case.item.local_item_id))
}

/// What the rows say of the item of `case` in the cloud cannot be judged yet: it waits for the
/// listing that is under way or asked for, and with none, the rows are at fault and a full
/// listing mends them.
fn wait_for_listing(case: &ItemCase<'_>) -> ItemDecision {
    if case.may_be_listed_yet() {
        ItemDecision::Wait(WaitReason::Listing)
    } else {
        ItemDecision::Fault(PlanFault::FullListingNeeded(case.item.local_item_id))
    }
}

fn cloud_step(step: CloudStep) -> ItemDecision {
    ItemDecision::Step(SyncStep::Cloud(step))
}

fn folder_step(step: FolderStep) -> ItemDecision {
    ItemDecision::Step(SyncStep::Folder(step))
}

fn row_step(step: RowStep) -> ItemDecision {
    ItemDecision::Step(SyncStep::Row(step))
}

/// What holds the item of `case` back whatever its row and the other items say: a step is
/// running for it — a request about it is not settled —, a program holds it open for
/// writing, the check of the backing directory at start could not decide it or a directory
/// it is in, or it is a directory the folder does not show into which a request that is
/// not settled sends an item. Nothing of such an item is planned, by itself or between
/// items: nothing of it is sent, and nothing is taken over for it. These are what the rows
/// cannot say; what the rows do say of a directory's removal is the removal's own
/// condition ([`decide_directory_removal`]).
pub(crate) fn find_hold(case: &ItemCase<'_>) -> Option<WaitReason> {
    if case.has_running_step {
        Some(WaitReason::RunningStep)
    } else if case.is_open_for_writing {
        Some(WaitReason::User(Reason::OpenForWriting))
    } else if case.is_left_by_start_up_check {
        Some(WaitReason::StartUpCheck)
    } else if case.is_sent_into_by_running_step && case.item.local.is_none() {
        // A directory the folder does not show any more, into which a step still sends an
        // item: its removal would take that item with it.
        Some(WaitReason::RunningStep)
    } else {
        None
    }
}

/// What the plan answers for the item of `case`. The first that holds:
///
/// - the root of the folder is never planned, and a row the rules of the rows refuse is a
///   fault;
/// - a row with no version on either side and nothing agreed on is no item;
/// - an item with a step running waits for it;
/// - an item a program holds open for writing is not planned at all;
/// - a directory whose answer is made from what is in it, given without all of that, says
///   so;
/// - otherwise the tables decide ([`decide_existence`]).
pub(crate) fn decide_item(case: &ItemCase<'_>) -> ItemDecision {
    let item = case.item;
    if item.local_item_id == LocalItemId::ROOT {
        return ItemDecision::NothingToDo;
    }
    if item.cloud_item.is_none() && (item.cloud.is_some() || item.synced_place.is_some() || item.synced_content.is_some()) {
        return row_fault(case);
    }
    let (here, in_cloud) = (SideChange::of_local(item), SideChange::of_cloud(item));
    if (here, in_cloud) == (SideChange::NeverWas, SideChange::NeverWas) {
        return ItemDecision::NothingToDo;
    }
    if let Some(hold) = find_hold(case) {
        return ItemDecision::Wait(hold);
    }
    if !case.is_given_with_all_in_it {
        return ItemDecision::Wait(WaitReason::ItemsInDirectoryNotGiven(item.local_item_id));
    }
    decide_existence(case, here, in_cloud)
}

/// What the content table answers for the file of `case` while its place waits: its step,
/// when the table has one. `None` for an item that is held back, for one that is not a file
/// both sides have, and when nothing of its content is to do or what is to do waits
/// itself.
///
/// One step per item, the place first: but a place that waits for the user may wait for
/// good, and the content of the file is the cloud's and the folder's all the same.
pub(crate) fn decide_content_while_place_waits(case: &ItemCase<'_>) -> Option<SyncStep> {
    let item = case.item;
    if find_hold(case).is_some() || item.kind != ItemKind::File {
        return None;
    }
    // Of a file the folder cannot show, the content that was changed here alone is decided,
    // as where its place does not wait ([`decide_item_that_cannot_be_shown`]).
    let is_decided = |here: ContentChange| match case.folder_visibility {
        FolderVisibility::CanBeShown => true,
        FolderVisibility::CannotBeShown => !case.is_listing_under_way && here != ContentChange::Same,
        FolderVisibility::NotKnownYet | FolderVisibility::NotInCloud => false,
    };
    match (SideChange::of_local(item), SideChange::of_cloud(item)) {
        (SideChange::IsThere { content: here, .. }, SideChange::IsThere { .. }) if !is_decided(here) => None,
        (SideChange::IsThere { content: here, .. }, SideChange::IsThere { content: in_cloud, .. }) => match decide_content(case, here, in_cloud) {
            ItemDecision::Step(step) => Some(step),
            ItemDecision::NothingToDo | ItemDecision::Wait(_) | ItemDecision::Exclusion(_) | ItemDecision::Fault(_) => None,
        },
        (SideChange::IsThere { .. } | SideChange::Removed | SideChange::NeverWas, _) => None,
    }
}

/// The table "whether the item exists": what was done here against what was done in
/// the cloud.
pub(crate) fn decide_existence(case: &ItemCase<'_>, here: SideChange, in_cloud: SideChange) -> ItemDecision {
    use SideChange::{IsThere, NeverWas, Removed};
    match (here, in_cloud) {
        (IsThere { place: here_place, content: here_content }, IsThere { place: cloud_place, content: cloud_content }) => {
            decide_item_on_both_sides(case, (here_place, here_content), (cloud_place, cloud_content))
        }
        (IsThere { place, content }, Removed) => decide_removed_in_cloud(case, place, content),
        (IsThere { .. }, NeverWas) if case.item.cloud_item.is_some() => decide_bound_item_cloud_never_listed(case),
        (IsThere { .. }, NeverWas) => decide_new_here(case),
        (Removed, IsThere { content, .. }) => decide_removed_here(case, content),
        (Removed, Removed) if case.may_be_listed_yet() => ItemDecision::Wait(WaitReason::Listing),
        (Removed, Removed) => row_step(RowStep::AgreeOnRemoval { item: case.versions() }),
        // What an upload of this folder left there is no item another made: it is not
        // shown, whatever a listing under way may yet say of it.
        (NeverWas, IsThere { .. }) if case.is_left_by_upload => ItemDecision::Exclusion(ExclusionReason::LeftByUpload),
        (NeverWas, IsThere { .. }) => show_cloud_item(case),
        (NeverWas, NeverWas) => ItemDecision::NothingToDo,
        // Both sides are read against one synced version: where one side removed the item
        // something was agreed on, and the other cannot have never had it.
        (Removed, NeverWas) | (NeverWas, Removed) => row_fault(case),
    }
}

/// The folder shows the item no more; a directory waits for what the folder shows in it.
fn remove_item_here(case: &ItemCase<'_>) -> ItemDecision {
    match (case.item.kind, case.first_shown_in_it) {
        (ItemKind::Directory, Some(shown_in_it)) => ItemDecision::Wait(WaitReason::AnotherItem(shown_in_it)),
        _ => folder_step(FolderStep::RemoveItem { item: case.versions() }),
    }
}

/// Is there here, removed in the cloud. Nothing is done while a listing is under way, or another
/// shared folder of the drive may have the item.
///
/// - A file neither moved nor changed here goes, its clean copy with it.
/// - A file whose content was changed here is sent again as a new item.
/// - A file moved here is sent again at its new place when its content is on disk, and goes
///   when it is not.
/// - A directory goes, moved here or not, once the folder shows nothing in it.
fn decide_removed_in_cloud(case: &ItemCase<'_>, place: PlaceChange, content: ContentChange) -> ItemDecision {
    if case.may_be_listed_yet() {
        return ItemDecision::Wait(WaitReason::Listing);
    }
    match (case.item.kind, place, content, case.item.content_presence) {
        (ItemKind::Directory, _, _, _) => remove_item_here(case),
        (ItemKind::File, _, ContentChange::Changed | ContentChange::NotKnownWithoutHash, _) | (ItemKind::File, PlaceChange::Moved, ContentChange::Same, ContentPresence::OnDisk) => {
            row_step(RowStep::GiveUpBinding { item: case.versions() })
        }
        (ItemKind::File, PlaceChange::Same, ContentChange::Same, _) | (ItemKind::File, PlaceChange::Moved, ContentChange::Same, ContentPresence::NotOnDisk) => remove_item_here(case),
    }
}

/// The folder shows an item that has a binding, and no listing said what the cloud has of
/// it: a store that was lost, or a daemon that died between marking an uploaded file and
/// its row. A listing under way will say; with none, the cloud does not have the item, and
/// it is sent as a new one.
fn decide_bound_item_cloud_never_listed(case: &ItemCase<'_>) -> ItemDecision {
    if case.may_be_listed_yet() {
        return ItemDecision::Wait(WaitReason::Listing);
    }
    row_step(RowStep::GiveUpBinding { item: case.versions() })
}

/// What keeps `sent_part` of the item from being sent, as the plan answers it; `None` when it
/// is sent.
fn find_decision_not_to_send(case: &ItemCase<'_>, sent_part: SentPart) -> Option<ItemDecision> {
    Some(match find_sending_obstacle(sent_part, &case.sending)? {
        SendingObstacle::Ignored => ItemDecision::Exclusion(ExclusionReason::NameIgnored),
        SendingObstacle::NameRefused(reason) => ItemDecision::Wait(WaitReason::User(reason)),
        SendingObstacle::CloudFull => ItemDecision::Wait(WaitReason::User(Reason::WaitingForSpace)),
        SendingObstacle::QuietTime { until } => ItemDecision::Wait(WaitReason::Time { until, reason: Reason::QuietTime }),
        SendingObstacle::Refused(reason) => ItemDecision::Wait(WaitReason::User(reason)),
        SendingObstacle::TriedAgainLater { until, reason } => ItemDecision::Wait(WaitReason::Time { until, reason }),
        SendingObstacle::SharedFolderHeld(reason) => ItemDecision::Wait(WaitReason::User(reason)),
        // The shared folder's first listing says what it holds: under way, it is waited for;
        // not begun yet, the daemon begins it by itself.
        SendingObstacle::SharedFolderNotListed if case.is_listing_under_way => ItemDecision::Wait(WaitReason::Listing),
        SendingObstacle::SharedFolderNotListed => ItemDecision::Wait(WaitReason::User(Reason::BeingChecked)),
    })
}

/// What keeps the removal of the item from being sent, as the plan answers it; `None` when it
/// is sent. Of an item of a shared folder the person's answer is waited for first, whatever
/// holds the folder: until then the item can be brought back. A directory that was answered for
/// waits for what was removed with it and was not.
fn find_decision_not_to_remove(case: &ItemCase<'_>) -> Option<ItemDecision> {
    match decide_shared_removal(case.removal) {
        SharedRemoval::WaitsForAnswer => Some(ItemDecision::Wait(WaitReason::User(Reason::RemovalNotConfirmed))),
        SharedRemoval::WaitsForAnswerOf(below) => Some(ItemDecision::Wait(WaitReason::AnotherItem(below))),
        SharedRemoval::IsSent => find_decision_not_to_send(case, SentPart::Removal),
    }
}

/// A step towards the cloud that sends the item into the directory the folder shows it in,
/// under its name here: made by `step` from that directory's binding and the name. Waits
/// for the directory while the cloud does not have it or its row was not given, and for a
/// listing while the cloud's root is not known for the root of the folder. Waits for the user
/// where the directory is left here, and where the cloud has it and the folder cannot show
/// it: what the user made is not sent into what the folder cannot show; a listing under way
/// may yet say otherwise of that directory.
fn send_into_local_directory(case: &ItemCase<'_>, step: impl FnOnce(CloudItemReference, std::ffi::OsString) -> CloudStep) -> ItemDecision {
    let Some(place) = case.item.local.as_ref().and_then(|local| local.place.as_ref()) else { return row_fault(case) };
    match &case.local_directory {
        LocalDirectoryBinding::Bound(directory) => cloud_step(step(directory.clone(), place.name.clone())),
        LocalDirectoryBinding::NotBound(LocalItemId::ROOT) => wait_for_listing(case),
        LocalDirectoryBinding::NotBound(directory) | LocalDirectoryBinding::NotGiven(directory) => ItemDecision::Wait(WaitReason::AnotherItem(*directory)),
        LocalDirectoryBinding::CannotBeShown(_) if case.is_listing_under_way => ItemDecision::Wait(WaitReason::Listing),
        LocalDirectoryBinding::LeftHere(_) | LocalDirectoryBinding::CannotBeShown(_) => ItemDecision::Wait(WaitReason::User(Reason::Parent)),
        LocalDirectoryBinding::NoLocalPlace => row_fault(case),
    }
}

/// Is there here, never was in the cloud: new here, it is sent, unless a rule says it is not.
fn decide_new_here(case: &ItemCase<'_>) -> ItemDecision {
    let item = case.versions();
    match case.item.kind {
        ItemKind::Directory => find_decision_not_to_send(case, SentPart::NewDirectory)
            .unwrap_or_else(|| send_into_local_directory(case, |parent, name| CloudStep::MakeDirectory { item, parent, name })),
        ItemKind::File => find_decision_not_to_send(case, SentPart::NewFile)
            .unwrap_or_else(|| send_into_local_directory(case, |parent, name| CloudStep::SendNewFile { item, parent, name })),
    }
}

/// Removed here, is there in the cloud.
///
/// - A file whose content the cloud changed comes back, and where the folder cannot show it,
///   what was agreed on is forgotten, so that its row is that of an item of the cloud the
///   folder cannot show. A content an upload of this folder left
///   ([`CloudContentOrigin::OwnUpload`]) is no change of the cloud's: the removal is
///   sent.
/// - The removal of any other file is sent, guarded by the item tag, also when the cloud moved
///   it.
/// - A directory's removal is unguarded and takes all the cloud has in the directory: it is
///   sent only when all of that was shown here and removed here by the user and none of
///   it is a file whose content the cloud changed since, waits while something of it is
///   shown or held back or a listing is under way, and is otherwise of the folder alone —
///   what was agreed on of the directory is forgotten ([`decide_directory_removal`]).
/// - A removal that is to be sent to the owner of a shared folder waits for the person's answer
///   first ([`find_decision_not_to_remove`]).
///
/// No removal is planned for an item given without the directories above it in the cloud:
/// one of them may be removed here too, and then the removal is that one's.
fn decide_removed_here(case: &ItemCase<'_>, cloud_content: ContentChange) -> ItemDecision {
    if let Some(directory) = case.cloud_directory_not_given {
        return ItemDecision::Wait(WaitReason::ItemNotGiven(directory));
    }
    match (case.item.kind, cloud_content, case.cloud_content_origin) {
        (ItemKind::File, ContentChange::Changed | ContentChange::NotKnownWithoutHash, CloudContentOrigin::Cloud) => match show_cloud_item(case) {
            ItemDecision::Exclusion(ExclusionReason::CannotBeShown) => row_step(RowStep::ForgetSyncedVersion { item: case.versions() }),
            comes_back => comes_back,
        },
        (ItemKind::File, ContentChange::Same, _) | (ItemKind::File, _, CloudContentOrigin::OwnUpload) => {
            find_decision_not_to_remove(case).unwrap_or_else(|| cloud_step(CloudStep::SendFileRemoval { item: case.versions() }))
        }
        (ItemKind::Directory, _, _) => match case.decide_directory_removal() {
            DirectoryRemovalOutcome::WaitsForListing => ItemDecision::Wait(WaitReason::Listing),
            DirectoryRemovalOutcome::WaitsFor(kept) => ItemDecision::Wait(WaitReason::AnotherItem(kept)),
            DirectoryRemovalOutcome::IsOfFolderAlone => row_step(RowStep::ForgetSyncedVersion { item: case.versions() }),
            DirectoryRemovalOutcome::IsSent { removed_with_it } => {
                find_decision_not_to_remove(case).unwrap_or_else(|| cloud_step(CloudStep::SendDirectoryRemoval { item: case.versions(), below: removed_with_it }))
            }
            DirectoryRemovalOutcome::IsShortcutRemoval => find_decision_not_to_remove(case).unwrap_or_else(|| cloud_step(CloudStep::SendShortcutRemoval { item: case.versions() })),
        },
    }
}

/// An item of the cloud the folder does not show appears here, where the folder can show
/// it: new in the cloud, or coming back. An item the folder cannot show does not, and that
/// is said only once no listing is under way.
fn show_cloud_item(case: &ItemCase<'_>) -> ItemDecision {
    match case.folder_visibility {
        FolderVisibility::NotKnownYet => wait_for_listing(case),
        FolderVisibility::CannotBeShown if case.is_listing_under_way => ItemDecision::Wait(WaitReason::Listing),
        FolderVisibility::CannotBeShown => ItemDecision::Exclusion(ExclusionReason::CannotBeShown),
        FolderVisibility::NotInCloud => row_fault(case),
        FolderVisibility::CanBeShown => match case.local_place_availability {
            LocalPlaceAvailability::Free => folder_step(FolderStep::ShowItem { item: case.versions() }),
            LocalPlaceAvailability::DirectoryNotShown(directory) | LocalPlaceAvailability::DirectoryRemovedHere(directory) => ItemDecision::Wait(WaitReason::AnotherItem(directory)),
            LocalPlaceAvailability::NameTaken(holder) | LocalPlaceAvailability::IsTemporaryNameOf(holder) => ItemDecision::Wait(WaitReason::AnotherItem(holder)),
            LocalPlaceAvailability::NameUnusable => ItemDecision::Exclusion(ExclusionReason::CannotBeShown),
            // A temporary name is the place of an item the folder shows, and this one it
            // does not.
            LocalPlaceAvailability::NoCloudPlace | LocalPlaceAvailability::IsTemporaryName => row_fault(case),
        },
    }
}

/// Whether both sides have `item` with nothing agreed on of it, at two places: in two
/// directories, or under names that are two names also as the cloud compares them. Its
/// binding was then a guess — the check at start bound an entry to the item its mark
/// names, and the entry is a copy of that file, or a hard link to it, made while no daemon
/// ran. Nobody moved anything: the place here is no move to send, and the cloud's place is
/// none to move the entry to. Two new items that were merged are not this: the commit of
/// their merge writes what they were merged for as agreed on
/// ([`ItemStore::commit_merge_items`](crate::ItemStore::commit_merge_items)). Nor is an item
/// the cloud has under its temporary name ([`LocalPlaceAvailability::IsTemporaryName`]):
/// this folder's own request put it there, which the caller of this function asks.
///
/// The rows cannot tell a guess from a binding that was none: an entry renamed or moved
/// while no store was there — the store was rebuilt, and the check at start bound the
/// entry by its mark — reads the same. That binding is given up too: the entry is sent as
/// a new item and the cloud's is shown at its own place, two items where there was one, a
/// file's content twice. Nothing is lost. Telling the two apart needs the check to say
/// which bindings it guessed, as a fact the plan is given.
fn is_bound_by_guess(item: &Item, rule: k1drive_cloud::NameRule) -> bool {
    let place = |version: &Option<crate::model::ItemVersion>| version.as_ref().and_then(|version| version.place.as_ref()).map(|place| (place.parent_local_item_id, crate::FoldedName::of(&place.name, rule)));
    item.synced_place.is_none() && item.synced_content.is_none() && item.local.is_some() && item.cloud.is_some() && place(&item.local) != place(&item.cloud)
}

/// Is there on both sides. An item of which nothing is agreed on, at two places, gives up
/// its binding, once no listing is under way ([`is_bound_by_guess`]): the entry here is a
/// new item of the folder, and the cloud's item is shown at its own place by the plans
/// that follow; but a directory in which the folder shows what was agreed to be in it,
/// whose binding is then no guess, and an item the cloud has under its temporary name,
/// which this folder's own request put there. Otherwise: its place, then for a file its content, and last the download
/// of a pinned file whose content is not on disk. What the row says the upload rules say of
/// its name ([`Item::is_name_ignored`]) is not asked: an item the cloud has is never left
/// here, and no removal is sent because a name is ignored.
fn decide_item_on_both_sides(case: &ItemCase<'_>, here: (PlaceChange, ContentChange), in_cloud: (PlaceChange, ContentChange)) -> ItemDecision {
    if matches!(case.folder_visibility, FolderVisibility::NotKnownYet) {
        return wait_for_listing(case);
    }
    if matches!(case.folder_visibility, FolderVisibility::NotInCloud) {
        return row_fault(case);
    }
    if is_bound_by_guess(case.item, case.name_rule) && !case.holds_what_was_agreed_on_in_it && case.local_place_availability != LocalPlaceAvailability::IsTemporaryName {
        return if case.is_listing_under_way { ItemDecision::Wait(WaitReason::Listing) } else { row_step(RowStep::GiveUpBinding { item: case.versions() }) };
    }
    let place = decide_place(case, here.0, in_cloud.0, (here.1, in_cloud.1));
    if place != ItemDecision::NothingToDo || case.item.kind == ItemKind::Directory {
        return place;
    }
    let content = decide_content(case, here.1, in_cloud.1);
    if content == ItemDecision::NothingToDo && case.is_pinned && case.item.content_presence == ContentPresence::NotOnDisk {
        return folder_step(FolderStep::DownloadContent { item: case.versions() });
    }
    content
}

/// The step that sends the item's place here to the cloud. A move into a directory of
/// another drive is a fault: the cloud moves nothing across drives, and the mount refuses
/// such a rename (`docs/design/shared-folders.md` §3.5).
fn send_move(case: &ItemCase<'_>) -> ItemDecision {
    if let (LocalDirectoryBinding::Bound(directory), Some(binding)) = (&case.local_directory, &case.item.cloud_item) {
        if directory.drive_id != binding.drive_id {
            return ItemDecision::Fault(PlanFault::MoveAcrossDrives(case.item.local_item_id));
        }
    }
    let item = case.versions();
    find_decision_not_to_send(case, SentPart::Place).unwrap_or_else(|| send_into_local_directory(case, |parent, name| CloudStep::SendMove { item, parent, name }))
}

/// The cloud has the item where the folder cannot show it, and the item was not moved here:
/// it goes here as if removed, unless its content was changed here, which is then sent
/// into it where it is, the item staying here. Nothing is done while a listing is under way.
fn decide_item_that_cannot_be_shown(case: &ItemCase<'_>, here_content: ContentChange, cloud_content: ContentChange) -> ItemDecision {
    if case.is_listing_under_way {
        return ItemDecision::Wait(WaitReason::Listing);
    }
    match (case.item.kind, here_content) {
        (ItemKind::File, ContentChange::Changed | ContentChange::NotKnownWithoutHash) => decide_content(case, here_content, cloud_content),
        _ => remove_item_here(case),
    }
}

/// The table "its place", for an item both sides have.
///
/// - Same here, moved in the cloud: it is moved here; moved to where the folder cannot show
///   it, [`decide_item_that_cannot_be_shown`]; moved into a directory that was removed
///   here, its place here stands and is sent, so that it is not removed with that
///   directory; under its temporary name by this folder's own request
///   ([`LocalPlaceAvailability::IsTemporaryName`]), the folder is not moved there, and its
///   place here is sent.
/// - Moved here, same in the cloud: the move is sent.
/// - Moved on both sides to one place: agree. To different places: the cloud's stands and
///   the folder follows, where it can; where it cannot (the name is taken here, the name
///   cannot be held, the folder cannot show the item there, the cloud's directory was
///   removed here), or the cloud's is the item's temporary name, the local place stands
///   and is sent.
/// - A directory the folder cannot show, moved here: nothing of its place is sent. It is in
///   the folder only because the folder shows the user's own in it, and goes once it shows
///   nothing in it, as one that was not moved.
///
/// What was done to the content on each side is asked only where the item cannot be shown.
pub(crate) fn decide_place(case: &ItemCase<'_>, here: PlaceChange, in_cloud: PlaceChange, (here_content, cloud_content): (ContentChange, ContentChange)) -> ItemDecision {
    let can_be_shown = matches!(case.folder_visibility, FolderVisibility::CanBeShown);
    let item = case.item;
    match (here, in_cloud) {
        (PlaceChange::Same, _) if !can_be_shown => decide_item_that_cannot_be_shown(case, here_content, cloud_content),
        (PlaceChange::Same, PlaceChange::Same) => ItemDecision::NothingToDo,
        (PlaceChange::Same, PlaceChange::Moved) => match case.local_place_availability {
            LocalPlaceAvailability::Free => folder_step(FolderStep::MoveItem { item: case.versions() }),
            LocalPlaceAvailability::DirectoryNotShown(directory) => ItemDecision::Wait(WaitReason::AnotherItem(directory)),
            // The row is not unsent here (the place here is the one agreed on): a failed try of this move has no stamp for the store to keep it under, and is the caller's to keep and to tell (`SyncPlanInput::next_tries`, under `TriedStep::TowardsCloud`).
            LocalPlaceAvailability::DirectoryRemovedHere(_) | LocalPlaceAvailability::IsTemporaryName => send_move(case),
            LocalPlaceAvailability::NameTaken(holder) => ItemDecision::Wait(WaitReason::AnotherItem(holder)),
            LocalPlaceAvailability::NameUnusable => decide_item_that_cannot_be_shown(case, here_content, cloud_content),
            // Another item's temporary name is the place of a row the folder does not show.
            LocalPlaceAvailability::NoCloudPlace | LocalPlaceAvailability::IsTemporaryNameOf(_) => row_fault(case),
        },
        (PlaceChange::Moved, PlaceChange::Same) if !can_be_shown && item.kind == ItemKind::Directory => decide_item_that_cannot_be_shown(case, here_content, cloud_content),
        (PlaceChange::Moved, PlaceChange::Same) => send_move(case),
        (PlaceChange::Moved, PlaceChange::Moved) => {
            let is_one_place = item.local.as_ref().map(|local| &local.place) == item.cloud.as_ref().map(|cloud| &cloud.place);
            match case.local_place_availability {
                _ if is_one_place => row_step(RowStep::AgreeOnPlace { item: case.versions() }),
                _ if !can_be_shown && case.is_listing_under_way => ItemDecision::Wait(WaitReason::Listing),
                _ if !can_be_shown && item.kind == ItemKind::Directory => remove_item_here(case),
                _ if !can_be_shown => send_move(case),
                LocalPlaceAvailability::Free => folder_step(FolderStep::MoveItem { item: case.versions() }),
                LocalPlaceAvailability::DirectoryNotShown(directory) => ItemDecision::Wait(WaitReason::AnotherItem(directory)),
                LocalPlaceAvailability::NameTaken(_) | LocalPlaceAvailability::NameUnusable | LocalPlaceAvailability::DirectoryRemovedHere(_) | LocalPlaceAvailability::IsTemporaryName => send_move(case),
                LocalPlaceAvailability::NoCloudPlace | LocalPlaceAvailability::IsTemporaryNameOf(_) => row_fault(case),
            }
        }
    }
}

/// How the content here stands that is the one agreed on while the cloud has what an upload
/// of this folder left: what the row can be made unsent by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AgreedContentHere {
    /// Nothing of it is on disk (its space was freed up): there is nothing to hash.
    NotOnDisk,
    /// The copy of what the cloud had, with its content tag: hashed here, it is a content of this
    /// folder's own, which is not the one agreed on any more.
    CleanCopy,
    /// A content of this folder's own already, with no content tag: hashing it changes nothing.
    HashedHere,
}

/// [`AgreedContentHere`] of `item`, a file whose local content is the one agreed on.
fn find_agreed_content_here(item: &Item) -> AgreedContentHere {
    match item.local.as_ref().and_then(|local| local.content.as_ref()) {
        _ if item.content_presence == ContentPresence::NotOnDisk => AgreedContentHere::NotOnDisk,
        Some(crate::model::ContentVersion::Hashed { content_tag: Some(_), .. }) => AgreedContentHere::CleanCopy,
        Some(crate::model::ContentVersion::Hashed { content_tag: None, .. } | crate::model::ContentVersion::ChangedHere { .. }) | None => AgreedContentHere::HashedHere,
    }
}

/// The table "its content", for a file both sides have.
///
/// - Same on both sides: nothing, unless the content versions are not one yet though the
///   bytes are (a hash computed here, a content tag the cloud changed): agree. A time alone makes
///   no two versions: where the local content is the one agreed on and the cloud's is that
///   one but for its time, nothing is to do. The time here stays local — it was set on a
///   clean copy here, or the cloud changed its own, which the rows cannot tell apart —
///   and the folder goes on showing the time the row has.
/// - Same here, changed in the cloud: the file takes the cloud's content, and the copy on
///   disk goes.
/// - Changed here, same in the cloud: the content is sent.
/// - Changed on both sides: the same hash, agree; another, both are kept, the local one
///   giving up the binding; not known without a hash, the local content is hashed.
/// - Not the one agreed on in the cloud, and what an upload of this folder left there
///   ([`CloudContentOrigin::OwnUpload`]): no change of the cloud's. The local content
///   stands and is sent, whatever was done to it here; the file does not take the cloud's,
///   and nothing is kept beside it. Where the content here is the one agreed on (the user
///   put it back after the upload) the row is not unsent, and a sending needs an unsent
///   row: the store keeps what a sending remembers — its failed tries, its upload session
///   — under the stamp of the unsent change. So the content is hashed first
///   (`HashLocalContent`): written as a content of this folder's own, with no content tag, it is
///   not the one agreed on any more, the row is unsent, and the plan made after it sends
///   it ([`AgreedContentHere`]).
pub(crate) fn decide_content(case: &ItemCase<'_>, here: ContentChange, in_cloud: ContentChange) -> ItemDecision {
    let item = case.item;
    let local = item.local.as_ref().and_then(|local| local.content.as_ref());
    let cloud = item.cloud.as_ref().and_then(|cloud| cloud.content.as_ref());
    match (here, in_cloud, case.cloud_content_origin) {
        (ContentChange::Same, ContentChange::Same, _) if local == item.synced_content.as_ref() && is_same_content_but_for_time(cloud, item.synced_content.as_ref()) => ItemDecision::NothingToDo,
        (ContentChange::Same, ContentChange::Same, _) => row_step(RowStep::AgreeOnContent { item: case.versions() }),
        (ContentChange::Same, ContentChange::Changed | ContentChange::NotKnownWithoutHash, CloudContentOrigin::Cloud) => folder_step(FolderStep::TakeCloudContent { item: case.versions() }),
        // What an upload of this folder left in the cloud, and the content here is the one agreed on (the user put it back after the upload): the row is not unsent, so nothing of a sending can be kept for it.
        (ContentChange::Same, ContentChange::Changed | ContentChange::NotKnownWithoutHash, CloudContentOrigin::OwnUpload) if item.unsent_since.is_none() => match find_agreed_content_here(item) {
            AgreedContentHere::CleanCopy => row_step(RowStep::HashLocalContent { item: case.versions() }),
            AgreedContentHere::NotOnDisk | AgreedContentHere::HashedHere => find_decision_not_to_send(case, SentPart::Content).unwrap_or_else(|| cloud_step(CloudStep::SendContent { item: case.versions() })),
        },
        (ContentChange::Changed | ContentChange::NotKnownWithoutHash, ContentChange::Same, _) | (_, ContentChange::Changed | ContentChange::NotKnownWithoutHash, CloudContentOrigin::OwnUpload) => {
            find_decision_not_to_send(case, SentPart::Content).unwrap_or_else(|| cloud_step(CloudStep::SendContent { item: case.versions() }))
        }
        (ContentChange::Changed | ContentChange::NotKnownWithoutHash, ContentChange::Changed | ContentChange::NotKnownWithoutHash, CloudContentOrigin::Cloud) => match compare_local_content(local, cloud) {
            ContentChange::Same => row_step(RowStep::AgreeOnContent { item: case.versions() }),
            ContentChange::Changed => row_step(RowStep::GiveUpBinding { item: case.versions() }),
            ContentChange::NotKnownWithoutHash => row_step(RowStep::HashLocalContent { item: case.versions() }),
        },
    }
}
