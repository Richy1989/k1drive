//! What holds a name that cannot be given here: [`NameObstacle`], the detail of `ActivityLog`'s
//! `name-taken-in-onedrive` event.
//!
//! The daemon decides it as it refuses the make or the rename (`k1drived`'s
//! `mount::item_write_operations`) and sends it as its **code**: the reason the folder does not
//! show the item under that name, as `Folder.Skipped()` spells it, or `onenote`; in a folder shared
//! with the account behind a key, `in-shared-folder: <reason>`. A client shows the words
//! `k1drive-text` has for it. A code behind a key this build does not know is taken for the
//! owner's item, whose words send nobody to rename it.

use std::fmt;

/// The item the cloud has under a name asked for here, which the folder does not show under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameObstacle {
    /// The name is asked for in the account's own files.
    OwnItem { reason: String },
    /// It is asked for in a folder shared with the account, and the item is the owner's.
    OwnersItem { reason: String },
}

const IN_SHARED_FOLDER: &str = "in-shared-folder";
/// What a code's key ends with; a reason has none of it.
const KEY_END: &str = ": ";

impl NameObstacle {
    /// What `code` spells ([`fmt::Display`]).
    pub fn parse(code: &str) -> Self {
        match code.split_once(KEY_END) {
            Some((_, reason)) => Self::OwnersItem { reason: reason.to_owned() },
            None => Self::OwnItem { reason: code.to_owned() },
        }
    }
}

/// The code as it is sent.
impl fmt::Display for NameObstacle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OwnItem { reason } => f.write_str(reason),
            Self::OwnersItem { reason } => write!(f, "{IN_SHARED_FOLDER}{KEY_END}{reason}"),
        }
    }
}

#[cfg(test)]
mod tests;
