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
fn a_rename_between_two_roots_is_copied_by_the_program_and_of_a_shortcut_refused() {
    let (one, other) = (ListingRoot::Shortcut(LocalItemId::new(7)), ListingRoot::Shortcut(LocalItemId::new(8)));
    let drive = ListingRoot::Drive;
    for (source, target) in [(drive, drive), (one, one)] {
        for renamed in [RenamedItem::DirectoryOrFile, RenamedItem::DirectoryWithShortcut, RenamedItem::Shortcut] {
            assert_eq!(decide_rename_across(renamed, source, target), RenameAcross::Within, "{renamed:?}, {source:?} to {target:?}");
        }
    }
    for (source, target) in [(drive, one), (one, drive), (one, other)] {
        assert_eq!(decide_rename_across(RenamedItem::DirectoryOrFile, source, target), RenameAcross::CopiedByProgram, "{source:?} to {target:?}");
        assert_eq!(decide_rename_across(RenamedItem::Shortcut, source, target), RenameAcross::Refused, "{source:?} to {target:?}");
    }
}

#[test]
fn a_directory_of_the_accounts_that_holds_a_shortcut_is_refused_into_a_shared_folder_alone() {
    let (one, other) = (ListingRoot::Shortcut(LocalItemId::new(7)), ListingRoot::Shortcut(LocalItemId::new(8)));
    assert_eq!(decide_rename_across(RenamedItem::DirectoryWithShortcut, ListingRoot::Drive, one), RenameAcross::Refused);
    for (source, target) in [(one, ListingRoot::Drive), (one, other)] {
        assert_eq!(decide_rename_across(RenamedItem::DirectoryWithShortcut, source, target), RenameAcross::CopiedByProgram, "{source:?} to {target:?}");
    }
}
