use super::*;
use crate::item_store::tests::listed_drive::{listed_shortcut, store_with_listed_root, write_listing_of_changes};
use crate::item_store::tests::shown_items::bound;

#[test]
fn a_shortcuts_listing_keys_go_with_its_target() {
    let mut store = store_with_listed_root();
    write_listing_of_changes(&mut store, &[listed_shortcut("S", "R", "s", "T"), listed_shortcut("U", "R", "u", "T2")]);
    let (first, second) = (bound(&mut store, "S").local_item_id, bound(&mut store, "U").local_item_id);
    let (first_root, second_root) = (ListingRoot::Shortcut(first), ListingRoot::Shortcut(second));
    let conn = &store.conn;
    for root in [first_root, second_root] {
        set(conn, root, meta::CHANGE_CURSOR, Some("cursor")).unwrap();
        set(conn, root, meta::LISTING_UNDER_WAY, Some(&format!("{root:?}"))).unwrap();
    }
    assert_eq!(get(conn, first_root, meta::CHANGE_CURSOR).unwrap().as_deref(), Some("cursor"));
    assert_eq!(get(conn, ListingRoot::Drive, meta::CHANGE_CURSOR).unwrap().as_deref(), Some("link"), "the drive's are `meta`'s");
    assert_eq!(find_with(conn, meta::LISTING_UNDER_WAY, &format!("{second_root:?}")).unwrap(), Some(second));
    assert_eq!(list_of_key(conn, meta::CHANGE_CURSOR).unwrap(), [(first, "cursor".to_owned()), (second, "cursor".to_owned())]);
    set(conn, first_root, meta::LISTING_UNDER_WAY, None).unwrap();
    assert_eq!(get(conn, first_root, meta::LISTING_UNDER_WAY).unwrap(), None);

    // A row that changes but its target keeps its keys; one whose target changes or goes has none.
    conn.execute("UPDATE items SET cloud_name = 'renamed' WHERE local_item_id = ?1", [first.as_i64()]).unwrap();
    assert_eq!(get(conn, first_root, meta::CHANGE_CURSOR).unwrap().as_deref(), Some("cursor"));
    conn.execute("UPDATE items SET target_item_id = 'T3' WHERE local_item_id = ?1", [first.as_i64()]).unwrap();
    assert_eq!(list_of_key(conn, meta::CHANGE_CURSOR).unwrap(), [(second, "cursor".to_owned())]);
    // A row that goes takes its keys.
    conn.execute("DELETE FROM items WHERE local_item_id = ?1", [second.as_i64()]).unwrap();
    assert_eq!(list_of_key(conn, meta::CHANGE_CURSOR).unwrap(), Vec::new());
    assert_eq!(list_of_key(conn, meta::LISTING_UNDER_WAY).unwrap(), Vec::new());
}
