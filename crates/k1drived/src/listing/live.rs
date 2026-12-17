//! Changes from the cloud at once: one task per account, started and stopped with its
//! poller, keeps the drive's push channel open (`CloudDrive::open_push_channel`; the cloud's
//! notification socket) and asks the poller for a cycle when the channel says the drive
//! changed. The poll stays as the safety net: every
//! [`Schedule::live_interval`](super::listing_poller::Schedule::live_interval) while the
//! channel is up, every `interval` otherwise (`docs/design/sync.md` §5.2).
//!
//! - While the account is stopped (the user's pause or the automatic hold, `running`) no
//!   channel is kept; a stop that comes while connected closes it at once. The task is
//!   woken by the same changes that nudge the poller ([`Live::wake`]), with a wake-up of its
//!   own.
//! - Changes heard within [`Timing::debounce`] of the first give one cycle.
//! - The channel keeps itself open: it renews what the service gives for a time, and opens
//!   again when the proxy changes; a renewal is heard as a change, since what was said
//!   meanwhile may be lost.
//! - A channel counts as up only once the service says it is alive, or after
//!   [`Timing::settle`]; one that ends sooner is a failure like one that never opened (no
//!   reconnect storm).
//! - A channel that ends is tried again after 1, 2, 4 … 60 s (`Timing`), and the poller is
//!   told at once that it is down; the first channel up after such a drop asks for one
//!   cycle, since changes during the gap are lost.
//! - The channel goes through the drive's proxy (`docs/design/accounts.md` §12): a change of
//!   the proxy ends a wait before the next try.

use std::sync::Arc;
use std::time::Duration;

use k1drive_cloud::{CloudDrive, PushChannel, PushHeard};
use k1drive_proxy::proxy_setting::ProxySetting;
use tokio::sync::{watch, Notify};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::conditions::running::Running;
use crate::status::snapshot::{LiveChanges, SyncStateHandle};

/// The live task's waits.
#[derive(Debug, Clone)]
pub(crate) struct Timing {
    /// Events within this of the first give one cycle.
    pub(crate) debounce: Duration,
    /// The first wait after a failure; each one after doubles it, up to `backoff_max`.
    pub(crate) backoff: Duration,
    pub(crate) backoff_max: Duration,
    /// While the account is stopped, how often it is looked at again besides the wake-ups.
    pub(crate) stopped_look: Duration,
    /// A channel counts as up once the service says it is alive, or after this much life
    /// without a word; one that ends sooner counts as a failure.
    pub(crate) settle: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            debounce: Duration::from_secs(2),
            backoff: Duration::from_secs(1),
            backoff_max: Duration::from_secs(60),
            stopped_look: Duration::from_secs(60),
            settle: Duration::from_secs(30),
        }
    }
}

/// What the live task works with: the account's drive and what decides whether it runs, the
/// poller's wake-up and the flag the poller reads.
pub(crate) struct LiveContext {
    pub(crate) drive: Arc<dyn CloudDrive>,
    /// The proxy the drive goes through: a change of it ends a wait before the next try.
    pub(crate) proxy: watch::Receiver<ProxySetting>,
    pub(crate) running: Arc<Running>,
    pub(crate) state: SyncStateHandle,
    /// The poller's `refresh`: a cycle now.
    pub(crate) refresh: Arc<Notify>,
    /// Whether the channel is up, for the poller's interval.
    pub(crate) up: Arc<watch::Sender<bool>>,
}

impl LiveContext {
    fn stopped(&self) -> bool {
        self.running.stopped()
    }

    fn show(&self, live: LiveChanges) {
        self.state.set_live_changes(live);
    }

    fn set_up(&self, up: bool) {
        self.up.send_if_modified(|was| std::mem::replace(was, up) != up);
    }
}

