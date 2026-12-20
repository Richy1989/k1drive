//! What a sync plan is made from: the rows read from the store by its bounded readers,
//! closed as [`SyncPlanInput`] says by the plan's own rules, told what the store and the
//! caller say of them, planned, and widened by every item the plan answers it was not
//! given (`docs/design/sync.md` §6.1). The daemon's plan task and the convergence test plan
//! through it alike.
//!
//! **State owned:** one reading's `GivenItems`, made and dropped inside one call. All of it
//! runs over the [`ItemReader`] the caller gives, inside ONE read transaction of the store
//! (`TreeStore::read_items`): the rows, the step memory and the listing's state a plan is
//! made from are of one moment. It reads nothing but the store, and awaits nothing.
//!
//! **Answers for:** the closing of the set and the gathering of [`SyncPlanInput`]: the
//! window of what differs ([`read_differing_items`]), the rows given with each
//! ([`close_given_items`]), what the store says of them, among it what the steps remember
//! (`next_tries`, `sending_refusals`), the widening while the plan asks for more, and while
//! the window holds no step ([`decide_window`]). What only the caller knows it is told as
//! values: of the folder ([`CallerFacts`]) and of each row given ([`ItemFacts`]).
//!
//! **Tested without the rest**, over a store in memory:
// test: each_case_of_a_reading_is_enough_or_reads_more
// test: unsent_items_that_wait_for_the_user_do_not_hold_the_window_while_another_step_is_planned
// test: the_pinned_to_download_are_read_while_the_reader_is_asked_and_not_otherwise
// test: a_file_whose_size_is_lost_with_its_content_unchanged_stays_as_it_is_and_with_another_goes
// test: the_holders_of_every_conflict_copy_name_the_plan_tries_until_a_free_one_are_given
// test: the_holders_of_every_temporary_name_the_plan_tries_until_a_free_one_are_given
// test: a_shared_folder_whose_first_listing_has_not_ended_is_held_by_it_unless_it_cannot_be_read
// test: the_removals_the_person_confirmed_are_given_to_the_plan
// test: a_shortcut_a_full_listing_does_not_name_goes_with_what_was_in_it
// test: what_a_listing_of_a_shared_folder_wrote_in_part_waits_for_it
// test: what_a_listing_wrote_in_part_goes_with_its_shortcut_and_no_full_listing
// test: a_refused_cursor_leaves_no_row_that_no_listing_names
// test: a_folder_moved_to_another_shared_folder_is_moved_here_once_that_is_listed
// test: a_folder_moved_out_of_the_outer_one_whose_shortcut_goes_before_that_is_listed_is_shown_there_for_a_while
// test: what_is_sent_into_a_shared_folder_waits_for_its_first_listing_alone
// test: what_a_listing_wrote_in_part_goes_at_the_end_of_the_one_begun_anew
// test: a_removal_of_what_a_listing_wrote_in_part_is_not_sent

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;

use k1drive_reason::Reason;

use crate::cloud_file_system::CloudFileSystemId;
use crate::item_store::{is_differing, ItemReader, ListingKind, PinnedFilesToDownload};
use crate::model::{FolderVisibility, Item, ItemKind, ItemPlace, LocalItemId};
use crate::sync_plan::{is_directory_removed_here, list_conflict_copy_names, list_temporary_names, make_sync_plan, NextTry, SharedFolderHold, SyncPlan, SyncPlanInput, TriedStep, WaitReason};
use crate::{ItemMemory, TreeError};

