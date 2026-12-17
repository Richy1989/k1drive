//! The line an event is written as ([`LineFormat`]), on the standard error, by every program of
//! ours that logs:
//!
//! ```text
//! <4>WARN [kartas39] k1drive_cloud::transfer_pool: transfer pool throttled: 8 -> 4
//! 2026-12-16T21:12:28.571559Z WARN [kartas39] k1drive_cloud::transfer_pool: transfer pool throttled: 8 -> 4
//! ```
//!
//! The level word, the account's label in brackets when the event is in an account's span
//! (`account_label`), the target and the message with the event's fields (` name=value`),
//! always; then, by the [`StderrDestination`]:
//! - **the journal's stream**: first the level's priority, `<N>`, which journald reads
//!   (`SyslogLevelPrefix=`), so that `journalctl -p warning` lists the warnings; no time, since the
//!   journal keeps its own; no colour;
//! - **elsewhere**: first the time, since a terminal, a file or a container's log has none of
//!   its own; colour only on a terminal, when the writer asks for it.
//!
//! **One line an event.** journald makes an entry of each line, so a newline in the message or in
//! a field is written as `⏎`, and every other control character escaped (`\u{1b}`): a
//! backtrace stays one entry at its priority, and no colour code of a library's message reaches the
//! journal, which would keep the entry's `MESSAGE` as bytes.
//!
//! An event of the `log` crate (fuser's) is written with the target it names, and without the
//! `log.*` fields `tracing-log` adds.
//!
//! **Not native entries.** `tracing-journald` sends an event's message alone as `MESSAGE` and the
//! fields of its spans as fields of their own, so the account's label cannot be in the text a
//! person reads: tokio-rs/tracing#2348 (<https://github.com/tokio-rs/tracing/issues/2348>). A line
//! on the stream needs neither that crate nor the journal's protocol.
//!
//! **Tested without the rest:**
// test: the_journals_line_starts_with_its_priority
// test: elsewhere_the_line_starts_with_the_time
// test: the_fields_follow_the_message
// test: a_newline_and_a_control_character_stay_on_the_line
// test: a_log_event_is_written_with_its_own_target
// test: a_terminal_line_is_coloured
// test: a_line_in_the_accounts_span_names_its_label
// test: a_label_recorded_again_is_the_one_named

use std::fmt::{self, Write as _};

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_log::NormalizeEvent;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::{FormatTime, SystemTime};
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields};
use tracing_subscriber::registry::LookupSpan;

use crate::account_label::AccountLabel;
use crate::stderr_destination::StderrDestination;

/// The line of every event, for one destination of the standard error.
#[derive(Debug, Clone, Copy)]
pub struct LineFormat {
    destination: StderrDestination,
}

impl LineFormat {
    pub fn new(destination: StderrDestination) -> Self {
        Self { destination }
    }
}

impl<S, N> FormatEvent<S, N> for LineFormat
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(&self, context: &FmtContext<'_, S, N>, mut writer: Writer<'_>, event: &Event<'_>) -> fmt::Result {
        let normalized = event.normalized_metadata();
        let metadata = normalized.as_ref().unwrap_or_else(|| event.metadata());
        let level = *metadata.level();
        let colour = writer.has_ansi_escapes();
        match self.destination {
            StderrDestination::Journal => write!(writer, "<{}>", journal_priority(level))?,
            StderrDestination::Terminal | StderrDestination::Other => {
                start_colour(&mut writer, colour, DIM)?;
                SystemTime.format_time(&mut writer)?;
                end_colour(&mut writer, colour)?;
                writer.write_char(' ')?;
            }
        }
        start_colour(&mut writer, colour, level_colour(level))?;
        writer.write_str(level.as_str())?;
        end_colour(&mut writer, colour)?;
        writer.write_char(' ')?;
        // The nearest account's span the event is in.
        let label = context.event_scope().and_then(|mut scope| scope.find_map(|span| span.extensions().get::<AccountLabel>().cloned()));
        if let Some(AccountLabel(label)) = label {
            let mut written = String::new();
            let _ = write!(OneLine(&mut written), "{label}");
            write!(writer, "[{written}] ")?;
        }
        start_colour(&mut writer, colour, DIM)?;
        write!(writer, "{}:", metadata.target())?;
        end_colour(&mut writer, colour)?;
        let mut text = EventText::default();
        event.record(&mut text);
        writeln!(writer, " {}", text.line())
    }
}

/// The priority journald gives a line that starts with it, `syslog(3)`'s.
fn journal_priority(level: Level) -> u8 {
    match level {
        Level::ERROR => 3,
        Level::WARN => 4,
        Level::INFO => 6,
        Level::DEBUG | Level::TRACE => 7,
    }
}

const DIM: &str = "\x1b[2m";

fn level_colour(level: Level) -> &'static str {
    match level {
        Level::ERROR => "\x1b[31m",
        Level::WARN => "\x1b[33m",
        Level::INFO => "\x1b[32m",
        Level::DEBUG => "\x1b[34m",
        Level::TRACE => "\x1b[35m",
    }
}

fn start_colour(writer: &mut Writer<'_>, colour: bool, code: &str) -> fmt::Result {
    if colour {
        writer.write_str(code)?;
    }
    Ok(())
}

fn end_colour(writer: &mut Writer<'_>, colour: bool) -> fmt::Result {
    if colour {
        writer.write_str("\x1b[0m")?;
    }
    Ok(())
}

/// An event's message and fields, each already kept to one line.
#[derive(Default)]
struct EventText {
    message: String,
    /// ` name=value` for each field but the message, in their order.
    fields: String,
}

impl EventText {
    /// The message, then the fields; no space before the fields of an event without a message.
    fn line(&self) -> String {
        let fields = if self.message.is_empty() { self.fields.trim_start() } else { &self.fields };
        format!("{}{fields}", self.message)
    }
}

impl Visit for EventText {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            // Written to a `String`, which never fails.
            let _ = write!(OneLine(&mut self.message), "{value}");
        } else {
            self.record_debug(field, &value);
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        match field.name() {
            // A message is `format_args!`, whose `Debug` is its text.
            "message" => {
                let _ = write!(OneLine(&mut self.message), "{value:?}");
            }
            // What `tracing-log` adds to a `log` event: its target is the line's already.
            name if name.starts_with("log.") => {}
            name => {
                let _ = write!(self.fields, " {}=", name.trim_start_matches("r#"));
                let _ = write!(OneLine(&mut self.fields), "{value:?}");
            }
        }
    }
}

/// A `String` that takes text as one line: a newline as `⏎`, every other control character escaped.
struct OneLine<'a>(&'a mut String);

impl fmt::Write for OneLine<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for character in text.chars() {
            match character {
                '\n' => self.0.push('⏎'),
                character if character.is_control() => self.0.extend(character.escape_default()),
                character => self.0.push(character),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
