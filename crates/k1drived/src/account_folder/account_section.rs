//! The account's section of `config.toml` ([`AccountSection`]), and the account's own record of
//! its folder (`accounts/<id>/folder.toml`): every read and write of them by the folder's
//! parts goes through here.
//!
//! Two writers of the section go around it, and write only their own fields: the drive the
//! sync's listing records (`listing::listing_cycle::DriveRecord`, made here, written from a
//! layer below), and the account side (its mode, its drive at a sign-in, its app
//! registration).

// test: save_root_writes_the_record_after_config_toml_and_removes_it_before
// test: read_root_now_sees_a_hand_edit
// test: find_unread_source_names_a_word_that_is_not_the_services

use std::path::PathBuf;
use std::sync::Arc;

use super::SyncError;
use crate::cloud_service::CloudService;
use crate::conditions::running::Settings;
use crate::config::{AccountId, ConfigError, ConfigStore, DriveId, RootConfig, WriteStanding};
use crate::folder::root::SyncRoot;
use crate::listing::listing_cycle::DriveRecord;
use crate::local::IgnoreList;

/// The account's section of `config.toml`, read and written through the daemon's one
/// [`ConfigStore`] (every write reads the file again, so nothing else in it is lost), and
/// the account's own record of its folder.
#[derive(Clone)]
pub struct AccountSection {
    store: Arc<ConfigStore>,
    /// The account's id.
    account: AccountId,
    /// The account's service, whose word `config.toml` keeps as the folder's `source`.
    service: CloudService,
    /// The account's own record of its folder (`crate::config::folder_record`).
    record: PathBuf,
}

impl AccountSection {
    /// The section of `account`, an account of `service`, in `store`; `record` is where the
    /// account's own record of its folder is kept.
    pub(crate) fn new(store: Arc<ConfigStore>, account: AccountId, service: CloudService, record: PathBuf) -> Self {
        Self { store, account, service, record }
    }

    /// The account's id.
    pub fn account_id(&self) -> &AccountId {
        &self.account
    }

    /// The account's service, which never changes.
    pub(crate) fn service(&self) -> CloudService {
        self.service
    }

    /// The account's label, as `config.toml` has it, for a refusal that names it.
    pub(crate) fn read_label(&self) -> String {
        self.store.account(&self.account).map(|account| account.label).unwrap_or_else(|| "another account".into())
    }

    /// What a conflict copy is named after (`docs/design/writes.md` §5): `machine_name` in
    /// `config.toml`, or the host's name.
    pub(crate) fn read_machine_name(&self) -> String {
        let configured = self.store.account(&self.account).map(|a| a.machine_name).unwrap_or_default();
        if configured.is_empty() {
            crate::local::machine_name::default_machine_name()
        } else {
            crate::local::machine_name::machine_name(&configured)
        }
    }

    /// The drive `config.toml` records for the account, if it records one.
    pub(crate) fn read_drive(&self) -> Option<DriveId> {
        self.store.account(&self.account).and_then(|account| account.drive_id)
    }

    /// Whether the account may write, as `config.toml` says it, read off the runtime.
    pub(crate) async fn read_write_standing(&self) -> Option<WriteStanding> {
        let section = self.clone();
        crate::task_start::blocking(move || section.store.write_standing(&section.account)).await.ok().flatten()
    }

    /// The account's settings that background work goes by, or the defaults.
    pub(crate) fn read_run_settings(&self) -> Settings {
        self.store.account(&self.account).map(|account| Settings::of(&account)).unwrap_or_default()
    }

    /// The ignore list `config.toml` gives the account, or the defaults.
    pub(crate) fn read_ignore_list(&self) -> IgnoreList {
        let account = self.store.account(&self.account);
        IgnoreList::configured(account.as_ref().and_then(|a| a.ignore.as_deref()))
    }

    /// The folder `config.toml` records for the account.
    pub(crate) fn read_root(&self) -> Option<RootConfig> {
        self.store.account(&self.account)?.root
    }

    /// [`read_root`](Self::read_root) from `config.toml` as it is now, read again: a hand
    /// edit made while the daemon runs counts. `None` when the file cannot be read now
    /// (caught half-saved, say); `Some(None)` when it records no folder.
    pub(crate) fn read_root_now(&self) -> Option<Option<RootConfig>> {
        let config = self.store.current()?;
        Some(config.account(&self.account).and_then(|account| account.root.clone()))
    }

    /// What records a folder at `root`: `source` is the service's word
    /// (`docs/design/cloud-services.md` §8.1).
    pub(crate) fn make_root_config(&self, root: &SyncRoot, baloo_excluded: bool) -> RootConfig {
        RootConfig { path: root.path.clone(), id: root.root_id.clone(), source: self.service.as_str().into(), baloo_excluded }
    }

    /// What `root` has for `source` when it is not the word of the account's service,
    /// `"onedrive"` or `"google-drive"` (a hand edit: `"OneDrive"`; a folder of another
    /// service). Such a folder is never brought up (`Down::UnreadSource`), and is held for a
    /// Forget alone (`docs/design/cloud-services.md` §8.1).
    pub(crate) fn find_unread_source(&self, root: &RootConfig) -> Option<String> {
        (root.source != self.service.as_str()).then(|| root.source.clone())
    }

