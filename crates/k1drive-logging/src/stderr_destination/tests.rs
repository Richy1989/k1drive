use std::ffi::OsStr;

use super::{stderr_destination, DeviceAndInode, StderrDestination};

/// The daemon's standard error on his machine: the journal's stream of its unit.
const STREAM: DeviceAndInode = DeviceAndInode { device: 12, inode: 6_331_708 };

#[test]
fn the_journals_stream_is_the_journal() {
    let destination = stderr_destination(Some(OsStr::new("12:6331708")), Some(STREAM), false);
    assert_eq!(destination, StderrDestination::Journal);
}

#[test]
fn a_variable_of_another_stream_is_not_the_journal() {
    // A shell in a terminal emulator: the variable is the emulator's unit's, its standard error
    // the terminal.
    let terminal = DeviceAndInode { device: 25, inode: 4 };
    let destination = stderr_destination(Some(OsStr::new("12:32958")), Some(terminal), true);
    assert_eq!(destination, StderrDestination::Terminal);
    let destination = stderr_destination(Some(OsStr::new("12:32958")), Some(STREAM), false);
    assert_eq!(destination, StderrDestination::Other);
}

#[test]
fn no_variable_is_not_the_journal() {
    assert_eq!(stderr_destination(None, Some(STREAM), false), StderrDestination::Other);
    assert_eq!(stderr_destination(Some(OsStr::new("")), Some(STREAM), false), StderrDestination::Other);
    assert_eq!(stderr_destination(Some(OsStr::new("12:6331708")), None, false), StderrDestination::Other);
}

#[test]
fn a_terminal_is_a_terminal() {
    let terminal = DeviceAndInode { device: 25, inode: 4 };
    assert_eq!(stderr_destination(None, Some(terminal), true), StderrDestination::Terminal);
}

#[test]
fn a_file_is_other() {
    let file = DeviceAndInode { device: 66_306, inode: 1_048_577 };
    assert_eq!(stderr_destination(None, Some(file), false), StderrDestination::Other);
}
