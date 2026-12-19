use k1drive_reason::Reason;

use super::*;

#[test]
fn a_hold_of_the_folder_holds_everything_sent_into_it() {
    let cases = [
        (ShortcutHold::ReadOnly, SendingObstacle::ShortcutHeld(Reason::SharedReadOnly)),
        (ShortcutHold::NotGranted, SendingObstacle::ShortcutHeld(Reason::NotGranted)),
        (ShortcutHold::Unreachable, SendingObstacle::ShortcutHeld(Reason::Parent)),
        (ShortcutHold::ChangesNotListed, SendingObstacle::ShortcutHeld(Reason::Parent)),
        (ShortcutHold::FirstListingNotEnded, SendingObstacle::ShortcutNotListed),
    ];
    for (hold, obstacle) in cases {
        assert_eq!(decide_shortcut_obstacle(hold), obstacle, "{hold:?}");
    }
}
