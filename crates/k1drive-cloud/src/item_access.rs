//! What the signed-in person may do with an item of another person's drive: a shared folder's
//! rights and whose folder it is, as the service answers them ([`ItemShare`],
//! `docs/design/shared-folders.md` §3.6).
//!
//! **State owned:** none; a value the implementation makes of an answer.
//!
//! **Tested without the rest:** nothing to test: no function decides here.

/// A shared item as the signed-in person is shown it: what they may do with it, and the name of
/// its owner, when the answer gives one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemShare {
    pub access: ItemAccess,
    pub owner: Option<String>,
}

/// What the signed-in person may do with an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemAccess {
    /// Change it and what is in it.
    Write,
    /// Read it only.
    Read,
    /// The answer names no right of the person's: a share by a link anyone may open. A write's
    /// own answer tells.
    Unknown,
}

impl ItemAccess {
    /// Its word on the bus (`Folder.SharedFolders`).
    pub fn as_str(self) -> &'static str {
        match self {
            ItemAccess::Write => "write",
            ItemAccess::Read => "read",
            ItemAccess::Unknown => "unknown",
        }
    }
}
