//! What the daemon emits by itself: `PropertiesChanged` for the properties of
//! `properties` (what it decides of the account as a whole among them) and `ActivityLog.Added`.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{broadcast, watch, Mutex};
use tokio::task::JoinHandle;
use zbus::zvariant::ObjectPath;
use zbus::Connection;

use crate::account::state::AccountSnapshot;
use crate::dbus::properties::{self, Changed, Seen, AT_ONCE, COALESCED, DECIDED, OVERALL, SYNC_REASON};
use crate::dbus::{ActivityLog, Folder};
use crate::status::snapshot::SyncSnapshot;
use crate::status::transfers::Transfer;
use crate::account_folder::SyncService;

/// The shortest time between two coalesced `PropertiesChanged`: at most four
/// a second.
pub(crate) const COALESCE: Duration = Duration::from_millis(250);

/// What the properties of [`COALESCED`] were last sent from. Whoever sends them holds it
/// from reading the published state until the message is out: [`coalesce`] on its schedule,
/// and [`emit_at_once`] ahead of an `Overall` or a `SyncReason` that changed. So neither sends a value
/// older than one the other has sent, and neither sends again what the other did.
pub(crate) type Sent = Arc<Mutex<Seen>>;

/// Turns the changes of `service`'s published state into signals of the folder's
/// interfaces at `path`, which are on the bus already; the tasks that send them, to stop
/// when the account goes.
pub(crate) async fn start_signals(
    connection: &Connection,
    path: &ObjectPath<'_>,
    service: Arc<SyncService>,
) -> zbus::Result<Vec<JoinHandle<()>>> {
    let folder = connection.object_server().interface::<_, Folder>(path).await?;
    // Every interface of the folder is on the same object: one emitter sends for all.
    let emitter = folder.signal_emitter().to_owned();
    // Every subscription is taken here, not inside its task: a change that lands between
    // now and the task's first poll is emitted, not taken for where things stood.
    // One for the properties that change with every page of a listing and every read of a
    // download, sent on their own schedule: at most four times a second, and ahead of a
    // changed `Overall` or `SyncReason`, which then waits for them under `Sent`.
    let mut counters = service.state().subscribe();
    let mut downloads = service.report().transfers.subscribe();
    let shown: Sent = Arc::new(Mutex::new(Seen { snapshot: counters.borrow_and_update().clone(), downloads: downloads.borrow_and_update().clone(), ..Seen::default() }));
    let mut added = service.report().activity.subscribe();
    // And one for the properties sent at once, what is decided of the account as a whole
    // among them: it follows the account's sign-in and whether anything downloads too.
    let (mut whole, mut sign_in, mut moving) = (service.state().subscribe(), service.account().changes(), service.report().transfers.subscribe());
    let at_once_from = seen(&mut whole, &mut sign_in, &mut moving);
    let at_once_emitter = emitter.clone();
    let at_once = tokio::spawn(emit_at_once(whole, sign_in, moving, at_once_from, Arc::clone(&shown), move |changed| {
        let emitter = at_once_emitter.clone();
        async move {
            if let Err(e) = properties::emit(&emitter, changed).await {
                tracing::warn!("cannot emit PropertiesChanged for the folder: {e}");
            }
        }
    }));
    let coalesced_emitter = emitter.clone();
    let coalesced = tokio::spawn(coalesce(counters, downloads, shown, move |changed| {
        let emitter = coalesced_emitter.clone();
        async move {
            if let Err(e) = properties::emit(&emitter, changed).await {
                tracing::warn!("cannot emit PropertiesChanged for the sync counters: {e}");
            }
        }
    }));
    let activity = tokio::spawn(async move {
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
    Ok(vec![at_once, coalesced, activity])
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
/// last sent (`shown` at first), each change by itself and at once, in ONE call: a pause's
/// `Paused` goes out with the `Overall` it gives, an error's `LastError` with its `Trouble`,
/// and a client never reads one without the other. Nothing for a change of the published
/// state, the sign-in or the downloads that leaves them all as they were. Returns when one
/// of the three goes away.
///
/// An `Overall` or a `SyncReason` that changed never arrives ahead of what a client says
/// with it: the properties of [`COALESCED`] that changed since `counters` are handed to
/// `emit` first, in a call of their own, whatever is left of their wait. A client that reads
/// "conflicts" has the conflicts' count already, and one that reads "transferring" what is
/// moving.
pub(crate) async fn emit_at_once<F, Fut>(
    mut state: watch::Receiver<SyncSnapshot>,
    mut account: watch::Receiver<AccountSnapshot>,
    mut downloads: watch::Receiver<BTreeMap<u64, Transfer>>,
    mut shown: Seen,
    counters: Sent,
    mut emit: F,
) where
    F: FnMut(Changed) -> Fut,
    Fut: Future<Output = ()>,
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
                if downloads.borrow_and_update().is_empty() == shown.downloads.is_empty() {
                    continue;
                }
            }
        }
        // Held from the read on: see `Sent`.
        let mut sent = counters.lock().await;
        let now = seen(&mut state, &mut account, &mut downloads);
        let changed = find_changed_at_once(&shown, &now);
        let reasons = [OVERALL.name, SYNC_REASON.name];
        if changed.get(OVERALL.interface).is_some_and(|folder| reasons.iter().any(|name| folder.contains_key(*name))) {
            let ahead = properties::find_changed(COALESCED, &sent, &now);
            if !ahead.is_empty() {
                emit(ahead).await;
                *sent = now.clone();
            }
        }
        if !changed.is_empty() {
            emit(changed).await;
        }
        drop(sent);
        shown = now;
    }
}

/// Hands `emit` the properties of [`COALESCED`] that changed since they were last sent
/// (`shown` at first) — at most once per [`COALESCE`]: a change during the wait is sent
/// when it is over, together with every other. Nothing is sent for a change that leaves
/// all of them as they were (a `State` change, say), or that [`emit_at_once`] has sent
/// ahead of an `Overall` or a `SyncReason` (it shares `shown`). Returns when either side
/// goes away.
pub(crate) async fn coalesce<F, Fut>(
    mut state: watch::Receiver<SyncSnapshot>,
    mut downloads: watch::Receiver<BTreeMap<u64, Transfer>>,
    shown: Sent,
    mut emit: F,
) where
    F: FnMut(Changed) -> Fut,
    Fut: Future<Output = ()>,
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
        emit(changed).await;
        *sent = now;
        drop(sent);
        tokio::time::sleep(COALESCE).await;
    }
}

#[cfg(test)]
mod tests;
