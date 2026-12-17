//! The daemon's stop: on SIGTERM or SIGINT every request in flight is cut at once — the
//! steps of each folder's sync, its listing, its thumbnails, the start of a folder under
//! way — and nothing new is sent. What the store is writing finishes, and each folder is
//! closed: its mount taken off, its write bits removed. Then the process exits. What was
//! cut is the crash's to recover: an upload goes on from where the service says its
//! session stands (`docs/design/writes.md` §4.3), and a request on record whose answer was
//! lost is read at the next start (`docs/design/sync.md` §7.4). Nothing here waits for the
//! network, and nothing is bounded: systemd's `TimeoutStopSec` kills a stop that hangs. A
//! second signal ends the wait at once, and the mounts still over a folder are taken off
//! before the exit.
//!
//! The daemon stops the same way, and exits with a failure, when one of the
//! tasks it runs for its whole life is gone ([`Tasks`]): systemd then starts it again (`Restart=on-failure`).

use std::future::Future;

use futures_util::stream::{FuturesUnordered, StreamExt};
use futures_util::future::BoxFuture;

/// How a stop ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// Every folder was closed.
    Finished,
    /// A second signal came first.
    Again,
}

/// Waits for `finished`, and not past `again`.
pub async fn wind_down(finished: impl Future<Output = ()>, again: impl Future<Output = ()>) -> Ended {
    tokio::select! {
        _ = finished => Ended::Finished,
        _ = again => Ended::Again,
    }
}

/// The next SIGTERM or SIGINT.
pub struct Signals {
    term: tokio::signal::unix::Signal,
    int: tokio::signal::unix::Signal,
}

impl Signals {
    /// Installs the handlers: from now on the signals no longer end the
    /// process by themselves.
    pub fn install() -> std::io::Result<Self> {
        use tokio::signal::unix::{signal, SignalKind};
        Ok(Self { term: signal(SignalKind::terminate())?, int: signal(SignalKind::interrupt())? })
    }

    pub async fn next(&mut self) {
        tokio::select! {
            _ = self.term.recv() => {}
            _ = self.int.recv() => {}
        }
    }
}

/// How long the daemon needs a task of [`Tasks`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// For the daemon's whole life: the daemon cannot do its work once the task has
    /// ended, however it ended.
    Always,
    /// While the task has something to follow: it may end by itself (no system bus, a
    /// source whose signals ended), having said so, and the daemon goes on without it.
    /// Only a panic of it is a failure.
    WhileItCan,
}

/// A task of [`Tasks`] that is gone, and the daemon cannot go on without.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Died {
    /// What the task was, in words.
    pub(crate) name: &'static str,
    /// The panic's message, or `None` for a task that returned.
    pub(crate) panic: Option<String>,
}

impl std::fmt::Display for Died {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.panic {
            Some(panic) => write!(f, "{} panicked: {panic}", self.name),
            None => write!(f, "{} ended", self.name),
        }
    }
}

/// The tasks the daemon runs beside its accounts, for its whole life: each one started
/// here and kept, so that the end of one is seen.
#[derive(Default)]
pub struct Tasks {
    running: FuturesUnordered<BoxFuture<'static, Option<Died>>>,
}

impl Tasks {
    /// Starts `task` as a task of its own, and keeps it.
    pub fn keep(&mut self, name: &'static str, need: Need, task: impl Future<Output = ()> + Send + 'static) {
        let handle = crate::task_start::task(task);
        self.running.push(Box::pin(async move {
            match handle.await {
                Ok(()) if need == Need::WhileItCan => None,
                Ok(()) => Some(Died { name, panic: None }),
                Err(e) if e.is_panic() => Some(Died { name, panic: Some(crate::panic::message(e.into_panic())) }),
                // Cancelled: the runtime is going down, and the daemon with it.
                Err(_) => None,
            }
        }));
    }

    /// The first task to go that the daemon needs. Never returns while none has: a task
    /// that ended as it may is passed over.
    pub async fn died(&mut self) -> Died {
        while let Some(ended) = self.running.next().await {
            if let Some(died) = ended {
                return died;
            }
        }
        std::future::pending().await
    }
}

/// Waits for what stops the daemon: `signal`, which gives `None`, or the end of a task of
/// `tasks` the daemon cannot work without, which is a failure.
pub async fn stopped(signal: impl Future<Output = ()>, tasks: &mut Tasks) -> Option<Died> {
    tokio::select! {
        _ = signal => None,
        died = tasks.died() => Some(died),
    }
}

#[cfg(test)]
mod tests;
