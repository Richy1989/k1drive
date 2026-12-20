use super::*;

#[test]
fn what_keeps_a_directory_is_read_back_from_what_it_writes() {
    let at_shortcut = RemovalObstacle::ShownAtShortcut { shortcut: "/home/u/OneDrive/a: b/Inner".to_owned() };
    for (kept_by, code) in [(RemovalObstacle::ItemsNotShown, ""), (RemovalObstacle::OwnersItemsNotShown, "shared"), (at_shortcut, "shown-at-shortcut: /home/u/OneDrive/a: b/Inner")] {
        assert_eq!(kept_by.to_string(), code);
        assert_eq!(RemovalObstacle::parse(code), kept_by, "{code:?}");
    }
}

/// Nobody is sent to delete a directory for a reason this build does not know.
#[test]
fn a_string_it_does_not_know_is_taken_for_the_owners_items() {
    for code in ["something-new", "shown-at-shortcut", "shown-at-shortcut: "] {
        assert_eq!(RemovalObstacle::parse(code), RemovalObstacle::OwnersItemsNotShown, "{code:?}");
    }
}