/// What only the caller of a plan knows of the folder as a whole, as values, for one plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallerFacts {
    /// Every item a step of the caller runs for. The plan's `items_with_running_step` are
    /// these AND the items of the request records that stand
    /// (`ItemReader::list_request_records`, read by the reading): a request to the cloud whose
    /// answer was lost, or that a stop or a kill of the daemon left between its request and
    /// its commit, is on record until what became of it was read from the cloud.
    pub items_with_running_step: BTreeSet<LocalItemId>,
    /// The rows of the directories of the cloud the caller's running steps send into: where a
    /// new directory is made, a new file sent, an item moved. The plan's
    /// `destinations_of_running_steps` are these AND the rows of the directories the
    /// request records that stand send into (`RecordedRequest::destination`).
    pub destinations_of_running_steps: BTreeSet<LocalItemId>,
    pub is_cloud_full: bool,
    /// Unix seconds: the plan's `now`.
    pub now: i64,
    /// This computer's name, as a conflict copy's name holds it.
    pub computer_name: String,
    /// The items the check at start left: the plan's `items_left_by_start_up_check`, those
    /// of them that are given.
    pub items_left_by_start_up_check: BTreeSet<LocalItemId>,
    /// The next tries the caller keeps itself, each under the kind of the step it is of: of
    /// a step towards the folder, of the rows, or towards the cloud where the store keeps
    /// none ([`describe_next_tries`]).
    pub next_tries: BTreeMap<(LocalItemId, TriedStep), NextTry>,
    /// How many unsent items, and how many of each other kind of item that differs, are
    /// read at first.
    pub items_read_at_once: usize,
    /// Whether the reading asks the reader of pinned files, which scans all below the
    /// pinned directories: a pinned file may be missing its content. When not, no pinned
    /// file is given for its download alone.
    pub is_pinned_files_reader_asked: bool,
    /// What holds back what is sent into each shared folder, as the caller knows the folder's
    /// rights and troubles. The plan's `shared_folder_holds` are these; and for a folder with none
    /// of them but `ReadOnly` whose first listing has not ended, as the store says it
    /// (`ItemReader::list_shared_folders_not_listed`), `FirstListingNotEnded`.
    pub shared_folder_holds: BTreeMap<CloudFileSystemId, SharedFolderHold>,
}

/// What only the caller of a plan knows of one row it is given: asked once of each row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemFacts {
    /// Why the cloud cannot hold the item's name here, when it cannot: the plan's
    /// `name_refusals`.
    pub name_refusal: Option<Reason>,
    /// When the quiet time of the item's content ends, Unix seconds, while it lasts: the
    /// plan's `quiet_until`.
    pub quiet_until: Option<i64>,
    /// A program holds the item open for writing: the plan's `items_open_for_writing`.
    pub is_open_for_writing: bool,
}

/// What a reading answers of the pinned files that are only to be downloaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinnedFilesReading {
    /// The reader was not asked (`CallerFacts::is_pinned_files_reader_asked`).
    NotAsked,
    /// Asked, and no pinned file is missing its content.
    NoneMissing,
    /// Asked, and some are: a window of them was given to the plan, and this is all of
    /// them (`ItemReader::find_all_pinned_files_to_download`, of the same reading).
    SomeMissing(PinnedFilesToDownload),
}

impl PinnedFilesReading {
    /// What is left to download of the pinned files as this reading knows it: nothing is
    /// known anew when the reader was not asked.
    pub fn find_files_to_download(&self) -> Option<PinnedFilesToDownload> {
        match self {
            PinnedFilesReading::NotAsked => None,
            PinnedFilesReading::NoneMissing => Some(PinnedFilesToDownload::default()),
            PinnedFilesReading::SomeMissing(files) => Some(files.clone()),
        }
    }
}

/// One reading's plan, with what it was made from and what the caller needs beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncPlanReading {
    pub input: SyncPlanInput,
    pub plan: SyncPlan,
    /// What the steps remember of each item given, as its row still says it, read in this
    /// reading.
    pub memories: BTreeMap<LocalItemId, ItemMemory>,
    /// What the reading answered of the pinned files.
    pub pinned_files_reading: PinnedFilesReading,
}

/// A plan of rows given with all [`SyncPlanInput`] says is given with them, and what it was
/// made from ([`plan_rows`]).
pub(crate) struct PlannedRows {
    pub(crate) input: SyncPlanInput,
    pub(crate) plan: SyncPlan,
    pub(crate) memories: BTreeMap<LocalItemId, ItemMemory>,
}

/// The rows a plan is given, by id, with those of them whose relatives are still to be
/// given, those the plan was not told of yet, and what the steps remember of each that
/// was asked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct GivenItems {
    rows: BTreeMap<LocalItemId, Item>,
    /// The rows given whose relatives were not given yet ([`close_given_items`]).
    unclosed: Vec<LocalItemId>,
    /// The rows given that the plan's input does not say yet ([`describe_given_items`]).
    undescribed: Vec<LocalItemId>,
    /// What the steps remember of a row, read once in this reading.
    memories: BTreeMap<LocalItemId, ItemMemory>,
    /// The directories whose items below were given whole, with how many: the plan's
    /// `cloud_item_count_below` and `shown_item_count_in`.
    cloud_item_count_below: BTreeMap<LocalItemId, u64>,
    shown_item_count_in: BTreeMap<LocalItemId, u64>,
}

