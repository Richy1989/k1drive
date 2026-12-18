//! What the bus shows of the folder's state, worked out in one place: [`publish`] derives
//! `Path`, `Source`, `State`, the registration's part of `LastError`, `Writable` and the
//! [`PublishedFolder`] from a [`Folder`], and nothing else writes them.
//!
//! What the folder's sync says of itself (its trouble, its notes, the counters) is beside
//! this, in the snapshot, written by the parts that run; `status::snapshot` puts the two
//! together (`published_state`, `published_error`).

use crate::cloud_service::ForService;
use std::sync::Arc;

use super::folder::{Folder, Is, Record, Standing, Sync, SyncView, PublishedFolder, Why};
use super::FolderLifecycle;
use crate::status::folder_trouble::FolderTrouble;
use crate::status::snapshot::{RootState, SyncSnapshot};
use crate::status::sync_trouble::SyncTrouble;

/// What a folder's state comes to on the bus, and for the readers.
#[derive(Clone)]
pub(in crate::account_folder) struct Published {
    /// `Path`: the folder recorded, up or not; empty with none.
    pub(crate) path: String,
    /// `Source`: `onedrive` while the published folder has a record, which is while the folder is acted
    /// on; empty otherwise.
    pub(crate) source: String,
    /// `State`, before the sync has its say (`published_state`).
    pub(crate) state: RootState,
    /// The registration's part of `LastError`: what it ran into.
    pub(crate) error: Option<FolderTrouble>,
    /// `Writable`: the folder takes changes, and what is changed in it is uploaded.
    pub(crate) writable: bool,
    /// Why the folder's sync could not start: blocking trouble, until one does.
    pub(crate) cannot_start: Option<FolderTrouble>,
    pub(crate) published_folder: PublishedFolder,
}

/// What `folder`, of an account of `service`, comes to. It reads the folder's state, and of
/// its mount whether it takes changes now.
pub(in crate::account_folder) fn publish(folder: &Folder, service: crate::cloud_service::CloudService) -> Published {
    let path = folder.record().map(|record| record.root.path.display().to_string()).unwrap_or_default();
    // An account held back says so over whatever its folder is: nothing acts on the
    // folder but a Forget.
    if let Standing::HeldBack(hold) = &folder.standing {
        return Published {
            path,
            source: String::new(),
            state: RootState::Error,
            error: Some(FolderTrouble::HeldBack { hold: hold.clone() }),
            writable: false,
            cannot_start: None,
            published_folder: PublishedFolder {
                #[cfg(any(test, feature = "testing", feature = "fault-injection"))]
                wanted: folder.wanted,
                ..PublishedFolder::default()
            },
        };
    }
    let sync = match folder.up().map(|up| &up.sync) {
        None => SyncView::None,
        // One that was told to stop is not running: a change that told it may have been
        // cut before it took it out of the state. The stop's token is all a reader takes
        // of the sync itself (whether it runs, and to tell it to stop); what else a reader
        // needs of a running sync — its poll, its holds, its space — is beside it in the
        // published folder, and is there exactly while the sync is shown as running.
        Some(Sync::Running(started)) if started.tasks.stop_handle().is_cancelled() => SyncView::Stopped(None),
        Some(Sync::Running(started)) => SyncView::Running(started.tasks.stop_handle()),
        Some(Sync::Stopped(Why::CannotStart(why) | Why::DriveNotKnown(why))) => SyncView::Stopped(Some(why.clone())),
        // A folder taken down says its cause as blocking trouble until a start stays up.
        Some(Sync::Stopped(Why::TakenDown { cause, .. })) => SyncView::Stopped(Some(cause.clone())),
        Some(Sync::Stopped(_)) => SyncView::Stopped(None),
    };
    // The sync whose handles the published folder gives: one that runs and was not told to stop, as
    // `sync` says it.
    let running = folder.acted_on().and_then(|_| folder.running()).filter(|started| !started.tasks.stop_handle().is_cancelled());
    let published_folder = |down: Option<String>| PublishedFolder {
        record: folder.acted_on().map(Record::bare),
        down,
        #[cfg(any(test, feature = "testing", feature = "fault-injection"))]
        wanted: folder.wanted,
        parts: folder.acted_on().and_then(|_| folder.parts()),
        // Of a running sync alone: with none the queue's answers say them as not known.
        poll: running.map(|started| started.tasks.poll()),
        sending_holds: running.map(|started| Arc::clone(started.tasks.sending_holds())),
        cloud_space: running.map(|started| Arc::clone(&started.cloud_space)),
        sync: sync.clone(),
    };
    let (state, error, down) = match &folder.is {
        Is::Absent => (RootState::None, None, None),
        Is::Down(record, down) => {
            let error = down.trouble(&record.root);
            // Nothing is known to be wrong with a folder that only waits: it is brought up
            // in a moment.
            let state = if down.waits_for().is_some() { RootState::Waiting } else { RootState::Error };
            let why = down.waits_for().map(str::to_owned).or_else(|| error.as_ref().map(|t| t.said(service).to_string())).unwrap_or_default();
            (state, error, Some(why))
        }
        Is::Up(_) => (RootState::Ready, None, None),
    };
    let cannot_start = match &sync {
        SyncView::Stopped(why) => why.clone(),
        _ => None,
    };
    let writable = folder.up().is_some() && folder.mount().is_some_and(|mount| mount.access_mode_switch().is_read_write());
    let source = folder.acted_on().map(|_| service.as_str().to_owned()).unwrap_or_default();
    Published { path, source, state, error, writable, cannot_start, published_folder: published_folder(down) }
}

impl FolderLifecycle {
    /// Publishes `folder`: the published folder for the readers first, then what the bus shows, with
    /// `also` applied in the same update. Called by a [`Stopped`](super::folder::Stopped).
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(in crate::account_folder) fn publish(&self, folder: &Folder, also: impl FnOnce(&mut SyncSnapshot)) {
        let published = publish(folder, self.wiring.account_section.service());
        self.published_folder.send_replace(published.published_folder);
        self.state.update_if_changed(|s| {
            s.folder.root_path = published.path;
            s.folder.source = published.source;
            s.folder.root_state = published.state;
            s.folder.trouble = published.error;
            s.folder.writable = published.writable;
            if let Some(trouble) = published.cannot_start {
                s.cycle.sync_trouble = Some(SyncTrouble::NotStarted(trouble));
            }
            also(s);
        });
    }
}

#[cfg(test)]
mod tests;
