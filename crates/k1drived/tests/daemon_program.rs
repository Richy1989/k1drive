//! The `k1drived` program, run as a process: what it does with its arguments, and how its start's
//! error is written. Its home, its XDG directories and its session bus are a temporary
//! directory's, where no bus listens.

use std::path::Path;
use std::process::{Command, Output};

/// `k1drived` with `arguments`, in `home`.
fn k1drived(home: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_k1drived"))
        .args(arguments)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_RUNTIME_DIR", home)
        .env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={}", home.join("no-bus").display()))
        .env("DBUS_SYSTEM_BUS_ADDRESS", format!("unix:path={}", home.join("no-system-bus").display()))
        .env_remove("JOURNAL_STREAM")
        .env_remove("RUST_LOG")
        .output()
        .expect("k1drived runs")
}

#[test]
fn an_unknown_argument_is_refused_with_the_usage() {
    let home = tempfile::tempdir().unwrap();
    let output = k1drived(home.path(), &["--no-such-option"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert_eq!(String::from_utf8_lossy(&output.stderr), "k1drived: unknown argument --no-such-option\nUsage: k1drived [--version]\n");
}

#[test]
fn a_start_that_fails_is_one_line_at_error() {
    let home = tempfile::tempdir().unwrap();
    let output = k1drived(home.path(), &[]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    let errors: Vec<&str> = stderr.lines().filter(|line| line.contains(" ERROR ")).collect();
    let [error] = errors.as_slice() else { panic!("one line at error: {stderr}") };
    // A file, not the journal's stream: the time first, then the level and the target.
    let (time, line) = error.split_once(' ').unwrap();
    assert!(time.ends_with('Z'), "{error}");
    assert!(line.starts_with("ERROR k1drived: "), "{error}");
    assert!(stderr.lines().all(|line| !line.contains("Error:")), "std's print of a returned error: {stderr}");
}