/// The places `item` is at: the local one, the cloud's and the one agreed on.
fn list_places(item: &Item) -> impl Iterator<Item = &ItemPlace> {
    item.local.iter().filter_map(|local| local.place.as_ref()).chain(item.cloud.iter().filter_map(|cloud| cloud.place.as_ref())).chain(item.synced_place.iter())
}

impl GivenItems {
    /// Gives `rows`, each once.
    fn give(&mut self, rows: impl IntoIterator<Item = Item>) {
        for row in rows {
            if let std::collections::btree_map::Entry::Vacant(entry) = self.rows.entry(row.local_item_id) {
                self.unclosed.push(row.local_item_id);
                self.undescribed.push(row.local_item_id);
                entry.insert(row);
            }
        }
    }

    /// What the steps remember of `item`, read from the store the first time it is asked.
    fn find_memory(&mut self, items: &ItemReader<'_>, item: LocalItemId) -> Result<&ItemMemory, TreeError> {
        if let std::collections::btree_map::Entry::Vacant(entry) = self.memories.entry(item) {
            entry.insert(items.find_item_memory(item)?);
        }
        Ok(&self.memories[&item])
    }

    /// Gives all the cloud has in `directory` and below it, with its count.
    fn give_cloud_items_below(&mut self, items: &ItemReader<'_>, directory: LocalItemId) -> Result<(), TreeError> {
        let below = items.list_below_in_cloud(directory)?;
        self.cloud_item_count_below.insert(directory, below.len() as u64);
        self.give(below);
        Ok(())
    }

    /// Gives what the folder shows in `directory`, with its count.
    fn give_shown_items_in(&mut self, items: &ItemReader<'_>, directory: LocalItemId) -> Result<(), TreeError> {
        let shown = items.list_children(directory)?;
        self.shown_item_count_in.insert(directory, shown.len() as u64);
        self.give(shown);
        Ok(())
    }

    /// Gives what has each name of `tried` in `directory` on either side, as the cloud
    /// compares names, in their order, up to the first name neither side has there: the
    /// names a plan tries for one item in a directory, until the one it takes.
    fn give_holders_until_free(&mut self, items: &ItemReader<'_>, directory: LocalItemId, tried: impl Iterator<Item = OsString>) -> Result<(), TreeError> {
        for name in tried {
            let folded = items.fold(&name)?;
            let shown = items.list_children_with_folded_name(directory, &folded)?;
            let in_cloud = items.list_children_in_cloud_with_folded_name(directory, &folded)?;
            if shown.is_empty() && in_cloud.is_empty() {
                break;
            }
            self.give(shown);
            self.give(in_cloud);
        }
        Ok(())
    }
}

/// Where the wait of `item` ends, as `waits` say it: the item that waits for no other item
/// of them, with its own wait, when the chain of waits for another item ends at one; none
/// for an item that does not wait, and for a chain that ends at an item with no wait.
pub fn find_wait_end<'a>(waits: &BTreeMap<LocalItemId, &'a WaitReason>, item: LocalItemId) -> Option<(LocalItemId, &'a WaitReason)> {
    let mut at = item;
    for _ in 0..=waits.len() {
        match waits.get(&at)? {
            WaitReason::AnotherItem(another) => at = *another,
            reason => return Some((at, reason)),
        }
    }
    None
}

/// How many rows a plan's reading reads at most: of the unsent items, and of each other
/// kind of item that differs ([`read_differing_items`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReadWindow {
    pub(crate) unsent: usize,
    pub(crate) of_each_other_kind: usize,
}

/// What a reading of a [`ReadWindow`] brought, and what the plan made of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowReading {
    /// How many unsent items were read, and whether those are all there are.
    pub(crate) unsent_read: usize,
    pub(crate) is_unsent_read_whole: bool,
    /// How many of the unsent items read wait for the user, or were left by the check at
    /// start, themselves or by the item their wait ends at: none of them can have a step
    /// until the user did something ([`count_unsent_waiting_for_user`]).
    pub(crate) unsent_waiting_for_user: usize,
    /// Whether every kind was read whole.
    pub(crate) is_all_read: bool,
    /// Whether the plan has a step at all.
    pub(crate) has_step: bool,
}

