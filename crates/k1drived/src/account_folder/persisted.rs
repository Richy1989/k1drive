//! The folder as `config.toml` records it ([`Persisted`]): the account's `[accounts.root]`,
//! read and written only through the daemon's one `ConfigStore`.

use std::path::PathBuf;

use super::folder::{Down, Record};
use super::{SyncError, SyncService};
use crate::cloud_service::CloudService;
use crate::config::RootConfig;
use crate::folder::root::SyncRoot;

/// A root as `config.toml` records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Persisted {
    pub(crate) path: PathBuf,
    /// The root id the folder carried when it was registered.
    pub(crate) root_id: String,
    /// What `config.toml` has for `source` when it is not the word of the account's service,
    /// `"onedrive"` or `"google-drive"` (a hand edit: `"OneDrive"`; a folder of another kind,
    /// or of another service). Such a folder is never brought up
    /// ([`Down::UnreadSource`]), and is held for a Forget alone. Written back as it was
    /// read.
    pub(crate) source_as_written: Option<String>,
    /// Whether this daemon is the one that excluded the root from Baloo.
    pub(crate) baloo_excluded: bool,
}

impl Persisted {
    /// What records a folder at `root`.
    pub(crate) fn of(root: &SyncRoot, baloo_excluded: bool) -> Self {
        Self { path: root.path.clone(), root_id: root.root_id.clone(), source_as_written: None, baloo_excluded }
    }

    /// As `config.toml` records it for an account of `service`: `source` is the service's
    /// word (`docs/design/cloud-services.md` §8.1).
    pub(super) fn to_config(&self, service: CloudService) -> RootConfig {
        RootConfig {
            path: self.path.clone(),
            id: self.root_id.clone(),
            source: self.source_as_written.clone().unwrap_or_else(|| service.as_str().into()),
            baloo_excluded: self.baloo_excluded,
        }
    }

    /// `root`, as `config.toml` records it for an account of `service`.
    fn read(root: RootConfig, service: CloudService) -> Self {
        Self {
            path: root.path,
            root_id: root.id,
            source_as_written: (root.source != service.as_str()).then_some(root.source),
            baloo_excluded: root.baloo_excluded,
        }
    }
}

impl SyncService {
    /// The root is "persisted, so it survives a restart" — with its id — as the account's
    /// `[accounts.root]`, through the one `ConfigStore`: every write re-reads
    /// the file, so nothing else in it is lost. `Err` when the file could not
    /// be written — or could not be read: what could not be read is never
    /// overwritten. The account's drive stays: it is the account's, not the
    /// folder's (`docs/design/accounts.md` §6.1). The account's own record of its folder
    /// says the same ([`record_folder`](Self::record_folder)): written after a folder is,
    /// and removed before no folder is. A record that outlived its folder in `config.toml`
    /// would have the start's clean-up give back a folder forgotten long before, should the
    /// account leave `config.toml`; so a record that cannot be removed leaves `config.toml`
    /// as it was, and the folder recorded in both.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(super) fn save_root(&self, root: Option<&Persisted>) -> Result<(), SyncError> {
        let persist = &self.wiring.persist;
        let root = root.map(|root| root.to_config(persist.service));
        if root.is_none() {
            crate::config::folder_record::write(&persist.record, None).map_err(SyncError::Config)?;
        }
        persist.store.set_root(&persist.account, root.clone()).map_err(|e| {
            SyncError::Config(format!("cannot record the sync folder in {}: {e}", persist.store.file().display()))
        })?;
        if root.is_some() {
            self.record_folder(root.as_ref());
        }
        Ok(())
    }

    /// The account's own record of its folder, `accounts/<id>/folder.toml`, made to say
    /// `root`: by which the start's clean-up gives the folder back once the account is gone
    /// from `config.toml` (`docs/design/accounts.md` §4.4). A failure is logged: the folder
    /// does not depend on it, and the next start writes it again.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(super) fn record_folder(&self, root: Option<&RootConfig>) {
        if let Err(e) = crate::config::folder_record::write(&self.wiring.persist.record, root) {
            tracing::warn!("{e}");
        }
    }

    /// [`save_root`](Self::save_root) where a failure cannot be undone
    /// anyway. The registration itself stands — the root is bound and
    /// usable right now, or forgotten — but the next start will not know.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(super) fn persist_or_log(&self, root: Option<&Persisted>) {
        if let Err(e) = self.save_root(root) {
            tracing::error!("{e}");
        }
    }

    /// [`persist_or_log`](Self::persist_or_log), only when `config.toml`
    /// does not already say exactly this.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(super) fn remember(&self, root: &Persisted) {
        if self.persisted_root().as_ref() != Some(root) {
            self.persist_or_log(Some(root));
        }
    }

    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(super) fn persisted_root(&self) -> Option<Persisted> {
        let persist = &self.wiring.persist;
        Some(Persisted::read(persist.store.account(&persist.account)?.root?, persist.service))
    }

    /// [`persisted_root`](Self::persisted_root) from `config.toml` as it is now, read
    /// again: a hand edit made while the daemon runs counts. `None` when the file cannot
    /// be read now (caught half-saved, say); `Some(None)` when it records no folder.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(super) fn persisted_root_now(&self) -> Option<Option<Persisted>> {
        let persist = &self.wiring.persist;
        let config = persist.store.current()?;
        Some(config.account(&persist.account).and_then(|account| account.root.clone()).map(|root| Persisted::read(root, persist.service)))
    }

    /// The folder `config.toml` records, as the daemon holds it before it is up, and why
    /// it is not up yet.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(super) fn recorded(&self, persisted: Persisted) -> (Record, Down) {
        let down = match persisted.source_as_written {
            // Said at once; the folder is held all the same, for a Forget (`SY6`).
            Some(written) => Down::UnreadSource { written },
            None => Down::NotYetUp,
        };
        let record = Record {
            root: SyncRoot { path: persisted.path, root_id: persisted.root_id },
            baloo: persisted.baloo_excluded,
            kept: super::folder::Kept::default(),
        };
        (record, down)
    }
}
