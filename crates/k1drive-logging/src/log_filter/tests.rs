use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use tracing::Level;
use tracing_subscriber::layer::SubscriberExt;

use super::LogFilter;

/// Whether `filter` lets through an event of each target and level, in the order given.
fn takes(filter: &LogFilter) -> [bool; 9] {
    let subscriber = tracing_subscriber::registry().with(filter.env_filter());
    tracing::subscriber::with_default(subscriber, || {
        [
            tracing::enabled!(target: "k1drived::daemon", Level::INFO),
            tracing::enabled!(target: "k1drived::daemon", Level::DEBUG),
            tracing::enabled!(target: "k1drive_onedrive::socket", Level::INFO),
            tracing::enabled!(target: "k1drive::program", Level::INFO),
            tracing::enabled!(target: "fuser::session", Level::INFO),
            tracing::enabled!(target: "wgpu_hal::vulkan", Level::INFO),
            tracing::enabled!(target: "wgpu_core::device", Level::WARN),
            tracing::enabled!(target: "k1drive_panic", Level::ERROR),
            tracing::span_enabled!(target: "k1drive_account", Level::ERROR),
        ]
    })
}

#[test]
fn an_unset_rust_log_gives_the_default() {
    assert_eq!(LogFilter::of(None), LogFilter::Default);
    assert_eq!(LogFilter::of(Some(OsStr::new(" "))), LogFilter::Default);
}

#[test]
fn a_rust_log_that_parses_gives_its_directives() {
    let filter = LogFilter::of(Some(OsStr::new("k1drive_onedrive=debug,k1drive_panic=off")));
    assert_eq!(filter, LogFilter::Given("k1drive_onedrive=debug,k1drive_panic=off".into()));
    // Only what it names, and the panic's line and the account's span, which it cannot turn off.
    assert_eq!(takes(&filter), [false, false, true, false, false, false, false, true, true]);
}

#[test]
fn an_unreadable_rust_log_gives_the_default_and_why() {
    let LogFilter::Unreadable(why) = LogFilter::of(Some(OsStr::new("k1drived=loud"))) else { panic!("a level that is none") };
    assert!(!why.is_empty());
    let not_text = LogFilter::of(Some(OsStr::from_bytes(b"k1drived=\xff")));
    assert_eq!(not_text, LogFilter::Unreadable("it is not text".into()));
    assert_eq!(takes(&not_text), takes(&LogFilter::Default));
}

#[test]
fn the_default_takes_ours_and_fusers_at_info_and_the_rest_at_warn() {
    assert_eq!(takes(&LogFilter::Default), [true, false, true, true, true, false, true, true, true]);
}
