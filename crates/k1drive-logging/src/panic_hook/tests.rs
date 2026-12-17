//! Which value of `RUST_BACKTRACE` asks for a panic's backtrace.

use super::*;

#[test]
fn the_backtrace_is_asked_by_rust_backtrace_alone() {
    let asked = |value: Option<&str>| is_backtrace_asked(value.map(OsStr::new));
    assert!(!asked(None), "unset");
    assert!(!asked(Some("0")));
    for value in ["1", "full", "short"] {
        assert!(asked(Some(value)), "{value}");
    }
}
