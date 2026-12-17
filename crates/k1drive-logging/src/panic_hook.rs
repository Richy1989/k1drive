//! A panic written to the log ([`set_panic_hook`]): one event at `error`, target `k1drive_panic`, in
//! place of std's print to the standard error, whose lines the journal would take as entries of
//! their own at `info`.
//!
//! The hook runs on the thread that panics, so its line is in that thread's spans like any other.
//! A place that catches the panic and goes on writes its own line too: the hook's says where it
//! happened, the place's what stops because of it.
//!
//! **Tested without the rest**, in a test binary of its own (`tests/panic_hook.rs`), since a hook is
//! the process's:
// test: a_panic_is_one_line_at_error_and_without_the_log_goes_to_the_hook_before
//
// And the variable that asks for the backtrace, alone:
// test: the_backtrace_is_asked_by_rust_backtrace_alone

use std::backtrace::Backtrace;
use std::ffi::OsStr;

/// The panic hook of the process, from now on: the panic's thread, place and message, and its
/// backtrace when `RUST_BACKTRACE` asks for one, whatever `RUST_LIB_BACKTRACE` says, as std's
/// hook does, as one event. Should that event be off all the same, the hook it replaced is
/// called. Set by [`init`](crate::init).
pub fn set_panic_hook() {
    let replaced = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        if !tracing::enabled!(target: "k1drive_panic", tracing::Level::ERROR) {
            replaced(panic);
            return;
        }
        let thread = std::thread::current();
        let thread = thread.name().unwrap_or("<unnamed>");
        let place = panic.location().map_or_else(|| "an unknown place".to_owned(), ToString::to_string);
        let message = panic.payload_as_str().unwrap_or("no message");
        match is_backtrace_asked(std::env::var_os("RUST_BACKTRACE").as_deref()).then(Backtrace::force_capture) {
            Some(backtrace) => tracing::error!(target: "k1drive_panic", "thread '{thread}' panicked at {place}: {message}\n{backtrace}"),
            None => tracing::error!(target: "k1drive_panic", "thread '{thread}' panicked at {place}: {message}; RUST_BACKTRACE=1 shows its backtrace"),
        }
    }));
}

/// Whether `RUST_BACKTRACE`, as `value`, asks for a panic's backtrace: set, and not `0`, as std
/// reads it.
fn is_backtrace_asked(value: Option<&OsStr>) -> bool {
    value.is_some_and(|value| value != "0")
}

#[cfg(test)]
mod tests;
