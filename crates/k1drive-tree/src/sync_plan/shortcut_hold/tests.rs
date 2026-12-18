use k1drive_reason::Reason;

use super::*;

const EVERY_SENT_PART: [SentPart; 5] = [SentPart::NewDirectory, SentPart::NewFile, SentPart::Content, SentPart::Place, SentPart::Removal];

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
        for sent_part in EVERY_SENT_PART {
            assert_eq!(find_shortcut_obstacle(hold, sent_part, 500), Some(obstacle.clone()), "{hold:?}, {sent_part:?}");
        }
    }
}

#[test]
fn a_removal_made_a_moment_ago_holds_the_removals_alone_until_its_time() {
    let hold = ShortcutHold::RemovalsQuiet { until: 502 };
    for sent_part in EVERY_SENT_PART {
        let expected = (sent_part == SentPart::Removal).then_some(SendingObstacle::QuietTime { until: 502 });
        assert_eq!(find_shortcut_obstacle(hold, sent_part, 500), expected, "{sent_part:?}");
        assert_eq!(find_shortcut_obstacle(hold, sent_part, 502), None, "{sent_part:?}: the time has come");
    }
}
