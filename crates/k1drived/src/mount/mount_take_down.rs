//! The mount's way to say it must be taken down and the folder started over.
//!
//! **State owned:** whether a take-down was asked for (asked once, the first cause
//! stands). Set by the write operations and the steps towards the folder through
//! [`MountTakeDown::ask`], which itself switches the folder to read-only, so that no
//! further change is taken, and reports to the owner of the folder's state through the
//! report it was made with.
//!
//! **Answers for:** a row that cannot be written is undone on disk; if the undo fails too, the
//! mount is taken down and the folder starts over through the start-up check
//! (`docs/design/mount.md` §3.3, §8.1). The report is received by a task of the owner of the
//! folder's state (`account_folder::folder_lifecycle::take_down`,
//! `FolderLifecycle::take_folder_down_for_fault`): inside a change of the folder it stops the
//! sync, takes the folder down (`sync_tasks::stop_order::take_folder_down`), shows the trouble
//! with its cause, and starts the folder again by itself after a growing pause
//! (`account_folder::folder_lifecycle::take_down::decide_retry_wait`: 1 min, 5 min, 30 min, then
//! hourly; the user's refresh tries at once; the count starts over after a start that stayed up).
//! Nothing of the mount and no task of the sync starts the folder.
//!
//! **Tested without the rest:**
// test: a_take_down_asked_for_switches_the_folder_to_read_only_and_reports_once

use std::sync::Arc;

use super::access_mode_switch::AccessModeSwitch;
pub(crate) use crate::status::folder_trouble::TakeDownCause;

/// Who is told of a take-down: the owner of the folder's state
/// (`FolderLifecycle::take_down_report` makes it). Called once, from the write-operation
/// thread: it must not block (it spawns the owner's task,
/// `FolderLifecycle::take_folder_down_for_fault`).
pub(crate) type TakeDownReport = Arc<dyn Fn(TakeDownCause) + Send + Sync>;

/// The request of one mount.
pub(crate) struct MountTakeDown {
    access_mode_switch: Arc<AccessModeSwitch>,
    report: TakeDownReport,
    is_asked: std::sync::atomic::AtomicBool,
}

impl MountTakeDown {
    /// Nothing asked. Made by the mount's build, with the mount's switch and the report
    /// of the mount's setup.
    pub(super) fn new(access_mode_switch: Arc<AccessModeSwitch>, report: TakeDownReport) -> Self {
        MountTakeDown { access_mode_switch, report, is_asked: std::sync::atomic::AtomicBool::new(false) }
    }

    /// Asks for the take-down: the folder is read-only from this line on, and the owner is
    /// told, once. Called on the write-operation thread, which answers the program `EIO`.
    pub(crate) fn ask(&self, cause: TakeDownCause) {
        // Read-only first, whoever asked first, and for good: no further change is taken
        // from here on, and no switch to read-write is made on this mount again.
        self.access_mode_switch.hold_read_only_for_take_down();
        if !self.is_asked.swap(true, std::sync::atomic::Ordering::SeqCst) {
            (self.report)(cause);
        }
    }

    /// Whether a take-down was asked for. Called by the steps towards the folder, which
    /// then end as `StepObstacle::SendingStopped` without touching the disk.
    pub(crate) fn is_asked(&self) -> bool {
        self.is_asked.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests;
