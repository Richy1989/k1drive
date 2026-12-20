//! What keeps a directory that cannot be removed here: [`RemovalObstacle`], the detail of
//! `ActivityLog`'s `not-removed-here` event.
//!
//! The daemon decides it as it refuses the `rmdir` (`k1drived`'s
//! `mount::item_write_operations::remove`) and sends it as its **code**: a key, and for
//! [`RemovalObstacle::ShownAtShortcut`] the shortcut's path behind it,
//! `shown-at-shortcut: <path>`. A client shows the words `k1drive-text` has for it. A string this
//! build does not know is taken for the owner's items, whose words send nobody to delete the
//! directory.

use std::fmt;

/// What a directory that cannot be removed here holds in the cloud.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemovalObstacle {
    /// The directory is in the account's own files, and holds items the folder cannot show. Its
    /// code is the empty one, which an older version stored of every directory.
    ItemsNotShown,
    /// It is in a folder shared with the account, and holds items of the owner's that the folder
    /// cannot show.
    OwnersItemsNotShown,
    /// It is in a folder shared with the account, and holds a folder that is shown at a shortcut of
    /// its own: the shortcut's full path.
    ShownAtShortcut { shortcut: String },
}

const SHARED: &str = "shared";
const SHOWN_AT_SHORTCUT: &str = "shown-at-shortcut";

impl RemovalObstacle {
    /// What `code` spells ([`fmt::Display`]).
    pub fn parse(code: &str) -> Self {
        if code.is_empty() {
            return Self::ItemsNotShown;
        }
        match code.strip_prefix(SHOWN_AT_SHORTCUT).and_then(|rest| rest.strip_prefix(": ")) {
            Some(shortcut) if !shortcut.is_empty() => Self::ShownAtShortcut { shortcut: shortcut.to_owned() },
            _ => Self::OwnersItemsNotShown,
        }
    }
}

/// The code as it is sent.
impl fmt::Display for RemovalObstacle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ItemsNotShown => Ok(()),
            Self::OwnersItemsNotShown => f.write_str(SHARED),
            Self::ShownAtShortcut { shortcut } => write!(f, "{SHOWN_AT_SHORTCUT}: {shortcut}"),
        }
    }
}

#[cfg(test)]
mod tests;
