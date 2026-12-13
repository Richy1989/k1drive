use std::fs;
use std::os::unix::fs::PermissionsExt;

use crate::mount::item_fixture::ItemFixture;

#[test]
fn the_rows_a_check_left_are_answered_as_items() {
    let fixture = ItemFixture::new();
    let locked = fixture.make_own_directory("locked");
    fixture.make_own_file("locked/inside.txt", b"inside");
    let free = fixture.make_own_file("free.txt", b"free");
    fs::set_permissions(fixture.disk_path("locked"), fs::Permissions::from_mode(0o000)).unwrap();

    let findings = fixture.run_start_check();
    fs::set_permissions(fixture.disk_path("locked"), fs::Permissions::from_mode(0o755)).unwrap();

    assert!(findings.held_items.contains(&locked.local_item_id), "the row of the directory that could not be read is held: {findings:?}");
    assert!(!findings.held_items.contains(&free.local_item_id), "a row beside it is not");
    assert!(findings.has_unread_part);
    assert!(findings.unresolved_path_count >= 1);
    assert!(fixture.find_item_at("locked/inside.txt").is_some(), "no row below what was not read is changed");
}
