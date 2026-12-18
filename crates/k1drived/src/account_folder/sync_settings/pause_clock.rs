//! The clock of one account's pause ([`PauseClock`]): the pause as it was last shown, and the
//! one timer that ends a timed pause.

use std::sync::{Arc, Mutex};

use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::conditions::running::Clock;

/// How often at most a timed pause is looked at by the clock, in seconds: a sleep counts
/// only the time the machine is awake, so a suspend would stretch a longer one.
const LOOK: i64 = 60;

/// The clock of one account's pause. It keeps the pause as it was last shown and, for a
/// timed one, the one timer that says when it has run out. Its time and its waits are the
/// account's [`Clock`]'s: the one the keeper of the pause (`conditions::running`), the
/// poll and the plan's task read too, so a pause that is over here is over for them.
///
/// What is shown is worked out under the clock's lock ([`show`](Self::show),
/// [`forget`](Self::forget)), so the last one to show is the last one to have looked: a
/// `Pause` that lands as the timer ends the one before it is never undone on the bus.
pub(super) struct PauseClock {
    shared: Arc<Shared>,
}

struct Shared {
    clock: Arc<dyn Clock>,
    /// Called by the timer, with no lock held, when the timed pause it kept time for has
    /// run out. It is expected to [`show`](PauseClock::show) the pause again.
    over: Box<dyn Fn() + Send + Sync>,
    /// Told when the pause shown is another than before: the timer looks at once.
    changed: Notify,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    /// The pause as last shown: until then (unix seconds), 0 for until resumed.
    shown: Option<i64>,
    timer: Option<JoinHandle<()>>,
}

impl PauseClock {
    pub(super) fn new(clock: Arc<dyn Clock>, over: impl Fn() + Send + Sync + 'static) -> Self {
        Self { shared: Arc::new(Shared { clock, over: Box::new(over), changed: Notify::new(), inner: Mutex::default() }) }
    }

    /// The time now.
    pub(super) fn now(&self) -> i64 {
        self.shared.clock.now()
    }

    /// Shows the pause: `publish` looks at it, says it wherever it is shown, and answers
    /// what it found. One `publish` runs at a time, so it must not call the clock again
    /// (but for [`now`](Self::now)) and must not wait. A timed pause gets the timer, if
    /// none runs; one that runs is told of another pause than it sleeps for, so that a
    /// shorter pause ends at its own time. Outside a runtime no timer is started.
    pub(super) fn show(&self, publish: impl FnOnce() -> Option<i64>) {
        let mut inner = crate::panic::lock(&self.shared.inner);
        let shown = publish();
        let running = inner.timer.as_ref().is_some_and(|timer| !timer.is_finished());
        if running && shown != inner.shown {
            self.shared.changed.notify_one();
        }
        inner.shown = shown;
        if running || !shown.is_some_and(|until| until > 0) {
            return;
        }
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            inner.timer = Some(crate::task_start::task_on(&runtime, keep_time(Arc::clone(&self.shared))));
        }
    }

    /// The pause is gone with what it was a pause of: the timer stops, and `publish` takes
    /// it off wherever it is shown, as one step of [`show`](Self::show)'s kind.
    pub(super) fn forget(&self, publish: impl FnOnce()) {
        let mut inner = crate::panic::lock(&self.shared.inner);
        if let Some(timer) = inner.timer.take() {
            timer.abort();
        }
        inner.shown = None;
        publish();
    }
}

impl Drop for PauseClock {
    fn drop(&mut self) {
        if let Some(timer) = crate::panic::lock(&self.shared.inner).timer.take() {
            timer.abort();
        }
    }
}

/// The timer: sleeps until the timed pause shown has run out, looking at the clock at
/// least every [`LOOK`], then says so. It ends when no timed pause is shown; another pause
/// shown while it sleeps wakes it, and is the one it keeps time for from then on.
///
/// Whoever is told looks at the same clock, so it finds the pause over too and shows that.
/// A pause still shown, and still over, after it was said to have run out has nobody left
/// to show it (the settings are going): the timer ends, and the next pause shown starts
/// another.
async fn keep_time(shared: Arc<Shared>) {
    loop {
        let until = {
            let mut inner = crate::panic::lock(&shared.inner);
            match inner.shown {
                Some(until) if until > 0 => until,
                // Under the lock: a pause shown after this finds no timer and starts one.
                _ => {
                    inner.timer = None;
                    return;
                }
            }
        };
        let now = shared.clock.now();
        if until > now {
            shared.sleep_until(until.min(now.saturating_add(LOOK))).await;
            continue;
        }
        (shared.over)();
        let mut inner = crate::panic::lock(&shared.inner);
        if inner.shown == Some(until) && until <= shared.clock.now() {
            inner.timer = None;
            return;
        }
    }
}

impl Shared {
    /// Sleeps until the clock reads `at`, or until another pause is shown.
    async fn sleep_until(&self, at: i64) {
        tokio::select! {
            () = self.clock.sleep_until(at) => {}
            () = self.changed.notified() => {}
        }
    }
}

#[cfg(test)]
mod tests;
