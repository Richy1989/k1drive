//! Which events are written ([`LogFilter`]): our programs' default filter, or `RUST_LOG`'s, read
//! from the variable's value alone; `init` reads the variable.
//!
//! **The default**, [`DEFAULT`], takes every crate of ours at `info` (a target is matched as a
//! prefix: `k1drive` is `k1drived`, `k1drive_onedrive`, the window's `k1drive`), fuser at `info` for
//! its lines of a mount, and every other library's warnings and errors alone.
//!
//! **Always on**, whatever `RUST_LOG` says: the panic's line (target `k1drive_panic`) and the
//! account's span (`account_label`). `EnvFilter` turns off a target that no directive names, so
//! `RUST_LOG=k1drive_onedrive=debug` alone would drop them, and its lines would name no account.
//!
//! **Tested without the rest:**
// test: an_unset_rust_log_gives_the_default
// test: a_rust_log_that_parses_gives_its_directives
// test: an_unreadable_rust_log_gives_the_default_and_why
// test: the_default_takes_ours_and_fusers_at_info_and_the_rest_at_warn

use std::ffi::OsStr;

use tracing_subscriber::EnvFilter;

/// The filter when `RUST_LOG` gives none.
pub const DEFAULT: &str = "warn,k1drive=info,fuser=info";

/// The directives added to every filter, last, so that they win over one of `RUST_LOG`'s for the
/// same target.
const ALWAYS: &str = "k1drive_panic=error,k1drive_account=error";

/// What `RUST_LOG` gives.
#[derive(Debug, PartialEq, Eq)]
pub enum LogFilter {
    /// Unset, or empty: [`DEFAULT`].
    Default,
    /// Its directives, every one of which parses.
    Given(String),
    /// Not text, or a directive that does not parse: [`DEFAULT`], and why, for a warning.
    Unreadable(String),
}

impl LogFilter {
    /// What `rust_log`, the value of `RUST_LOG`, gives.
    pub fn of(rust_log: Option<&OsStr>) -> Self {
        let Some(rust_log) = rust_log else { return Self::Default };
        let Some(directives) = rust_log.to_str() else { return Self::Unreadable("it is not text".into()) };
        if directives.trim().is_empty() {
            return Self::Default;
        }
        match EnvFilter::builder().parse(directives) {
            Ok(_) => Self::Given(directives.to_owned()),
            Err(error) => Self::Unreadable(error.to_string()),
        }
    }

    /// The filter, with the directives that are always on.
    pub fn env_filter(&self) -> EnvFilter {
        let directives = match self {
            Self::Given(directives) => directives,
            Self::Default | Self::Unreadable(_) => DEFAULT,
        };
        // Each directive parses: `of` checked `RUST_LOG`'s, and the others are ours.
        EnvFilter::builder().parse_lossy(format!("{directives},{ALWAYS}"))
    }
}

#[cfg(test)]
mod tests;
