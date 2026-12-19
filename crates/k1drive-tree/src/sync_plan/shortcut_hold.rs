//! What holds back what is sent of the items of a shared folder, the folder a shortcut points
//! to (`docs/design/shared-folders.md` §3.5, §3.6, §3.9): one hold per shortcut, said by the
//! daemon of the shortcut's rights and troubles, or by the store of its first listing. Asked of
//! every item listed by the shortcut's root (`crate::listing_root`); the shortcut's own row is
//! the account's, and nothing of the shortcut holds it.
//!
//! **State owned:** none: a value of the plan's input, and the decision of what it holds.
//!
//! **Tested without the rest:**
// test: a_hold_of_the_folder_holds_everything_sent_into_it

use k1drive_reason::Reason;

use super::sending_obstacle::SendingObstacle;

/// What holds back what is sent of the items of one shared folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutHold {
    /// The folder is shared to view only: nothing is sent until the owner gives Edit back.
    ReadOnly,
    /// The folder cannot be read: the owner deleted it or stopped sharing it.
    Unreachable,
    /// A work or school account has not allowed access to files shared with it.
    NotGranted,
    /// The owner's drive does not list the folder's changes.
    ChangesNotListed,
    /// The folder's first listing has not ended: what it holds is not known yet, and a name
    /// sent into it may be taken there. Said by the store: the shortcut has no change cursor.
    FirstListingNotEnded,
}

/// What `hold` answers for whatever is sent into the folder.
pub(crate) fn decide_shortcut_obstacle(hold: ShortcutHold) -> SendingObstacle {
    match hold {
        ShortcutHold::ReadOnly => SendingObstacle::ShortcutHeld(Reason::SharedReadOnly),
        ShortcutHold::NotGranted => SendingObstacle::ShortcutHeld(Reason::NotGranted),
        // What the folder holds cannot be read: as a folder that is not in the cloud.
        ShortcutHold::Unreachable | ShortcutHold::ChangesNotListed => SendingObstacle::ShortcutHeld(Reason::Parent),
        ShortcutHold::FirstListingNotEnded => SendingObstacle::ShortcutNotListed,
    }
}

#[cfg(test)]
mod tests;
