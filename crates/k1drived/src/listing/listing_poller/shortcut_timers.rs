//! When each shortcut's listing is due (`docs/design/shared-folders.md` §3.4): at once for a
//! shortcut the rows did not have at the last look, or whose target changed, at a refresh and at
//! the folder's start, for one whose row the account's listing wrote (Graph writes the
//! pointer for some changes inside), and for one into the drive of a shortcut that is gone, or
//! points elsewhere, since the last look: the folder that one showed may be in this one's, and
//! comes back there by its next listing (`docs/design/shared-folders.md` §3.3); then by
//! [`decide_shortcut_wait`](crate::listing::listing_poller::poll_wait::decide_shortcut_wait) after each
//! cycle.
//!
//! **State owned:** per shortcut's row, its target, when its next cycle is due and its failures
//! in a row: the poller's task's alone, in memory. A shortcut the rows do not have any more is
//! forgotten at the next look.
//!
//! **Tested without the rest:**
// test: a_new_shortcut_is_due_at_once_and_then_after_its_wait
// test: a_refresh_and_a_pointer_written_make_a_shortcut_due_and_a_changed_target_starts_anew
// test: a_shortcut_the_rows_do_not_have_is_forgotten_and_failures_count_up_to_an_end
// test: a_shortcut_that_goes_makes_the_others_into_its_drive_due

use std::collections::{BTreeMap, HashSet};

use k1drive_tree::{CloudItemReference, DriveId, LocalItemId, Shortcut};
use tokio::time::Instant;

use super::poll_wait::{decide_shortcut_wait, ShortcutCycleEnd};
use super::Schedule;

/// One shortcut's timer.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Timer {
    target: CloudItemReference,
    /// `None`: not by the clock.
    due: Option<Instant>,
    failures: usize,
}

/// The timers of a folder's shortcuts.
#[derive(Debug, Default)]
pub(super) struct ShortcutTimers {
    timers: BTreeMap<LocalItemId, Timer>,
}

impl ShortcutTimers {
    /// Follows `shortcuts`, those the rows have at `now`: a shortcut new or with another target
    /// is due at once; with `is_refresh` every one is; so is one whose target is among
    /// `written`, and one into the drive of a target that a shortcut pointed to at the last look
    /// and does not any more; one the rows do not have is forgotten.
    pub(super) fn follow(&mut self, shortcuts: &[Shortcut], is_refresh: bool, written: &HashSet<CloudItemReference>, now: Instant) {
        let kept: BTreeMap<LocalItemId, &CloudItemReference> = shortcuts.iter().map(|shortcut| (shortcut.shortcut, &shortcut.target)).collect();
        let left_drives: HashSet<DriveId> = self.timers.iter().filter(|(shortcut, timer)| kept.get(shortcut) != Some(&&timer.target)).map(|(_, timer)| timer.target.drive_id.clone()).collect();
        self.timers.retain(|shortcut, _| kept.contains_key(shortcut));
        for shortcut in shortcuts {
            let timer = self.timers.entry(shortcut.shortcut).or_insert_with(|| Timer { target: shortcut.target.clone(), due: Some(now), failures: 0 });
            if timer.target != shortcut.target {
                *timer = Timer { target: shortcut.target.clone(), due: Some(now), failures: 0 };
            }
            if is_refresh || written.contains(&shortcut.target) || left_drives.contains(&shortcut.target.drive_id) {
                timer.due = Some(now);
            }
        }
    }

    /// The shortcuts due at `now`, by their rows' ids.
    pub(super) fn list_due(&self, now: Instant) -> Vec<Shortcut> {
        let is_due = |timer: &Timer| timer.due.is_some_and(|due| due <= now);
        self.timers.iter().filter(|(_, timer)| is_due(timer)).map(|(&shortcut, timer)| Shortcut { shortcut, target: timer.target.clone() }).collect()
    }

    /// How many cycles of `shortcut` failed in a row before the one that just ended.
    pub(super) fn count_failures(&self, shortcut: LocalItemId) -> usize {
        self.timers.get(&shortcut).map_or(0, |timer| timer.failures)
    }

    /// A cycle of `shortcut` ended as `end` at `now`: its next is due by [`decide_shortcut_wait`].
    pub(super) fn note_end(&mut self, shortcut: LocalItemId, end: ShortcutCycleEnd, schedule: &Schedule, now: Instant) {
        let Some(timer) = self.timers.get_mut(&shortcut) else { return };
        timer.failures = match end {
            ShortcutCycleEnd::Ended => 0,
            ShortcutCycleEnd::Failed { failures_before } => failures_before + 1,
            ShortcutCycleEnd::ChangesNotListed => timer.failures,
        };
        timer.due = decide_shortcut_wait(schedule, end).map(|wait| now + wait);
    }

    /// When the first next cycle is due; `None` when none is by the clock.
    pub(super) fn find_next_due(&self) -> Option<Instant> {
        self.timers.values().filter_map(|timer| timer.due).min()
    }
}

#[cfg(test)]
mod tests;
