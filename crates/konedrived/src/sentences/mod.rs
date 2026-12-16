//! Every sentence the daemon says to a person about what is wrong, in one place: each case
//! of trouble is a type of the layer that keeps it, and its sentence is here, as its
//! `Display`. Nothing else in the daemon writes such a sentence; a lower layer that logs a
//! case, or joins cases into `LastError`, says it through `Display`.
//!
//! A layer of its own, after `daemon` and before `dbus`: it sees every type of trouble,
//! and the bus takes its sentences from it.
//!
//! - `account_sentences` — an account's sign-in, its switch to read-write, and why it runs
//!   read-only;
//! - `config_sentences` — `config.toml` and the accounts in it;
//! - `status_sentences` — a folder's trouble, and what holds its uploads and downloads.
//!
//! A case whose sentence names the account's service — Microsoft or Google, OneDrive or Google
//! Drive (`docs/design/google-drive.md` §7.7) — is said for that service, by
//! [`ForService`](crate::cloud_service::ForService), whose `said` is the `Display`: a trait
//! below every layer, as `Display` is, so that a lower layer says such a case as it says any.

mod account_sentences;
mod config_sentences;
mod status_sentences;
