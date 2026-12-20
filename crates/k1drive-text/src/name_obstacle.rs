//! Why a name cannot be given here: the sentences of every `NameObstacle`, the detail of the activity
//! log's `name-taken-in-onedrive` event. The same for every client. They stand alone, after the
//! client's own "can't be used here".
//!
//! In the account's own files they say to rename the item that holds the name in the cloud. In a
//! folder shared with the account they do not: there, that renames the owner's item for everyone.
//!
//! The places of a sentence: `{service}`, the name of the account's service; `{reason}`, why the
//! folder does not show the item under that name ([`skipped::text`]).

use k1drive_cloud::CloudService;
use k1drive_dbus::NameObstacle;

use crate::{fill, skipped};

/// The sentences of what holds a name in an account of `service`, as the daemon sends it.
pub fn text(code: &str, service: CloudService) -> String {
    let (sentences, reason) = match NameObstacle::parse(code) {
        NameObstacle::OwnItem { reason } => ("{service} has an item of this name, not shown under it in the folder. {reason} Rename it in {service} to use the name.", reason),
        NameObstacle::OwnersItem { reason } => ("The owner has an item of this name, not shown under it in the folder. {reason} Renaming it in {service} renames it for everyone.", reason),
    };
    fill(sentences, &[("reason", skipped::text(&reason)), ("service", service.name())])
}

#[cfg(test)]
mod tests;
