//! What the folder did, as a person reads it back ([`FolderActivity`]): the activity log
//! (`io.github.kartas39.K1Drive.ActivityLog`), the conflicts it kept copies for and their
//! dismissal (`Conflicts`), and the name a conflict copy is named after (`MachineName`).
//! `dbus::activity_log` and `dbus::conflicts` are the thin wrappers around it; the rows are
//! `status::activity`'s, written by the sync's steps.

// test: recent_activity_lists_the_newest_events_first
// test: a_dismissed_conflict_comes_off_the_list_and_another_path_is_refused_by_name
// test: the_machine_name_is_the_one_config_toml_gives

use crate::account_folder::account_section::AccountSection;
use crate::account_folder::SyncError;
use crate::status::activity;
use crate::status::report::Report;

/// The account's activity log and conflicts, read and dismissed through the account's
/// `Report`, and the machine's name from its section of `config.toml`. It owns nothing: the
/// rows are written by the sync's steps.
pub struct FolderActivity {
    /// The account's span (`FolderAccount::span`): every method runs in it.
    span: tracing::Span,
    account_section: AccountSection,
    report: Report,
}

impl FolderActivity {
    /// The activity of the account of `account_section`, as `report` keeps it.
    pub(in crate::account_folder) fn new(span: tracing::Span, account_section: AccountSection, report: Report) -> Self {
        Self { span, account_section, report }
    }

    /// `ActivityLog.Recent(limit)`: the newest `limit` events, newest first.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn recent_activity(&self, limit: u32) -> Result<Vec<activity::Event>, SyncError> {
        let report = self.report.clone();
        crate::task_start::blocking(move || report.activity.recent(limit as usize))
            .await
            .map_err(|e| SyncError::Io(format!("the activity task failed: {e}")))?
            .map_err(|e| SyncError::Store(e.to_string()))
    }

    /// `Conflicts.List()`: (time, original, the kept copy), newest first; one whose
    /// kept copy is gone is dropped on the way.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn conflicts(&self) -> Result<Vec<k1drive_tree::ConflictRow>, SyncError> {
        let report = self.report.clone();
        crate::task_start::blocking(move || report.activity.conflicts())
            .await
            .map_err(|e| SyncError::Io(format!("the conflicts task failed: {e}")))?
            .map_err(|e| SyncError::Store(e.to_string()))
    }

    /// `Conflicts.Dismiss(kept_path)`: the conflict comes off the list, and
    /// the file stays where it is. A path that names no conflict is refused
    /// with that path in the refusal.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn dismiss_conflict(&self, kept_copy: &str) -> Result<(), SyncError> {
        let (report, path) = (self.report.clone(), kept_copy.to_owned());
        let removed = crate::task_start::blocking(move || report.activity.dismiss(&path))
            .await
            .map_err(|e| SyncError::Io(format!("the conflicts task failed: {e}")))?
            .map_err(|e| SyncError::Store(e.to_string()))?;
        if removed {
            Ok(())
        } else {
            Err(SyncError::NoConflict(kept_copy.to_owned()))
        }
    }

    /// `MachineName`: what a conflict copy is named after (`docs/design/writes.md` §5):
    /// `machine_name` in `config.toml`, or the host's name.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) fn machine_name(&self) -> String {
        self.account_section.read_machine_name()
    }
}

#[cfg(test)]
mod tests;
