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
// test: a_removal_made_a_moment_ago_holds_the_removals_alone_until_its_time

use k1drive_reason::Reason;

use super::sending_obstacle::{SendingObstacle, SentPart};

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
    /// A removal was made in the folder a moment ago: a removal in it waits until `until`, in
    /// Unix seconds, so that the removal of the whole folder reaches the shortcut first.
    RemovalsQuiet { until: i64 },
}

/// What `hold` keeps of sending `sent_part` at `now`; `None` when it keeps nothing.
pub(crate) fn find_shortcut_obstacle(hold: ShortcutHold, sent_part: SentPart, now: i64) -> Option<SendingObstacle> {
    match hold {
        ShortcutHold::ReadOnly => Some(SendingObstacle::ShortcutHeld(Reason::SharedReadOnly)),
        ShortcutHold::NotGranted => Some(SendingObstacle::ShortcutHeld(Reason::NotGranted)),
        // What the folder holds cannot be read: as a folder that is not in the cloud.
        ShortcutHold::Unreachable | ShortcutHold::ChangesNotListed => Some(SendingObstacle::ShortcutHeld(Reason::Parent)),
        ShortcutHold::FirstListingNotEnded => Some(SendingObstacle::ShortcutNotListed),
        ShortcutHold::RemovalsQuiet { until } if sent_part == SentPart::Removal && until > now => Some(SendingObstacle::QuietTime { until }),
        ShortcutHold::RemovalsQuiet { .. } => None,
    }
}

#[cfg(test)]
mod tests;
