//! Where a program's log lines go, and how they are written: one line an event, on the standard
//! error, for the daemon, the window and the VM suite's service (`docs/design/README.md`, "The
//! log"). Only the programs' crates depend on it.
//!
//! - [`stderr_destination`](mod@stderr_destination): whether the standard error is the journal's stream, a terminal or
//!   anything else;
//! - [`account_label`]: the account's span, whose label names the account in its lines;
//! - [`line_format`]: the line, by that destination: with its priority for the journal, with the
//!   time elsewhere;
//! - [`log_filter`]: which events are written, our default or `RUST_LOG`'s;
//! - [`panic_hook`]: a panic as one line at `error`.
//!
//! [`init`] is the thin step around them: it reads the process's environment and its standard
//! error, and sets the subscriber and the hook.
//!
//! **No test of its own**: no test calls `init`, so no test writes to the real journal.

pub mod account_label;
pub mod line_format;
pub mod log_filter;
pub mod panic_hook;
pub mod stderr_destination;

use std::io::IsTerminal;
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;

use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

pub use account_label::account_span;
pub use panic_hook::set_panic_hook;

use account_label::AccountLabels;
use line_format::LineFormat;
use log_filter::LogFilter;
use stderr_destination::{stderr_destination, DeviceAndInode, StderrDestination};

/// The log of this process, from now on: each event of the filter as a line on the standard
/// error, named by the account whose span it is in, an event of the `log` crate too, and a
/// panic. Called once, first thing after the program's arguments are read; a second call panics.
pub fn init() {
    let stderr = std::io::stderr();
    // `fstat` of a copy of the descriptor: the same device and inode.
    let device_and_inode = stderr
        .as_fd()
        .try_clone_to_owned()
        .and_then(|descriptor| std::fs::File::from(descriptor).metadata())
        .ok()
        .map(|stat| DeviceAndInode { device: stat.dev(), inode: stat.ino() });
    let destination = stderr_destination(std::env::var_os("JOURNAL_STREAM").as_deref(), device_and_inode, stderr.is_terminal());
    let filter = LogFilter::of(std::env::var_os("RUST_LOG").as_deref());
    let lines = tracing_subscriber::fmt::layer().event_format(LineFormat::new(destination)).with_writer(std::io::stderr);
    // A terminal's colour follows `fmt`'s rule: on, unless `NO_COLOR` is set.
    let lines = if destination == StderrDestination::Terminal { lines } else { lines.with_ansi(false) };
    tracing_subscriber::registry().with(filter.env_filter()).with(AccountLabels).with(lines).init();
    set_panic_hook();
    if let LogFilter::Unreadable(why) = &filter {
        tracing::warn!("RUST_LOG cannot be read ({why}): the default filter is taken, {}", log_filter::DEFAULT);
    }
}
