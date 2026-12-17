//! Not a layer: the start of a task or a thread, in the span of whoever starts it. A new task or
//! thread starts in no span unless it is handed one, and its lines would name no account; every
//! start in `k1drived` goes through here (`scripts/check-structure.sh`, rule 9), so the account's
//! work stays in the account's span (`k1drive_logging::account_span`) wherever it runs.
//!
//! **Tested without the rest**, with a subscriber set for the process (`tests/account_log.rs`):
// test: every_start_hands_on_the_span_it_is_made_in

use std::future::Future;

use tokio::runtime::Handle;
use tokio::task::{AbortHandle, JoinHandle, JoinSet};
use tracing::{Instrument, Span};

/// `future` as a task of the runtime the caller runs on (`tokio::spawn`).
pub fn task<F>(future: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    tokio::spawn(future.in_current_span())
}

/// `future` as a task of `runtime`, for a caller that is not on it.
pub fn task_on<F>(runtime: &Handle, future: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    runtime.spawn(future.in_current_span())
}

/// `future` as a task of `tasks`.
pub fn task_in<T, F>(tasks: &mut JoinSet<T>, future: F) -> AbortHandle
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    tasks.spawn(future.in_current_span())
}

/// `job` on the runtime's threads for blocking work (`tokio::task::spawn_blocking`).
pub fn blocking<F, R>(job: F) -> JoinHandle<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let span = Span::current();
    tokio::task::spawn_blocking(move || span.in_scope(job))
}

/// `job` on a thread of its own, made by `thread`.
pub fn thread<F, T>(thread: std::thread::Builder, job: F) -> std::io::Result<std::thread::JoinHandle<T>>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    let span = Span::current();
    thread.spawn(move || span.in_scope(job))
}

/// `job` on a thread of `scope`'s.
pub fn scoped_thread<'scope, F, T>(scope: &'scope std::thread::Scope<'scope, '_>, job: F) -> std::thread::ScopedJoinHandle<'scope, T>
where
    F: FnOnce() -> T + Send + 'scope,
    T: Send + 'scope,
{
    let span = Span::current();
    scope.spawn(move || span.in_scope(job))
}