    /// The account's `[accounts.root]` made to say `root`. `Err` when the file could not be
    /// written, or could not be read: what could not be read is never overwritten. The
    /// account's drive stays: it is the account's, not the folder's
    /// (`docs/design/accounts.md` §6.1). The account's own record of its folder says the same
    /// ([`save_folder_record`](Self::save_folder_record)): written after a folder is, and
    /// removed before no folder is. A record that outlived its folder in `config.toml` would
    /// have the start's clean-up give back a folder forgotten long before, should the account
    /// leave `config.toml`; so a record that cannot be removed leaves `config.toml` as it was,
    /// and the folder recorded in both.
    pub(crate) fn save_root(&self, root: Option<&RootConfig>) -> Result<(), SyncError> {
        if root.is_none() {
            self.remove_folder_record()?;
        }
        self.store
            .set_root(&self.account, root.cloned())
            .map_err(|e| SyncError::Config(format!("cannot record the sync folder in {}: {e}", self.store.file().display())))?;
        if root.is_some() {
            self.save_folder_record(root);
        }
        Ok(())
    }

    /// [`save_root`](Self::save_root) where a failure cannot be undone anyway: it is
    /// logged. The registration itself stands (the root is bound and usable right now, or
    /// forgotten), but the next start will not know.
    pub(crate) fn save_root_or_log(&self, root: Option<&RootConfig>) {
        if let Err(e) = self.save_root(root) {
            tracing::error!("{e}");
        }
    }

    /// [`save_root_or_log`](Self::save_root_or_log), only when `config.toml` does not
    /// already say exactly this.
    pub(crate) fn save_root_if_changed(&self, root: &RootConfig) {
        if self.read_root().as_ref() != Some(root) {
            self.save_root_or_log(Some(root));
        }
    }

    /// The account's own record of its folder, made to say `root`: by which the start's
    /// clean-up gives the folder back once the account is gone from `config.toml`
    /// (`docs/design/accounts.md` §4.4). A failure is logged: the folder does not depend on
    /// it, and the next start writes it again.
    pub(crate) fn save_folder_record(&self, root: Option<&RootConfig>) {
        if let Err(e) = crate::config::folder_record::write(&self.record, root) {
            tracing::warn!("{e}");
        }
    }

    /// The account's own record of its folder removed: `Err` when it cannot be, which the
    /// caller refuses its change for.
    pub(crate) fn remove_folder_record(&self) -> Result<(), SyncError> {
        crate::config::folder_record::write(&self.record, None).map_err(SyncError::Config)
    }

    /// Writes what changed from `before` to `after` of the settings background work goes
    /// by. The pause is compared with the file, not with `before`: a timed pause that ran
    /// out is gone from memory and still written there.
    pub(crate) fn save_run_settings(&self, before: &Settings, after: &Settings) -> Result<(), SyncError> {
        self.store
            .update_account(&self.account, |a| {
                if after.thumbnails != before.thumbnails {
                    a.thumbnails = Some(after.thumbnails);
                }
                if after.free_space_reserve_gb != before.free_space_reserve_gb {
                    a.free_space_reserve_gb = Some(after.free_space_reserve_gb);
                }
                if a.paused_until != after.paused_until {
                    a.paused_until = after.paused_until;
                }
                Ok::<_, ConfigError>(())
            })
            .map_err(|e| SyncError::Config(format!("cannot write config.toml: {e}")))
    }

    /// Writes the account's ignore list.
    pub(crate) fn save_ignore_list(&self, patterns: Vec<String>) -> Result<(), SyncError> {
        self.store
            .update_account(&self.account, |a| {
                a.ignore = Some(patterns);
                Ok::<_, ConfigError>(())
            })
            .map_err(|e| SyncError::Config(format!("cannot write config.toml: {e}")))
    }

    /// Takes the pause off the account's section.
    pub(crate) fn clear_pause(&self) -> Result<(), ConfigError> {
        self.store.update_account(&self.account, |a| {
            a.paused_until = None;
            Ok::<_, ConfigError>(())
        })
    }

    /// What a start hands its listing to record the account's drive with: `recorded` is
    /// what `config.toml` records now ([`read_drive`](Self::read_drive)).
    pub(crate) fn make_drive_record(&self, recorded: Option<&DriveId>) -> DriveRecord {
        DriveRecord { store: Arc::clone(&self.store), account: self.account.clone(), recorded: recorded.map(|drive| drive.clone().into_string()) }
    }

    /// The store itself, for a test that writes `config.toml` as a person or the account
    /// side would.
    #[cfg(any(test, feature = "fault-injection"))]
    pub fn store(&self) -> &Arc<ConfigStore> {
        &self.store
    }

    /// Where the account's own record of its folder is kept.
    #[cfg(test)]
    pub(crate) fn folder_record_path(&self) -> &std::path::Path {
        &self.record
    }
}

#[cfg(test)]
mod tests;
