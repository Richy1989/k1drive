//! What the daemon emits by itself: `PropertiesChanged` for the properties of
//! `properties` (what it decides of the account as a whole among them), `ActivityLog.Added`,
//! and `Transfers.DownloadEnded` and `UploadEnded`.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{broadcast, mpsc, watch, Mutex};
use tokio::task::JoinHandle;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::ObjectPath;
use zbus::Connection;

use crate::account::state::AccountSnapshot;
use crate::dbus::properties::{self, Changed, Seen, AT_ONCE, COALESCED, DECIDED, OVERALL, SYNC_REASON};
use crate::dbus::{ActivityLog, Folder, Transfers};
use crate::status::snapshot::SyncSnapshot;
use crate::status::transfer_ends::{Direction, TransferEnd};
use crate::status::transfers::Transfer;
use crate::account_folder::SyncService;

/// The shortest time between two coalesced `PropertiesChanged`: at most four
/// a second.
pub(crate) const COALESCE: Duration = Duration::from_millis(250);

/// What the properties of [`COALESCED`] were last sent from. Whoever sends them holds it
/// from reading the published state until the message is out: [`coalesce`] on its schedule,
/// and [`send_at_once`] ahead of an `Overall` or a `SyncReason` that changed. So neither sends a value
/// older than one the other has sent, and neither sends again what the other did.
pub(crate) type Sent = Arc<Mutex<Seen>>;

/// What the folder's properties were last sent from: those of [`AT_ONCE`] and [`DECIDED`],
/// and those of [`COALESCED`]. The folder's task that follows its state and its calls send
/// through it alike ([`send_at_once`]), so that a call's change goes out before its answer,
/// once. Whoever sends the first holds it from the read of the state on, and takes the
/// second after it.
#[derive(Clone, Default)]
pub(crate) struct LastSentFolderProperties {
    at_once: Arc<Mutex<Seen>>,
    coalesced: Sent,
}

impl LastSentFolderProperties {
    pub(crate) fn new(at_once: Seen, coalesced: Sent) -> Self {
        Self { at_once: Arc::new(Mutex::new(at_once)), coalesced }
    }
}

/// The subscriptions a folder's signals follow, and what they were last sent from: taken
/// before its interfaces are on the bus, so that no change is missed, and started once
/// they are ([`start`](Self::start)).
pub(crate) struct FolderSignals {
    counters: watch::Receiver<SyncSnapshot>,
    downloads: watch::Receiver<BTreeMap<u64, Transfer>>,
    added: broadcast::Receiver<crate::status::activity::Event>,
    ends: mpsc::UnboundedReceiver<TransferEnd>,
    whole: watch::Receiver<SyncSnapshot>,
    sign_in: watch::Receiver<AccountSnapshot>,
    moving: watch::Receiver<BTreeMap<u64, Transfer>>,
    sent: LastSentFolderProperties,
}

impl FolderSignals {
    /// Every subscription is taken here, not inside its task: a change that lands between
    /// now and the task's first poll is emitted, not taken for where things stood.
    pub(crate) fn follow(service: &SyncService) -> Self {
        // One for the properties that change with every page of a listing and every read
        // of a download, sent on their own schedule: at most four times a second, and ahead
        // of a changed `Overall` or `SyncReason`, which then waits for them under `Sent`.
        let mut counters = service.state().subscribe();
        let mut downloads = service.report().transfers.subscribe();
        let coalesced: Sent = Arc::new(Mutex::new(Seen { snapshot: counters.borrow_and_update().clone(), downloads: downloads.borrow_and_update().clone(), ..Seen::default() }));
        // And one for the properties sent at once, what is decided of the account as a
        // whole among them: it follows the account's sign-in and whether anything downloads
        // too.
        let (mut whole, mut sign_in, mut moving) = (service.state().subscribe(), service.account().changes(), service.report().transfers.subscribe());
        let sent = LastSentFolderProperties::new(seen(&mut whole, &mut sign_in, &mut moving), coalesced);
        Self { counters, downloads, added: service.report().activity.subscribe(), ends: service.report().transfer_ends.subscribe(), whole, sign_in, moving, sent }
    }

    /// The record the folder's calls send through.
    pub(crate) fn sent(&self) -> LastSentFolderProperties {
        self.sent.clone()
    }

