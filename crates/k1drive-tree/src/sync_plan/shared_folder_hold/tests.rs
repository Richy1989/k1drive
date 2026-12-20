use k1drive_reason::Reason;

use super::*;

#[test]
fn a_hold_of_the_folder_holds_everything_sent_into_it() {
    let cases = [
        (SharedFolderHold::ReadOnly, SendingObstacle::SharedFolderHeld(Reason::SharedReadOnly)),
        (SharedFolderHold::NotGranted, SendingObstacle::SharedFolderHeld(Reason::NotGranted)),
        (SharedFolderHold::Unreachable, SendingObstacle::SharedFolderHeld(Reason::Parent)),
        (SharedFolderHold::ChangesNotListed, SendingObstacle::SharedFolderHeld(Reason::Parent)),
        (SharedFolderHold::FirstListingNotEnded, SendingObstacle::SharedFolderNotListed),
    ];
    for (hold, obstacle) in cases {
        assert_eq!(decide_shared_folder_obstacle(hold), obstacle, "{hold:?}");
    }
}

#[test]
fn a_folder_that_cannot_be_read_is_not_listed() {
    for (hold, is_listed) in [
        (SharedFolderHold::ReadOnly, true),
        (SharedFolderHold::FirstListingNotEnded, true),
        (SharedFolderHold::Unreachable, false),
        (SharedFolderHold::NotGranted, false),
        (SharedFolderHold::ChangesNotListed, false),
    ] {
        assert_eq!(hold.lets_it_be_listed(), is_listed, "{hold:?}");
    }
}

#[test]
fn what_a_folder_not_listed_to_its_end_has_is_not_known() {
    for (hold, is_listed) in [
        (SharedFolderHold::ReadOnly, true),
        (SharedFolderHold::FirstListingNotEnded, false),
        (SharedFolderHold::Unreachable, false),
        (SharedFolderHold::NotGranted, false),
        (SharedFolderHold::ChangesNotListed, false),
    ] {
        assert_eq!(hold.is_folder_listed(), is_listed, "{hold:?}");
    }
}
