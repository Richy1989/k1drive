//! Bringing a folder up: a new registration (`Register`), the folder `config.toml` records
//! taken up at the start ([`FolderLifecycle::restore`]), and a folder brought up, or back up
//! ([`FolderLifecycle::resume`]).
//!
//! Each is one change of the folder's state ([`FolderLifecycle::change`]): what `Folder` was,
//! what it is now, and the sync started that the new state needs. A folder that is up
//! shows the cloud through its mount, which its first sync makes (`start_stop`).

use std::path::Path;
use std::sync::Arc;

use super::folder::{Down, Folder, Is, Record, Standing, Stopped, Sync, Up, Why};
use crate::config::{AccountHold, DriveId, RootConfig};
use crate::status::folder_trouble::FolderTrouble;
use super::FolderLifecycle;
use crate::account_folder::SyncError;
use crate::cloud_service::CloudService;
use crate::cloud_service::ForService;
use crate::account::state::SignInState;
use crate::folder::root::{self, SyncRoot};
use crate::content_source::cloud_source::CloudSource;
use crate::content_source::source::ContentSource;

/// Refuses for an account of `service` that takes no folder now.
fn check_standing(folder: &Folder, service: CloudService) -> Result<(), SyncError> {
    match &folder.standing {
        Standing::Active => Ok(()),
        Standing::HeldBack(hold) => Err(SyncError::HeldBack(FolderTrouble::HeldBack { hold: hold.clone() }.said(service).to_string())),
        Standing::Retiring { .. } => Err(SyncError::Removing),
    }
}

/// `docs/design/accounts.md` §7.1, refusal 3: an account keeps exactly one folder, up or not.
fn check_absent(folder: &Folder) -> Result<(), SyncError> {
    match folder.is {
        Is::Absent => Ok(()),
        _ => Err(SyncError::AlreadyRegistered),
    }
}

