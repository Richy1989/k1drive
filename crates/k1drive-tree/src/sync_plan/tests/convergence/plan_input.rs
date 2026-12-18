//! The caller of the plan in miniature: what only it knows, as these tests have it, told to
//! the plan's own reading ([`sync_plan_reading`](crate::sync_plan_reading)), which reads,
//! closes and widens the rest from the store as it does for the daemon.

use std::collections::{BTreeMap, BTreeSet};

use k1drive_reason::Reason;

use crate::model::{Item, LocalItemId};
use crate::sync_plan_reading::{self, plan_rows, ItemFacts};
use crate::{SyncPlan, SyncPlanInput, TreeStore, WaitReason};

pub(crate) const COMPUTER_NAME: &str = "pc";

/// What only the caller of a plan knows, as these tests have it.
#[derive(Debug, Clone)]
pub(crate) struct CallerFacts {
    /// How many unsent items, and how many of each other kind that differs, are read at
    /// first.
    pub(crate) items_read_at_once: usize,
    pub(crate) items_open_for_writing: BTreeSet<LocalItemId>,
    pub(crate) quiet_until: BTreeMap<LocalItemId, i64>,
    pub(crate) items_with_running_step: BTreeSet<LocalItemId>,
    pub(crate) is_cloud_full: bool,
    pub(crate) destinations_of_running_steps: BTreeSet<LocalItemId>,
    /// The time, in Unix seconds: the plan's `now`.
    pub(crate) now: i64,
}

impl CallerFacts {
    pub(crate) fn of_read_write_folder() -> Self {
        Self {
            items_read_at_once: 1000,
            items_open_for_writing: BTreeSet::new(),
            quiet_until: BTreeMap::new(),
            items_with_running_step: BTreeSet::new(),
            is_cloud_full: false,
            destinations_of_running_steps: BTreeSet::new(),
            now: 0,
        }
    }

    /// What the reading is told of the folder: these facts and the tests' computer name; no
    /// item the check at start left, no try of the caller's own, and the reader of pinned
    /// files asked with every plan.
    fn tell_reading(&self) -> sync_plan_reading::CallerFacts {
        sync_plan_reading::CallerFacts {
            items_with_running_step: self.items_with_running_step.clone(),
            destinations_of_running_steps: self.destinations_of_running_steps.clone(),
            is_cloud_full: self.is_cloud_full,
            now: self.now,
            computer_name: COMPUTER_NAME.to_owned(),
            items_left_by_start_up_check: BTreeSet::new(),
            next_tries: BTreeMap::new(),
            items_read_at_once: self.items_read_at_once,
            is_pinned_files_reader_asked: true,
            shortcut_holds: Default::default(),
            removals_quiet_until: None,
        }
    }

    /// What the reading is told of `row`: the tests' rule for a name the cloud cannot hold
    /// (one with `:`), and what was drawn of it.
    fn describe_item(&self, row: &Item) -> ItemFacts {
        let local_name = row.local.as_ref().and_then(|local| local.place.as_ref()).map(|place| &place.name);
        ItemFacts {
            name_refusal: local_name.filter(|name| name.as_encoded_bytes().contains(&b':')).map(|_| Reason::NameCharacters),
            quiet_until: self.quiet_until.get(&row.local_item_id).copied(),
            is_open_for_writing: self.items_open_for_writing.contains(&row.local_item_id),
        }
    }
}

/// `plan`, which a reading made, has no wait for an item that was not given: the reading
/// gave every row the plan asked for, and the plan asks for no row it was given or that
/// is not there.
fn check_every_item_asked_for_was_given(plan: &SyncPlan) {
    if let Some(wait) = plan.waits.iter().find(|wait| matches!(wait.reason, WaitReason::ItemNotGiven(_))) {
        panic!("the plan waits for an item it was not given, after the reading gave all it asked for: {wait:?}");
    }
}

/// The plan the caller runs next, and what it was made from: the plan's own reading of the
/// store, told what the caller knows.
pub(crate) fn plan_next_steps(store: &mut TreeStore, facts: &CallerFacts) -> (SyncPlanInput, SyncPlan) {
    let told = facts.tell_reading();
    let reading = store.read_items(|items| sync_plan_reading::plan_next_steps(items, &told, &|row| facts.describe_item(row))).unwrap();
    check_every_item_asked_for_was_given(&reading.plan);
    (reading.input, reading.plan)
}

/// The plan over every row, closed and widened as the reading does for the rows it reads.
pub(crate) fn plan_every_item(store: &mut TreeStore, facts: &CallerFacts) -> SyncPlan {
    let rows = store.item_store().list_items().unwrap();
    let told = facts.tell_reading();
    store.read_items(|items| plan_rows(items, &told, &|row| facts.describe_item(row), rows)).unwrap().plan
}