/// Whether a plan's reading is enough.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowDecision {
    /// The plan stands.
    Enough,
    /// More is read, and the plan made again.
    ReadMore(ReadWindow),
}

/// Whether what `window` read is enough, `items_read_at_once` being what a plan reads at
/// first. Everything read: enough. No step at all while more is there: twice as many of
/// every kind. And the unsent items that wait for the user must not hold the window: the
/// unsent are read oldest first, so a window full of items that cannot be sent would keep
/// every newer one from ever being planned while any other step (a download, a change of
/// the cloud's) is. While more unsent items are there and fewer than `items_read_at_once`
/// of those read can have a step, twice as many unsent are read: the window moves on past
/// those that wait for the user. Ends: each case that reads more is one of more being
/// there. Pure.
pub(crate) fn decide_window(items_read_at_once: usize, window: ReadWindow, reading: WindowReading) -> WindowDecision {
    if reading.is_all_read {
        return WindowDecision::Enough;
    }
    if !reading.has_step {
        return WindowDecision::ReadMore(ReadWindow { unsent: window.unsent.saturating_mul(2), of_each_other_kind: window.of_each_other_kind.saturating_mul(2) });
    }
    let unsent_that_can_have_a_step = reading.unsent_read.saturating_sub(reading.unsent_waiting_for_user);
    if !reading.is_unsent_read_whole && unsent_that_can_have_a_step < items_read_at_once {
        return WindowDecision::ReadMore(ReadWindow { unsent: window.unsent.saturating_mul(2), ..window });
    }
    WindowDecision::Enough
}

/// How many of `unsent`, the unsent items a reading read, `plan` answers cannot have a step
/// until the user did something: a wait for the user, or for a check at start that
/// decides, their own or that of the item their wait ends at. Pure.
pub(crate) fn count_unsent_waiting_for_user(unsent: &[LocalItemId], plan: &SyncPlan) -> usize {
    let waits: BTreeMap<LocalItemId, &WaitReason> = plan.waits.iter().map(|wait| (wait.item, &wait.reason)).collect();
    unsent.iter().filter(|item| matches!(find_wait_end(&waits, **item), Some((_, WaitReason::User(_) | WaitReason::StartUpCheck)))).count()
}

/// The next plan: reads `items_read_at_once` of each kind of item that differs
/// ([`read_differing_items`]) and plans them with all that is given with them
/// ([`plan_rows`]). Then [`decide_window`] says whether what was read is enough: while no
/// step can run and more is there, twice as many of every kind are read — since the plan
/// is told what is refused and what waits for its next try, a window whose every item
/// waits has no step, and is widened —; and while the unsent items that wait for the user
/// leave fewer than a window of those that can have a step, twice as many unsent: the
/// oldest unsent items being blocked starves nothing, whatever other step is planned.
///
/// `describe_item` says what only the caller knows of each row given ([`ItemFacts`]).
/// Called inside ONE read closure of the store (`TreeStore::read_items`): it must not
/// await and reads nothing but the store. Bounded: the doubling ends when everything that
/// differs was read.
pub fn plan_next_steps(items: &ItemReader<'_>, facts: &CallerFacts, describe_item: &dyn Fn(&Item) -> ItemFacts) -> Result<SyncPlanReading, TreeError> {
    let items_read_at_once = facts.items_read_at_once.max(1);
    let mut window = ReadWindow { unsent: items_read_at_once, of_each_other_kind: items_read_at_once };
    loop {
        let read = read_differing_items(items, window, facts.is_pinned_files_reader_asked)?;
        let PlannedRows { input, plan, memories } = plan_rows(items, facts, describe_item, read.rows)?;
        let reading = WindowReading {
            unsent_read: read.unsent.len(),
            is_unsent_read_whole: read.is_unsent_read_whole,
            unsent_waiting_for_user: count_unsent_waiting_for_user(&read.unsent, &plan),
            is_all_read: read.is_all_read,
            has_step: !plan.steps.is_empty(),
        };
        match decide_window(items_read_at_once, window, reading) {
            WindowDecision::ReadMore(wider) => window = wider,
            WindowDecision::Enough => return Ok(SyncPlanReading { input, plan, memories, pinned_files_reading: read.pinned_files_reading }),
        }
    }
}

