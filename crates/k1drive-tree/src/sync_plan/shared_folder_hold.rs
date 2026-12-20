//! What holds back what is sent of the items of a folder shared with the account
//! (`docs/design/shared-folders.md` §3.5, §3.6, §3.9): one hold per folder, said by the
//! daemon of the folder's rights and troubles, or by the store of its first listing. Asked of
//! every item of that cloud file system (`Item::cloud_file_system`); the shortcut's own row is
//! of the account's, and nothing of the folder holds it.
//!
//! **State owned:** none: a value of the plan's input, and the decision of what it holds.
//!
//! **Tested without the rest:**
// test: a_hold_of_the_folder_holds_everything_sent_into_it
// test: a_folder_that_cannot_be_read_is_not_listed
// test: what_a_folder_not_listed_to_its_end_has_is_not_known

use k1drive_reason::Reason;

use super::sending_obstacle::SendingObstacle;

/// What holds back what is sent of the items of one shared folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SharedFolderHold {
    /// The folder is shared to view only: nothing is sent until the owner gives Edit back.
    ReadOnly,
    /// The folder cannot be read: the owner deleted it or stopped sharing it.
    Unreachable,
    /// A work or school account has not allowed access to files shared with it.
    NotGranted,
    /// The owner's drive does not list the folder's changes.
    ChangesNotListed,
    /// The folder's first listing has not ended: what it holds is not known yet, and a name
    /// sent into it may be taken there. Said by the store: the folder has no change cursor.
    FirstListingNotEnded,
}

impl SharedFolderHold {
    /// Whether the folder can be listed: a full listing of one that cannot may never end, and
    /// nothing waits for it.
    pub fn lets_it_be_listed(self) -> bool {
        match self {
            Self::ReadOnly | Self::FirstListingNotEnded => true,
            Self::Unreachable | Self::NotGranted | Self::ChangesNotListed => false,
        }
    }

    /// Whether the rows say all that the folder has. Where they do not, an item they say the cloud
    /// does not have may be in it still, and waits: nothing of it is taken away here, and it is not
    /// sent as new, also while the owner does not let the folder be read.
    pub(crate) fn is_folder_listed(self) -> bool {
        match self {
            Self::ReadOnly => true,
            Self::FirstListingNotEnded | Self::Unreachable | Self::NotGranted | Self::ChangesNotListed => false,
        }
    }
}

/// What `hold` answers for whatever is sent into the folder.
pub(crate) fn decide_shared_folder_obstacle(hold: SharedFolderHold) -> SendingObstacle {
    match hold {
        SharedFolderHold::ReadOnly => SendingObstacle::SharedFolderHeld(Reason::SharedReadOnly),
        SharedFolderHold::NotGranted => SendingObstacle::SharedFolderHeld(Reason::NotGranted),
        // What the folder holds cannot be read: as a folder that is not in the cloud.
        SharedFolderHold::Unreachable | SharedFolderHold::ChangesNotListed => SendingObstacle::SharedFolderHeld(Reason::Parent),
        SharedFolderHold::FirstListingNotEnded => SendingObstacle::SharedFolderNotListed,
    }
}

#[cfg(test)]
mod tests;
