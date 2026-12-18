//! k1drived: the K1Drive user daemon.

pub mod config;
pub mod account;
pub(crate) mod folder;
pub mod conditions;
pub mod status;
pub(crate) mod content_source;
pub(crate) mod local;
pub(crate) mod sync_parts;
pub mod mount;
pub(crate) mod folder_steps;
pub(crate) mod cloud_steps;
pub(crate) mod listing;
pub mod desktop;
pub(crate) mod sync_plan_task;
pub(crate) mod sync_tasks;
pub mod upload_queue;
pub mod account_folder;
pub mod daemon;
pub(crate) mod sentences;
pub mod dbus;

/// Not a layer: the wall clock, read in one place.
pub(crate) mod clock;

/// Not a layer: the cloud services built into the program, and the trait a sentence in a
/// service's words is said by, which every layer may name.
pub mod cloud_service;
/// Not a layer: the drives one folder sends requests to, which every layer that asks the cloud
/// names.
pub(crate) mod cloud_drives;

/// Not a layer: what a caught panic said, and a lock taken after one.
pub mod panic;
/// Not a layer: the start of a task or a thread, in the span of whoever starts it.
pub mod task_start;

/// A fake OneDrive on wiremock: the tests of every area that talks to OneDrive, and the VM
/// suite (`fault-injection`).
#[cfg(any(test, feature = "fault-injection"))]
#[path = "tests/fake_onedrive/mod.rs"]
pub mod fake_onedrive;

/// A fake Google Drive on wiremock: the tests of Google Drive's cases, and the VM suite
/// (`fault-injection`).
#[cfg(any(test, feature = "fault-injection"))]
#[path = "tests/fake_google_drive/mod.rs"]
pub mod fake_google_drive;