/// The plan of `rows`: gives each with its relatives ([`close_given_items`]), describes
/// the folder ([`describe_folder`]) and them ([`describe_given_items`]), makes the plan
/// (`make_sync_plan`); then, for what the plan answers it was not given, gives it and makes
/// the plan again: for `WaitReason::ItemNotGiven(item)` the row; for
/// `ItemsInDirectoryNotGiven(directory)` ([`give_items_in_directory`]) all the cloud has
/// below a directory removed here, or what the folder shows in one it shows, with its
/// count. No more askings than rows and directories: each gives what was not given.
pub(crate) fn plan_rows(items: &ItemReader<'_>, facts: &CallerFacts, describe_item: &dyn Fn(&Item) -> ItemFacts, rows: Vec<Item>) -> Result<PlannedRows, TreeError> {
    let mut given = GivenItems::default();
    given.give(rows);
    let mut input = describe_folder(items, facts)?;
    let mut directories_given = BTreeSet::new();
    loop {
        close_given_items(items, &mut given, &facts.computer_name)?;
        describe_given_items(items, facts, describe_item, &mut given, &mut input)?;
        let plan = make_sync_plan(&input);
        let mut is_more_given = false;
        for wait in &plan.waits {
            match wait.reason {
                WaitReason::ItemNotGiven(item) if !given.rows.contains_key(&item) => match items.find_item(item)? {
                    Some(row) => {
                        given.give([row]);
                        is_more_given = true;
                    }
                    // The wait has no end by this plan; a later one finds the rows as they are then.
                    None => tracing::warn!("the sync plan waits for item {item} for item {}, and it has no row", wait.item),
                },
                WaitReason::ItemsInDirectoryNotGiven(directory) if directories_given.insert(directory) => {
                    give_items_in_directory(items, &mut given, directory)?;
                    is_more_given = true;
                }
                _ => {}
            }
        }
        if !is_more_given {
            return Ok(PlannedRows { input, plan, memories: given.memories });
        }
    }
}

/// The rows one reading of a [`ReadWindow`] brought.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DifferingItemsRead {
    /// Every row read, of every kind.
    rows: Vec<Item>,
    /// The unsent items among them, in the order read: the oldest first.
    unsent: Vec<LocalItemId>,
    is_unsent_read_whole: bool,
    /// Whether every kind was read whole.
    is_all_read: bool,
    pinned_files_reading: PinnedFilesReading,
}

/// The first `window.unsent` of what is unsent (`list_unsent`, the oldest first), and the
/// first `window.of_each_other_kind` of each of: what the cloud changed
/// (`list_changed_in_cloud`), the shown items that cannot be shown any more
/// (`list_shown_items_that_cannot_be_shown`, by its index), and — when
/// `is_pinned_files_reader_asked` — the pinned files that are only to be downloaded
/// (`list_pinned_files_to_download`, which scans all below the pinned directories: asked
/// with every plan while a pinned file may be missing its content, as a plan that left
/// them out would drop the downloads the last one planned, and not at all once a reading
/// found none; when some are missing, all of them are counted beside the window read:
/// one more scan of the same rows, for what the status says is left to download); and
/// whether each was read whole.
fn read_differing_items(items: &ItemReader<'_>, window: ReadWindow, is_pinned_files_reader_asked: bool) -> Result<DifferingItemsRead, TreeError> {
    let read_at_once = window.of_each_other_kind;
    let unsent = items.list_unsent(None, window.unsent)?;
    let changed = items.list_changed_in_cloud(None, read_at_once)?;
    let cannot_be_shown = items.list_shown_items_that_cannot_be_shown(None, read_at_once)?;
    let pinned = if is_pinned_files_reader_asked { items.list_pinned_files_to_download(None, read_at_once)? } else { Vec::new() };
    let pinned_files_reading = match (is_pinned_files_reader_asked, pinned.is_empty()) {
        (false, _) => PinnedFilesReading::NotAsked,
        (true, true) => PinnedFilesReading::NoneMissing,
        (true, false) => PinnedFilesReading::SomeMissing(items.find_all_pinned_files_to_download()?),
    };
    let is_unsent_read_whole = unsent.len() < window.unsent;
    let is_all_read = is_unsent_read_whole && [changed.len(), cannot_be_shown.len(), pinned.len()].iter().all(|read| *read < read_at_once);
    let unsent_ids = unsent.iter().map(|item| item.local_item_id).collect();
    Ok(DifferingItemsRead { rows: unsent.into_iter().chain(changed).chain(cannot_be_shown).chain(pinned).collect(), unsent: unsent_ids, is_unsent_read_whole, is_all_read, pinned_files_reading })
}

