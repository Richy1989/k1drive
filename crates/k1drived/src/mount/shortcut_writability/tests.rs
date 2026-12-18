use super::*;

#[test]
fn an_item_below_a_shortcut_that_takes_no_change_is_read_only_and_any_other_as_its_folder() {
    let (viewed, edited) = (LocalItemId::new(7), LocalItemId::new(8));
    let unwritable = BTreeSet::from([viewed]);
    let table = [
        (AccessMode::ReadWrite, ListingRoot::Shortcut(viewed), AccessMode::ReadOnly),
        (AccessMode::ReadOnly, ListingRoot::Shortcut(viewed), AccessMode::ReadOnly),
        (AccessMode::ReadWrite, ListingRoot::Shortcut(edited), AccessMode::ReadWrite),
        (AccessMode::ReadOnly, ListingRoot::Shortcut(edited), AccessMode::ReadOnly),
        (AccessMode::ReadWrite, ListingRoot::Drive, AccessMode::ReadWrite),
        (AccessMode::ReadOnly, ListingRoot::Drive, AccessMode::ReadOnly),
    ];
    for (folder, root, mode) in table {
        assert_eq!(decide_item_writability(folder, root, &unwritable), mode, "{folder:?} {root:?}");
    }
}

#[test]
fn a_rename_between_two_roots_is_across_them() {
    let (one, other) = (ListingRoot::Shortcut(LocalItemId::new(7)), ListingRoot::Shortcut(LocalItemId::new(8)));
    assert!(!is_rename_across_roots(ListingRoot::Drive, ListingRoot::Drive));
    assert!(!is_rename_across_roots(one, one));
    assert!(is_rename_across_roots(ListingRoot::Drive, one));
    assert!(is_rename_across_roots(one, ListingRoot::Drive));
    assert!(is_rename_across_roots(one, other));
}