impl FolderLifecycle {
    /// Binds an empty folder to the account, and brings it up.
    ///
    /// Refused before anything is touched for a path that does not start at `/` (the
    /// daemon's own working directory is nobody's folder), when nobody is signed in, when
    /// the daemon was given no drive to show, or when a folder is already recorded
    /// (`docs/design/accounts.md` §7.1). The path recorded is the one the kernel resolves
    /// (`root::register_root`): no `..`, no symbolic link.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn register_root(&self, path: &Path) -> Result<(), SyncError> {
        if !path.is_absolute() {
            return Err(SyncError::InvalidArgs(format!("{} is not a full path: a folder is named from /", path.display())));
        }
        // A folder that is up refuses at once: its sync is not stopped for a call that
        // changes nothing.
        if self.published_folder().record.is_some() && self.published_folder().down.is_none() {
            self.require_sign_in()?;
            return Err(SyncError::AlreadyRegistered);
        }
        let mut stopped = self.change().await;
        let registered = self.register_in(&mut stopped, path).await;
        if registered.is_err() {
            // A refusal leaves the folder as it was, its sync included: a bring-up that
            // ended while this call waited for the state may have started one.
            self.start_again(&mut stopped).await;
        }
        registered
    }

    /// A registration inside its change: refused before anything is touched, or made.
    async fn register_in(&self, stopped: &mut Stopped<'_>, path: &Path) -> Result<(), SyncError> {
        self.restore_in(stopped).await;
        check_standing(stopped.folder(), self.service())?;
        self.require_sign_in()?;
        check_absent(stopped.folder())?;
        if self.wiring.cloud.is_none() {
            return Err(SyncError::Unsupported { path: None, why: "no drive is configured for this account, so there is nothing to show in a folder".into() });
        }
        let _registering = self.wiring.registry.registering.lock().await;
        self.check_overlap(path).await?;
        self.register(stopped, path).await
    }

    /// Holds this account's folder back (`docs/design/accounts.md` §4.2): `config.toml` gives
    /// the account an id, a label, a drive or a folder an earlier account
    /// has. The folder is not brought up, `State` reads `error`,
    /// `LastError` says why, and a registration is refused the same way. The folder it
    /// records is held as recorded, for a Forget.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn hold_back(&self, hold: &AccountHold) {
        tracing::warn!("{}", FolderTrouble::HeldBack { hold: hold.clone() }.said(self.service()));
        let mut stopped = self.change().await;
        stopped.folder_mut().standing = Standing::HeldBack(hold.clone());
        self.restore_in(&mut stopped).await;
    }

    /// `docs/design/accounts.md` §6.3: a folder that is, is inside, or contains another
    /// account's folder is refused, naming that account. Called with the
    /// registry's `registering` held, so that two accounts cannot both pass it.
    async fn check_overlap(&self, path: &Path) -> Result<(), SyncError> {
        match self.wiring.registry.overlapping(self.id(), path).await? {
            Some(label) => Err(SyncError::Overlaps(label)),
            None => Ok(()),
        }
    }

    /// `docs/design/accounts.md` §7.1, refusal 2: a root is bound to the signed-in drive, so there has to be one.
    fn require_sign_in(&self) -> Result<(), SyncError> {
        if self.wiring.account.snapshot().state != SignInState::SignedIn {
            return Err(SyncError::NotSignedIn);
        }
        Ok(())
    }

    /// A registration the daemon did not hold before this call.
    ///
    /// The folder is up, and published, only once it is registered: a call that fails
    /// leaves no folder behind that would make every retry answer "already registered".
    async fn register(&self, stopped: &mut Stopped<'_>, path: &Path) -> Result<(), SyncError> {
        // An account's folder remembers its account's drive (`docs/design/accounts.md` §6.3):
        // one forgotten by another account with files in it is that account's files, and
        // is refused as such, before the plainer "not empty". An empty one has nothing to
        // adopt: the stale drive comes off (Remove, then Add, on the same folder).
        match root::drive_of(path, self.wiring.account_section.read_drive().map(DriveId::into_string)).await {
            root::DriveOf::Free => {}
            root::DriveOf::Stale(_) => root::forget_drive(path).await,
            root::DriveOf::Foreign(_) => return Err(SyncError::ForeignFolder),
        }
        // A tree store left by a folder forgotten earlier describes another folder.
        self.remove_tree_store().await;
        let root = root::register_root(path, root::RootCheck::New).await?;
        self.come_up(stopped, root, true).await;
        Ok(())
    }

    /// A folder that has been registered comes up: it is kept out of Baloo, marked with
    /// its account's drive, recorded, and its sync started.
    async fn come_up(&self, stopped: &mut Stopped<'_>, root: SyncRoot, fresh: bool) {
        let baloo = self.keep_out_of_baloo(&root, fresh).await;
        // Through a mount that is up the folder takes no attribute, and has its drive already.
        if stopped.folder().mount().is_none() {
            self.mark_drive(&root).await;
        }
        // `config.toml` names what is registered now.
        let section = &self.wiring.account_section;
        section.save_root_if_changed(&section.make_root_config(&root, baloo));
        // What is kept with the folder stays with it: its tree store, its tree lock and
        // its mount.
        let mut kept = stopped.folder().record().map(|record| record.kept.clone()).unwrap_or_default();
        if kept.source.is_none() {
            // Files are downloaded from the drive from the folder's first bring-up on.
            kept.source = self.drives().map(|drives| Arc::new(CloudSource::new(drives.clone())) as Arc<dyn ContentSource>);
        }
        let record = Record { root, baloo, kept };
        stopped.folder_mut().is = Is::Up(Up { record, sync: Sync::Stopped(Why::NotStarted), take_down_try: None });
        stopped.publish();
        // `LocalBytes` for the folder now registered.
        self.report.space.kick();
        self.start_sync(stopped).await;
    }

    /// An account's folder is kept out of Baloo, unless it — or
    /// a directory above it — is excluded already, in which case nothing
    /// is added and nothing this daemon did not add is ever taken off
    /// (a Forget). A folder brought back up that `config.toml`
    /// records as excluded by this daemon carries that forward, so a
    /// restart between a registration and its Forget still gets the
    /// Forget right. Any other is asked again at every bring-up, fresh or
    /// not: the exclusion of a fresh folder can
    /// have failed or timed out, or been cut off by a kill before it was
    /// recorded; or Baloo came later. It only ever adds. Whether this daemon is the one
    /// that excluded it.
    async fn keep_out_of_baloo(&self, root: &SyncRoot, fresh: bool) -> bool {
        if !fresh && self.wiring.account_section.read_root().is_some_and(|root| root.baloo_excluded) {
            return true;
        }
        if self.wiring.baloo.is_excluded(&root.path).await {
            false
        } else {
            self.wiring.baloo.exclude(&root.path).await
        }
    }

    /// The folder remembers its account's drive once the drive is known
    /// (`docs/design/accounts.md` §6.3): from its registration on, or, for a folder
    /// registered before its account's drive was known, from the first bring-up after.
    async fn mark_drive(&self, root: &SyncRoot) {
        let Some(drive) = self.wiring.account_section.read_drive().map(DriveId::into_string) else { return };
        let (marked, shown) = (root.clone(), root.path.display().to_string());
        match crate::task_start::blocking(move || root::mark_drive(&marked, &drive)).await {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => tracing::warn!("cannot record the drive on {shown}: {e}"),
            Err(e) => tracing::warn!("the task recording the drive on {shown} failed: {e}"),
        }
    }

    /// Brings the sync folder up, or back up: a folder that is down is brought up, and
    /// the sync of one that is up, which the change stopped, runs again.
    ///
    /// Called once at startup, for every account in turn.
    ///
    /// The sign-in gate `Register` applies is deliberately not applied
    /// here. This is not a new registration but the return of one made
    /// earlier: the folder is mounted and shows its names whoever is signed in, and its
    /// sync says what it lacks.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn resume(&self) {
        let mut stopped = self.change().await;
        if stopped.folder().standing != Standing::Active {
            return;
        }
        self.restore_in(&mut stopped).await;
        match &stopped.folder().is {
            Is::Absent => {}
            Is::Up(_) => self.start_again(&mut stopped).await,
            Is::Down(..) => self.bring_up(&mut stopped).await,
        }
    }

    /// Takes up the folder `config.toml` records, if the daemon holds none yet: it is held,
    /// down, until [`resume`](Self::resume) brings it up. Called by `main`
    /// before the bus name is claimed, so that the first thing a client
    /// reads is the folder rather than `none`; quick, since at most one xattr is read.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn restore(&self) {
        let mut stopped = self.change().await;
        self.restore_in(&mut stopped).await;
        drop(stopped);
        // The account's pause, kept in `config.toml`, is shown from the start, whether a
        // sync follows or not.
        self.sync_settings.show_pause();
    }

    /// [`restore`](Self::restore), inside a change. Every call that changes the
    /// registration runs this first, so none of them can be decided — "no root yet",
    /// say — before the root `config.toml` records has been looked at, whichever of them
    /// reaches a freshly started daemon first.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(in crate::account_folder) async fn restore_in(&self, stopped: &mut Stopped<'_>) {
        if !matches!(stopped.folder().is, Is::Absent) || matches!(stopped.folder().standing, Standing::Retiring { .. }) {
            return;
        }
        // The account's own record says what `config.toml` does: a folder recorded before that
        // record was kept, or one edited or taken out by hand meanwhile, is recorded at the start.
        let section = &self.wiring.account_section;
        let Some(recorded) = section.read_root() else {
            section.save_folder_record(None);
            return;
        };
        section.save_folder_record(Some(&recorded));
        let (record, down) = self.recorded(recorded);
        stopped.folder_mut().is = Is::Down(record, down);
    }

    /// The folder `config.toml` records (`root`), as the daemon holds it before it is up,
    /// and why it is not up yet.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(in crate::account_folder) fn recorded(&self, root: RootConfig) -> (Record, Down) {
        let down = match self.wiring.account_section.find_unread_source(&root) {
            // Said at once; the folder is held all the same, for a Forget
            // (`docs/design/cloud-services.md` §8.1).
            Some(written) => Down::UnreadSource { written },
            None => Down::NotYetUp,
        };
        let record = Record { root: SyncRoot { path: root.path, root_id: root.id }, baloo: root.baloo_excluded, kept: super::folder::Kept::default() };
        (record, down)
    }

    /// Brings the recorded folder up, or up again. When that fails the folder is down,
    /// and says why; it is tried again at the next start, and by `Refresh()`.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(in crate::account_folder) async fn bring_up(&self, stopped: &mut Stopped<'_>) {
        let Some(record) = stopped.folder().record().cloned() else { return };
        if let Err(down) = self.source_brought_back(&stopped.folder().is) {
            if let Some(trouble) = down.trouble(&record.root) {
                tracing::error!("{}", trouble.said(self.service()));
            }
            stopped.folder_mut().is = Is::Down(record, down);
            return;
        }
        let path = record.root.path.clone();
        if stopped.folder().mount().is_some() {
            // Mounted already: the folder is what it was, and its path is the mount.
            return self.come_up(stopped, record.root.clone(), false).await;
        }
        // What a daemon that died left mounted goes before the folder is looked at.
        let stale = path.clone();
        let _ = crate::task_start::blocking(move || crate::mount::unmount_stale_mount(&stale)).await;
        // The directory at the path must be the folder that is recorded, before anything
        // is stamped on it or mounted over it: a bring-up never adopts whatever stands
        // there now (an empty directory made where the folder was moved away from would be
        // stamped, mounted and synced against the old tree store). It is the folder
        // when it carries the id recorded.
        if root::recorded_root_id(&path).await.as_deref() != Some(record.root.root_id.as_str()) {
            let why = FolderTrouble::Moved { path: path.clone() };
            tracing::error!("{}", why.said(self.service()));
            stopped.folder_mut().is = Is::Down(record, Down::Failed { why });
            return;
        }
        match root::register_root(&path, root::RootCheck::Recorded).await {
            Ok(root) => self.come_up(stopped, root, false).await,
            Err(e) => {
                let why = FolderTrouble::RootNotRegistered { path: path.clone(), detail: SyncError::from(e).to_string() };
                tracing::error!("{}", why.said(self.service()));
                stopped.folder_mut().is = Is::Down(record, Down::Failed { why });
            }
        }
    }

    /// Whether a folder brought back shows the cloud (`docs/design/cloud-services.md` §8.1). One that is up, or recorded
    /// with a `source` that was read, does. A folder held with a `source` that could not
    /// be read never comes up on a guess: `config.toml` says — the file as it is now, read
    /// again, so that a word corrected while the daemon runs counts — and a word that is
    /// still not the account's service's, a file that cannot be read now, or one that no longer
    /// records the folder, leaves it down.
    fn source_brought_back(&self, is: &Is) -> Result<(), Down> {
        let Is::Down(record, Down::UnreadSource { written }) = is else { return Ok(()) };
        let section = &self.wiring.account_section;
        match section.read_root_now() {
            Some(Some(now)) => match section.find_unread_source(&now) {
                Some(written) => Err(Down::UnreadSource { written }),
                None => Ok(()),
            },
            Some(None) => {
                tracing::error!("config.toml no longer records {}; forget the folder and add it again", record.root.path.display());
                Err(Down::UnreadSource { written: written.clone() })
            }
            None => {
                tracing::error!("config.toml cannot be read now; the source of {} is read again at the next start", record.root.path.display());
                Err(Down::UnreadSource { written: written.clone() })
            }
        }
    }

    /// The sync the change stopped runs again, when the folder is still up.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(in crate::account_folder) async fn start_again(&self, stopped: &mut Stopped<'_>) {
        if stopped.ran() {
            self.start_sync(stopped).await;
        }
    }
}

#[cfg(test)]
mod tests;