/// Gives, with every row of `given` that was not closed yet, what `SyncPlanInput` says
/// is given with it, until nothing is added: the directories above it on every side; for
/// one that differs ([`is_differing`]), the items that have its name, its temporary name
/// it keeps, a temporary name it could take (`list_temporary_names`) or a conflict copy's
/// name it could take (`list_conflict_copy_names`) — each list from its first name until
/// one is free on both sides — in each directory it is in on any side; for a directory
/// removed here (`is_directory_removed_here`) all the cloud has in it; for a directory the
/// folder shows, what the folder shows and the cloud has in it; and for a shown directory
/// that cannot be shown, what the folder shows in it — each of the last three with its
/// count. A directory given for another's sake gets no count here: the plan asks for it
/// when it needs it ([`give_items_in_directory`]). A directory the cloud has that the
/// folder does not show yet is given with nothing below it.
fn close_given_items(items: &ItemReader<'_>, given: &mut GivenItems, computer_name: &str) -> Result<(), TreeError> {
    while let Some(item) = given.unclosed.pop() {
        let Some(row) = given.rows.get(&item).cloned() else { continue };
        for place in list_places(&row) {
            given.give(items.find_item(place.parent_local_item_id)?);
        }
        let is_shown_directory = row.kind == ItemKind::Directory && row.local.is_some();
        // A directory the folder shows that the cloud has where the folder cannot show it
        // may agree on everything: what the folder shows in it.
        if is_shown_directory && row.cloud.is_some() && items.find_folder_visibility(item)? == FolderVisibility::CannotBeShown {
            given.give_shown_items_in(items, item)?;
        }
        if !is_differing(&row) {
            continue;
        }
        let directories: BTreeSet<LocalItemId> = list_places(&row).map(|place| place.parent_local_item_id).collect();
        let own_names: BTreeSet<OsString> = list_places(&row).map(|place| place.name.clone()).collect();
        let kept_temporary_name = given.find_memory(items, item)?.temporary_name.as_ref().map(|temporary_name| temporary_name.name.clone());
        for directory in directories {
            for name in own_names.iter().chain(kept_temporary_name.as_ref()) {
                let folded = items.fold(name)?;
                given.give(items.list_children_with_folded_name(directory, &folded)?);
                given.give(items.list_children_in_cloud_with_folded_name(directory, &folded)?);
            }
            given.give_holders_until_free(items, directory, list_temporary_names(&row))?;
            for name in &own_names {
                given.give_holders_until_free(items, directory, list_conflict_copy_names(name, row.cloud_web_link_extension.as_deref(), computer_name))?;
            }
        }
        if is_directory_removed_here(&row) {
            given.give_cloud_items_below(items, item)?;
        } else if is_shown_directory {
            given.give_shown_items_in(items, item)?;
            given.give(items.list_children_in_cloud(item)?);
        }
    }
    Ok(())
}

/// The plan answered `WaitReason::ItemsInDirectoryNotGiven(directory)`: gives
/// `list_below_in_cloud(directory)` with its length in `cloud_item_count_below`
/// when the directory was removed here, or `list_children(directory)` with its length in
/// `shown_item_count_in` when the folder shows it and the cloud lacks it or cannot show
/// it.
fn give_items_in_directory(items: &ItemReader<'_>, given: &mut GivenItems, directory: LocalItemId) -> Result<(), TreeError> {
    let row = match given.rows.get(&directory) {
        Some(row) => Some(row.clone()),
        None => items.find_item(directory)?,
    };
    let Some(row) = row else { return Ok(()) };
    if row.local.is_none() {
        given.give_cloud_items_below(items, directory)?;
    } else {
        given.give_shown_items_in(items, directory)?;
    }
    given.give([row]);
    Ok(())
}

