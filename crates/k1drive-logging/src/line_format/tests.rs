use std::io;
use std::sync::{Arc, Mutex};

use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;

use super::LineFormat;
use crate::account_label::{account_span, AccountLabels};
use crate::stderr_destination::StderrDestination;

/// What the lines were written into.
#[derive(Clone, Default)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl io::Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Buffer {
    type Writer = Buffer;

    fn make_writer(&'a self) -> Buffer {
        self.clone()
    }
}

/// The lines `write` makes, written for `destination`, coloured when `colour`.
fn lines(destination: StderrDestination, colour: bool, write: impl FnOnce()) -> Vec<String> {
    let buffer = Buffer::default();
    let layer = tracing_subscriber::fmt::layer().event_format(LineFormat::new(destination)).with_writer(buffer.clone()).with_ansi(colour);
    tracing::subscriber::with_default(tracing_subscriber::registry().with(AccountLabels).with(layer), write);
    let written = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    written.lines().map(str::to_owned).collect()
}

#[test]
fn the_journals_line_starts_with_its_priority() {
    let lines = lines(StderrDestination::Journal, false, || {
        tracing::error!(target: "k1drived::daemon", "the store cannot be opened");
        tracing::warn!(target: "k1drived::daemon", "the cloud throttles");
        tracing::info!(target: "k1drived::daemon", "k1drived ready");
        tracing::debug!(target: "k1drived::daemon", "a range read");
        tracing::trace!(target: "k1drived::daemon", "a step");
    });
    assert_eq!(
        lines,
        [
            "<3>ERROR k1drived::daemon: the store cannot be opened",
            "<4>WARN k1drived::daemon: the cloud throttles",
            "<6>INFO k1drived::daemon: k1drived ready",
            "<7>DEBUG k1drived::daemon: a range read",
            "<7>TRACE k1drived::daemon: a step",
        ]
    );
}

#[test]
fn elsewhere_the_line_starts_with_the_time() {
    let lines = lines(StderrDestination::Other, false, || tracing::warn!(target: "k1drived::daemon", "the cloud throttles"));
    let [line] = lines.as_slice() else { panic!("one line: {lines:?}") };
    let (time, rest) = line.split_once(' ').unwrap();
    // RFC 3339, in UTC, to the microsecond: `2026-12-16T21:12:28.571559Z`.
    assert_eq!(time.len(), 27, "{time}");
    assert_eq!(time.as_bytes()[10], b'T', "{time}");
    assert!(time.ends_with('Z'), "{time}");
    assert_eq!(rest, "WARN k1drived::daemon: the cloud throttles");
}

#[test]
fn the_fields_follow_the_message() {
    let lines = lines(StderrDestination::Journal, false, || {
        tracing::warn!(target: "k1drive_onedrive::socket", error = %"connection reset", attempt = 2, "the socket failed");
        tracing::info!(target: "k1drive_onedrive::socket", count = 3);
    });
    assert_eq!(
        lines,
        [
            "<4>WARN k1drive_onedrive::socket: the socket failed error=connection reset attempt=2",
            "<6>INFO k1drive_onedrive::socket: count=3",
        ]
    );
}

#[test]
fn a_newline_and_a_control_character_stay_on_the_line() {
    let lines = lines(StderrDestination::Journal, false, || {
        tracing::error!(target: "k1drive_panic", detail = %"one\ntwo", "panicked\nstack backtrace:\n   0: main\t\x1b[31mred");
    });
    assert_eq!(lines, ["<3>ERROR k1drive_panic: panicked⏎stack backtrace:⏎   0: main\\t\\u{1b}[31mred detail=one⏎two"]);
}

#[test]
fn a_log_event_is_written_with_its_own_target() {
    let lines = lines(StderrDestination::Journal, false, || {
        let mountpoint = "/home/a/OneDrive";
        tracing_log::format_trace(
            &log::Record::builder()
                .target("fuser::session")
                .level(log::Level::Info)
                .module_path_static(Some("fuser::session"))
                .file_static(Some("src/session.rs"))
                .line(Some(118))
                .args(format_args!("Mounting {mountpoint}"))
                .build(),
        )
        .unwrap();
    });
    assert_eq!(lines, ["<6>INFO fuser::session: Mounting /home/a/OneDrive"]);
}

#[test]
fn a_terminal_line_is_coloured() {
    let lines = lines(StderrDestination::Terminal, true, || tracing::warn!(target: "k1drived::daemon", "the cloud throttles"));
    let [line] = lines.as_slice() else { panic!("one line: {lines:?}") };
    assert!(line.starts_with("\x1b[2m"), "{line:?}");
    assert!(line.ends_with(" \x1b[33mWARN\x1b[0m \x1b[2mk1drived::daemon:\x1b[0m the cloud throttles"), "{line:?}");
}

#[test]
fn a_line_in_the_accounts_span_names_its_label() {
    let lines = lines(StderrDestination::Journal, false, || {
        tracing::info!(target: "k1drived::daemon", "k1drived ready");
        let account = account_span("kartas39");
        let _account = account.enter();
        tracing::warn!(target: "k1drive_cloud::transfer_pool", "the transfer pool throttled");
        let call = tracing::error_span!("set_label");
        let _call = call.enter();
        tracing::info!(target: "k1drived::account", "a span inside the account's");
    });
    assert_eq!(
        lines,
        [
            "<6>INFO k1drived::daemon: k1drived ready",
            "<4>WARN [kartas39] k1drive_cloud::transfer_pool: the transfer pool throttled",
            "<6>INFO [kartas39] k1drived::account: a span inside the account's",
        ]
    );
}

#[test]
fn a_label_recorded_again_is_the_one_named() {
    let lines = lines(StderrDestination::Other, false, || {
        let account = account_span("Personal");
        account.in_scope(|| tracing::info!(target: "k1drived::account", "before"));
        account.record("label", "Work");
        account.in_scope(|| tracing::info!(target: "k1drived::account", "after"));
    });
    let named: Vec<&str> = lines.iter().map(|line| line.split_once(' ').unwrap().1).collect();
    assert_eq!(named, ["INFO [Personal] k1drived::account: before", "INFO [Work] k1drived::account: after"]);
}