/// The running live task of one account.
pub(crate) struct Live {
    wake: Arc<Notify>,
    /// `None` once it has been waited for.
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Live {
    /// Starts the task; it ends when `cancel` does (the poller's token).
    pub fn start(ctx: LiveContext, timing: Timing, cancel: CancellationToken) -> Self {
        let wake = Arc::new(Notify::new());
        let task = crate::task_start::task(run(ctx, timing, Arc::clone(&wake), cancel));
        Self { wake, task: Some(task) }
    }

    /// What wakes the task ([`wake`](Self::wake)), for whoever does not own it.
    pub(crate) fn waker(&self) -> Arc<Notify> {
        Arc::clone(&self.wake)
    }

    /// Waits for the task, once its token is cancelled.
    pub(crate) async fn join(&mut self) {
        if let Some(task) = self.task.as_mut() {
            let _ = task.await;
            self.task = None;
        }
    }
}

/// How a connection ended.
enum End {
    Cancelled,
    /// The account stopped: closed on purpose.
    Stopped,
    /// Dropped, refused, gone quiet, or it could not be renewed.
    Lost(String),
}

async fn run(ctx: LiveContext, timing: Timing, wake: Arc<Notify>, cancel: CancellationToken) {
    let mut proxy = ctx.proxy.clone();
    let mut failures = 0u32;
    // A connection was up and ended: the next one asks for a cycle (events were lost).
    let mut dropped = false;
    loop {
        if ctx.stopped() {
            ctx.show(LiveChanges::Off);
            (failures, dropped) = (0, false);
            tokio::select! {
                () = wake.notified() => {}
                () = tokio::time::sleep(timing.stopped_look) => {}
                () = cancel.cancelled() => return,
            }
            continue;
        }
        ctx.show(LiveChanges::Connecting);
        // The channel opened now goes the way chosen now: it renews itself at a change after this.
        proxy.borrow_and_update();
        let opened = tokio::select! {
            opened = ctx.drive.open_push_channel() => opened,
            () = cancel.cancelled() => return,
        };
        let channel = match opened {
            Ok(channel) => channel,
            Err(why) => {
                said(failures, &format!("cannot open the channel the cloud says its changes over: {why}"));
                if !back_off(&timing, &mut failures, &wake, &mut proxy, &cancel).await {
                    return;
                }
                continue;
            }
        };
        if ctx.stopped() {
            channel.close().await;
            continue;
        }
        let mut link = Link { ctx: &ctx, failures: &mut failures, dropped: &mut dropped, up: false };
        let end = serve(&mut link, &timing, channel, &wake, &cancel).await;
        let was_up = link.up;
        ctx.set_up(false);
        match end {
            End::Cancelled => return,
            End::Stopped => tracing::info!("the channel the cloud says its changes over is closed while the account's sync stops"),
            End::Lost(why) => {
                if was_up {
                    // The service ends a connection now and then: the poll covers it, and it opens again.
                    tracing::info!("{why}; the poll carries on meanwhile");
                    dropped = true;
                } else {
                    // Ended before it was up: a failure in a row, the backoff keeps growing.
                    said(failures, &format!("{why} (before the connection was up)"));
                }
                ctx.show(LiveChanges::Connecting);
                if !back_off(&timing, &mut failures, &wake, &mut proxy, &cancel).await {
                    return;
                }
            }
        }
    }
}

/// One connection's standing in the task: whether it is up yet, and the task's counters it
/// resets once it is.
struct Link<'a> {
    ctx: &'a LiveContext,
    failures: &'a mut u32,
    dropped: &'a mut bool,
    up: bool,
}

impl Link<'_> {
    /// The channel proved alive (the service said so, or `settle` of life): it counts as up.
    fn go_up(&mut self, channel: &dyn PushChannel) {
        if std::mem::replace(&mut self.up, true) {
            return;
        }
        *self.failures = 0;
        tracing::info!(host = %channel.host(), "changes from the cloud arrive as they happen");
        self.ctx.set_up(true);
        self.ctx.show(LiveChanges::Connected);
        if std::mem::take(self.dropped) {
            self.ctx.refresh.notify_one();
        }
    }
}

/// Said once per run of failures, then only at `debug`: a machine without a direct route (a
/// proxy, issue #209) fails every minute for good.
fn said(failures: u32, why: &str) {
    if failures == 0 {
        tracing::warn!("{why}; changes from the cloud are polled for meanwhile");
    } else {
        tracing::debug!("{why}");
    }
}

/// Waits 1, 2, 4 … s after the `failures`-th failure in a row, or until a wake-up or a change
/// of the proxy. False when cancelled.
async fn back_off(
    timing: &Timing,
    failures: &mut u32,
    wake: &Notify,
    proxy: &mut watch::Receiver<ProxySetting>,
    cancel: &CancellationToken,
) -> bool {
    let wait = timing.backoff.saturating_mul(1u32 << (*failures).min(16)).min(timing.backoff_max);
    *failures = failures.saturating_add(1);
    tokio::select! {
        () = tokio::time::sleep(wait) => true,
        () = wake.notified() => true,
        Ok(()) = proxy.changed() => true,
        () = cancel.cancelled() => false,
    }
}

/// Keeps one channel: it counts as up once the service says it is alive (or after
/// `settle`), changes heard become cycles, and a stop closes it.
async fn serve(link: &mut Link<'_>, timing: &Timing, mut channel: Box<dyn PushChannel>, wake: &Notify, cancel: &CancellationToken) -> End {
    let ctx = link.ctx;
    let settled = Instant::now() + timing.settle;
    // When the cycle asked for by the first change of a burst is due.
    let mut due: Option<Instant> = None;
    let end = loop {
        tokio::select! {
            got = channel.hear() => match got {
                Ok(PushHeard::Change) => {
                    due.get_or_insert_with(|| Instant::now() + timing.debounce);
                }
                Ok(PushHeard::Alive) => link.go_up(channel.as_ref()),
                Err(why) => break End::Lost(why),
            },
            () = tokio::time::sleep_until(settled), if !link.up => link.go_up(channel.as_ref()),
            () = sleep_until(due), if due.is_some() => {
                due = None;
                ctx.refresh.notify_one();
            }
            () = wake.notified() => {
                if ctx.stopped() {
                    break End::Stopped;
                }
            }
            () = cancel.cancelled() => break End::Cancelled,
        }
    };
    // A change already heard still gets its cycle.
    if due.is_some() {
        ctx.refresh.notify_one();
    }
    if !matches!(end, End::Lost(_)) {
        channel.close().await;
    }
    end
}

async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}