/// What the plan is told of the folder as a whole, with no row yet. What the store says —
/// whether a listing is under way, the requests on record — and what `facts` say: running,
/// the destinations of the running steps, the cloud full, the time, the computer's name.
fn describe_folder(items: &ItemReader<'_>, facts: &CallerFacts) -> Result<SyncPlanInput, TreeError> {
    // A request on record is not settled either, whether its step runs or not: its item is busy, and the directory it sends into is a destination.
    let mut items_with_running_step = facts.items_with_running_step.clone();
    let mut destinations_of_running_steps = facts.destinations_of_running_steps.clone();
    for record in items.list_request_records(usize::MAX)? {
        items_with_running_step.insert(record.item);
        if let Some(destination) = record.request.destination() {
            destinations_of_running_steps.extend(items.find_bound_item(destination)?.map(|row| row.local_item_id));
        }
    }
    let listings_under_way = items.list_listings_under_way()?;
    Ok(SyncPlanInput {
        items: Vec::new(),
        folder_visibility: BTreeMap::new(),
        ignored_items: BTreeSet::new(),
        name_refusals: BTreeMap::new(),
        items_open_for_writing: BTreeSet::new(),
        quiet_until: BTreeMap::new(),
        items_with_running_step,
        destinations_of_running_steps,
        pinned_items: BTreeSet::new(),
        cloud_file_systems: items.read_cloud_file_systems()?,
        listings_under_way: listings_under_way.iter().map(|listing| listing.file_system).collect(),
        full_listings_to_end: listings_under_way.iter().filter(|listing| listing.kind == ListingKind::Full).map(|listing| listing.file_system).chain(items.list_full_listings_requested()?).collect(),
        name_rule: items.name_rule()?,
        is_cloud_full: facts.is_cloud_full,
        computer_name: facts.computer_name.clone(),
        places_taken_in_cloud: BTreeMap::new(),
        items_left_by_uploads: BTreeMap::new(),
        temporary_names: BTreeMap::new(),
        own_upload_contents: BTreeMap::new(),
        now: facts.now,
        next_tries: BTreeMap::new(),
        sending_refusals: BTreeMap::new(),
        items_left_by_start_up_check: BTreeSet::new(),
        cloud_item_count_below: BTreeMap::new(),
        shown_item_count_in: BTreeMap::new(),
        shared_folder_holds: describe_shared_folder_holds(items, facts)?,
        confirmed_removals: BTreeSet::new(),
    })
}

/// The holds of the shared folders, the first that holds of each: that the folder cannot be read,
/// as the caller says; that its first listing has not ended; that it is shared to view only.
fn describe_shared_folder_holds(items: &ItemReader<'_>, facts: &CallerFacts) -> Result<BTreeMap<CloudFileSystemId, SharedFolderHold>, TreeError> {
    let mut holds = facts.shared_folder_holds.clone();
    for shared_folder in items.list_shared_folders_not_listed()? {
        if holds.get(&shared_folder).is_none_or(|hold| hold.lets_it_be_listed()) {
            holds.insert(shared_folder, SharedFolderHold::FirstListingNotEnded);
        }
    }
    Ok(holds)
}

