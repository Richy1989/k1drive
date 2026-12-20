use super::*;

#[test]
fn what_holds_a_name_is_read_back_from_what_it_writes() {
    let reason = || "unsupported".to_owned();
    for (taken, code) in [(NameObstacle::OwnItem { reason: reason() }, "unsupported"), (NameObstacle::OwnersItem { reason: reason() }, "in-shared-folder: unsupported")] {
        assert_eq!(taken.to_string(), code);
        assert_eq!(NameObstacle::parse(code), taken, "{code:?}");
    }
}

/// Nobody is sent to rename an item for a code this build does not know.
#[test]
fn a_code_behind_a_key_it_does_not_know_is_taken_for_the_owners_item() {
    assert_eq!(NameObstacle::parse("in-a-library: unsupported"), NameObstacle::OwnersItem { reason: "unsupported".to_owned() });
}