    /// Turns the changes of the folder's published state into signals of its interfaces at
    /// `path`, which are on the bus already; the tasks that send them, to stop when the
    /// account goes.
    pub(crate) async fn start(self, connection: &Connection, path: &ObjectPath<'_>) -> zbus::Result<Vec<JoinHandle<()>>> {
        let Self { counters, downloads, mut added, ends, whole, sign_in, moving, sent } = self;
        let folder = connection.object_server().interface::<_, Folder>(path).await?;
        // Every interface of the folder is on the same object: one emitter sends for all.
        let emitter = folder.signal_emitter().to_owned();
        let at_once_emitter = emitter.clone();
        let coalesced_sent = Arc::clone(&sent.coalesced);
        let at_once = crate::task_start::task(emit_at_once(whole, sign_in, moving, sent, move |changed| {
            let emitter = at_once_emitter.clone();
            async move { properties::emit(&emitter, changed).await.inspect_err(|e| tracing::warn!("cannot emit PropertiesChanged for the folder: {e}")).is_ok() }
        }));
        let transfer_ends = crate::task_start::task(emit_transfer_ends(emitter.clone(), ends));
        let coalesced_emitter = emitter.clone();
        let coalesced = crate::task_start::task(coalesce(counters, downloads, coalesced_sent, move |changed| {
        let emitter = coalesced_emitter.clone();
        async move { properties::emit(&emitter, changed).await.inspect_err(|e| tracing::warn!("cannot emit PropertiesChanged for the sync counters: {e}")).is_ok() }
    }));
        let activity = crate::task_start::task(async move {
            loop {
                match added.recv().await {
                    Ok(e) => {
                        if let Err(err) = ActivityLog::added(&emitter, e.at, e.kind.as_str(), &e.path, &e.detail).await {
                            tracing::warn!("cannot emit ActivityLog.Added: {err}");
                        }
                    }
                    // `Recent` still has them; only the live signal is lost.
                    Err(broadcast::error::RecvError::Lagged(missed)) => {
                        tracing::warn!("{missed} ActivityLog.Added signal(s) were not sent: too many events at once");
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        });
        Ok(vec![at_once, coalesced, activity, transfer_ends])
    }
}

/// Sends each end told to `ends` at once, as `Transfers.DownloadEnded` or `UploadEnded` of
/// `emitter`'s object; none is skipped. Returns when whoever tells them goes away. A send
/// that fails is a connection to the bus that broke: a client that loses the service ends
/// every job of it.
pub(crate) async fn emit_transfer_ends(emitter: SignalEmitter<'static>, mut ends: mpsc::UnboundedReceiver<TransferEnd>) {
    while let Some(end) = ends.recv().await {
        let sent = match end.direction {
            Direction::Download => Transfers::download_ended(&emitter, end.id, &end.path, end.outcome.as_str(), &end.reason).await,
            Direction::Upload => Transfers::upload_ended(&emitter, end.id, &end.path, end.outcome.as_str(), &end.reason).await,
        };
        if let Err(err) = sent {
            tracing::warn!("cannot emit the end of the transfer of {}: {err}", end.path);
        }
    }
}

/// The properties of [`AT_ONCE`] and [`DECIDED`] whose value in `new` is not the one in
/// `old`, together.
fn find_changed_at_once(old: &Seen, new: &Seen) -> Changed {
    let mut changed = properties::find_changed(AT_ONCE, old, new);
    for (interface, decided) in properties::find_changed(DECIDED, old, new) {
        changed.entry(interface).or_default().extend(decided);
    }
    changed
}

/// What the three hold now, each taken as seen.
pub(crate) fn seen(
    state: &mut watch::Receiver<SyncSnapshot>,
    account: &mut watch::Receiver<AccountSnapshot>,
    downloads: &mut watch::Receiver<BTreeMap<u64, Transfer>>,
) -> Seen {
    Seen { snapshot: state.borrow_and_update().clone(), downloads: downloads.borrow_and_update().clone(), sign_in: account.borrow_and_update().state }
}

/// Hands `emit` the properties of [`AT_ONCE`] and [`DECIDED`] that changed since they were
/// last sent, each change of the published state, the sign-in or the downloads by itself
/// and at once ([`send_at_once`]). `emit` says whether they went out. Returns when one of
/// the three goes away.
pub(crate) async fn emit_at_once<F, Fut>(
    mut state: watch::Receiver<SyncSnapshot>,
    mut account: watch::Receiver<AccountSnapshot>,
    mut downloads: watch::Receiver<BTreeMap<u64, Transfer>>,
    sent: LastSentFolderProperties,
    mut emit: F,
) where
    F: FnMut(Changed) -> Fut,
    Fut: Future<Output = bool>,
{
    loop {
        tokio::select! {
            changed = state.changed() => if changed.is_err() { return },
            changed = account.changed() => if changed.is_err() { return },
            changed = downloads.changed() => {
                if changed.is_err() {
                    return;
                }
                // Every read of a download changes its entry; only whether anything
                // downloads is decided by.
                let is_moving = !downloads.borrow_and_update().is_empty();
                let was_moving = !sent.at_once.lock().await.downloads.is_empty();
                if is_moving == was_moving {
                    continue;
                }
            }
        }
        send_at_once(&sent, || seen(&mut state, &mut account, &mut downloads), &mut emit).await;
    }
}

/// Hands `emit` the properties of [`AT_ONCE`] and [`DECIDED`] whose value in what `read`
/// gives now is not the one last sent, in ONE call: a pause's `Paused` goes out with the
/// `Overall` it gives, an error's `LastError` with its `Trouble`, and a client never reads
/// one without the other. Nothing when none is.
///
/// An `Overall` or a `SyncReason` that changed never arrives ahead of what a client says
/// with it: the properties of [`COALESCED`] that changed since they were sent are handed to
/// `emit` first, in a call of their own, whatever is left of their wait. A client that reads
/// "conflicts" has the conflicts' count already, and one that reads "transferring" what is
/// moving.
///
/// What `emit` says did not go out is not taken for sent: it goes with the next change.
pub(crate) async fn send_at_once<F, Fut>(sent: &LastSentFolderProperties, read: impl FnOnce() -> Seen, emit: &mut F)
where
    F: FnMut(Changed) -> Fut,
    Fut: Future<Output = bool>,
{
    // Both held from the read on: see `LastSentFolderProperties` and `Sent`.
    let mut shown = sent.at_once.lock().await;
    let mut counters = sent.coalesced.lock().await;
    let now = read();
    let changed = find_changed_at_once(&shown, &now);
    let reasons = [OVERALL.name, SYNC_REASON.name];
    if changed.get(OVERALL.interface).is_some_and(|folder| reasons.iter().any(|name| folder.contains_key(*name))) {
        let ahead = properties::find_changed(COALESCED, &counters, &now);
        if !ahead.is_empty() && emit(ahead).await {
            *counters = now.clone();
        }
    }
    let went = changed.is_empty() || emit(changed).await;
    drop(counters);
    if went {
        *shown = now;
    }
}

/// Hands `emit` the properties of [`COALESCED`] that changed since they were last sent
/// (`shown` at first) — at most once per [`COALESCE`]: a change during the wait is sent
/// when it is over, together with every other. Nothing is sent for a change that leaves
/// all of them as they were (a `State` change, say), or that [`emit_at_once`] has sent
/// ahead of an `Overall` or a `SyncReason` (it shares `shown`). What `emit` says did not go
/// out goes with the next change. Returns when either side goes away.
pub(crate) async fn coalesce<F, Fut>(
    mut state: watch::Receiver<SyncSnapshot>,
    mut downloads: watch::Receiver<BTreeMap<u64, Transfer>>,
    shown: Sent,
    mut emit: F,
) where
    F: FnMut(Changed) -> Fut,
    Fut: Future<Output = bool>,
{
    loop {
        tokio::select! {
            changed = state.changed() => if changed.is_err() { return },
            changed = downloads.changed() => if changed.is_err() { return },
        }
        // Held from the read on, and not through the wait: see `Sent`.
        let mut sent = shown.lock().await;
        let now = Seen { snapshot: state.borrow_and_update().clone(), downloads: downloads.borrow_and_update().clone(), ..Seen::default() };
        let changed = properties::find_changed(COALESCED, &sent, &now);
        if changed.is_empty() {
            continue;
        }
        if emit(changed).await {
            *sent = now;
        }
        drop(sent);
        tokio::time::sleep(COALESCE).await;
    }
}

#[cfg(test)]
mod tests;