/// Tells `input` the rows of `given` it does not say yet, each once however often the
/// plan is made again: what the store says of the row (whether the folder can show it,
/// whether it is left here, whether a pin holds for it); what the step memory says of it —
/// the names the cloud answered are taken in it (`list_taken_names` of each directory
/// given), and its memory, kept in `given`, with the temporary name it keeps
/// (`SyncPlanInput::temporary_names`), and whether it is an item an upload left with other
/// content (`ItemReader::find_mismatched_item` of its binding:
/// `SyncPlanInput::items_left_by_uploads`), and whether its content in the cloud is what an
/// upload of this folder left (`ItemReader::find_own_upload_content`:
/// `SyncPlanInput::own_upload_contents`); what `describe_item` says of it (a name the cloud
/// cannot hold, its quiet time, open for writing); and whether the check at start left it.
/// Then, of everything given so far: the rows by their id, the counts of the directories
/// given whole, the next tries ([`describe_next_tries`]), the refusals
/// ([`describe_sending_refusals`]) and the removals the person confirmed.
fn describe_given_items(items: &ItemReader<'_>, facts: &CallerFacts, describe_item: &dyn Fn(&Item) -> ItemFacts, given: &mut GivenItems, input: &mut SyncPlanInput) -> Result<(), TreeError> {
    for item in std::mem::take(&mut given.undescribed) {
        let Some(row) = given.rows.get(&item).cloned() else { continue };
        if let Some(temporary_name) = given.find_memory(items, item)?.temporary_name.clone() {
            input.temporary_names.insert(item, temporary_name);
        }
        // An item of the cloud an upload of this folder left with other content, which a listing brought.
        if let Some(upload) = row.cloud_item.as_ref().map(|cloud_item| items.find_mismatched_item(cloud_item)).transpose()?.flatten() {
            input.items_left_by_uploads.insert(item, upload.file);
        }
        if let Some(upload) = items.find_own_upload_content(item)? {
            input.own_upload_contents.insert(item, upload);
        }
        if row.cloud.is_some() {
            input.folder_visibility.insert(item, items.find_folder_visibility(item)?);
        }
        if items.is_ignored(item)? {
            input.ignored_items.insert(item);
        }
        let ItemFacts { name_refusal, quiet_until, is_open_for_writing } = describe_item(&row);
        if let Some(reason) = name_refusal {
            input.name_refusals.insert(item, reason);
        }
        if is_open_for_writing {
            input.items_open_for_writing.insert(item);
        }
        if let Some(until) = quiet_until {
            input.quiet_until.insert(item, until);
        }
        if row.kind == ItemKind::File && items.is_pinned(item)? {
            input.pinned_items.insert(item);
        }
        if row.kind == ItemKind::Directory {
            input.places_taken_in_cloud.extend(items.list_taken_names(item)?.into_iter().map(|taken| (taken.item, taken.taken_name.place)));
        }
        if facts.items_left_by_start_up_check.contains(&item) {
            input.items_left_by_start_up_check.insert(item);
        }
        input.items.push(row);
    }
    input.items.sort_by_key(|row| row.local_item_id);
    input.cloud_item_count_below.clone_from(&given.cloud_item_count_below);
    input.shown_item_count_in.clone_from(&given.shown_item_count_in);
    input.next_tries = describe_next_tries(&given.memories, &facts.next_tries);
    input.sending_refusals = describe_sending_refusals(&given.memories);
    input.confirmed_removals = given.memories.iter().filter(|(_, memory)| memory.is_removal_confirmed).map(|(item, _)| *item).collect();
    Ok(())
}

/// The plan's `next_tries`, from the two that keep tries. For each item whose memory keeps
/// failed tries with a time: that time and the reason of the last failure, under
/// `TriedStep::TowardsCloud` — the store keeps the tries of what is sent, and answers
/// them only for the unsent change they are of. And the caller's own (`kept_by_caller`),
/// each under the kind of the step it is of — a step towards the folder, of the rows, or
/// towards the cloud (from a row that is not unsent, or a try the store could not be
/// written; where both keep a try of what is sent of an item, the later time stands).
/// Every entry is given, due or not: the plan compares with its `now`. Pure.
fn describe_next_tries(memories: &BTreeMap<LocalItemId, ItemMemory>, kept_by_caller: &BTreeMap<(LocalItemId, TriedStep), NextTry>) -> BTreeMap<(LocalItemId, TriedStep), NextTry> {
    let describe_sent = |(item, memory): (&LocalItemId, &ItemMemory)| {
        let failed_tries = memory.failed_tries.as_ref()?;
        Some(((*item, TriedStep::TowardsCloud), NextTry { not_before: failed_tries.next_try_at?, reason: failed_tries.last_failure.clone() }))
    };
    let mut next_tries: BTreeMap<(LocalItemId, TriedStep), NextTry> = memories.iter().filter_map(describe_sent).collect();
    for (step, kept) in kept_by_caller {
        match next_tries.entry(*step) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(kept.clone());
            }
            std::collections::btree_map::Entry::Occupied(mut entry) if entry.get().not_before < kept.not_before => {
                entry.insert(kept.clone());
            }
            std::collections::btree_map::Entry::Occupied(_) => {}
        }
    }
    next_tries
}

/// The plan's `sending_refusals`: for each item the cloud refuses for good as its row is
/// now (`Refusal`), that reason; else, for a file too big for the space there is
/// (`SpaceRefusal`), `Reason::TooBig` with what it needs and what is free. Pure.
fn describe_sending_refusals(memories: &BTreeMap<LocalItemId, ItemMemory>) -> BTreeMap<LocalItemId, Reason> {
    let describe = |(item, memory): (&LocalItemId, &ItemMemory)| {
        let refused = memory.refusal.as_ref().map(|refusal| refusal.reason.clone());
        let too_big = || memory.space_refusal.as_ref().map(|space_refusal| Reason::TooBig(Some((space_refusal.content.size(), space_refusal.free_space))));
        Some((*item, refused.or_else(too_big)?))
    };
    memories.iter().filter_map(describe).collect()
}

#[cfg(test)]
mod tests;
