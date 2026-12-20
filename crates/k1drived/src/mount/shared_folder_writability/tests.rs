use super::*;

const OWN: CloudFileSystemId = CloudFileSystemId::OWN;
const ONE: CloudFileSystemId = CloudFileSystemId::new(7);
const OTHER: CloudFileSystemId = CloudFileSystemId::new(8);

#[test]
fn an_item_in_a_shared_folder_that_takes_no_change_is_read_only_and_any_other_as_its_folder() {
    let unwritable = BTreeSet::from([ONE]);
    let table = [
        (AccessMode::ReadWrite, ONE, AccessMode::ReadOnly),
        (AccessMode::ReadOnly, ONE, AccessMode::ReadOnly),
        (AccessMode::ReadWrite, OTHER, AccessMode::ReadWrite),
        (AccessMode::ReadOnly, OTHER, AccessMode::ReadOnly),
        (AccessMode::ReadWrite, OWN, AccessMode::ReadWrite),
        (AccessMode::ReadOnly, OWN, AccessMode::ReadOnly),
    ];
    for (folder, file_system, mode) in table {
        assert_eq!(decide_item_writability(folder, file_system, &unwritable), mode, "{folder:?} {file_system:?}");
    }
}

#[test]
fn a_rename_between_two_file_systems_is_copied_by_the_program_and_of_a_shortcut_refused() {
    for (source, target) in [(OWN, OWN), (ONE, ONE)] {
        for renamed in [RenamedItem::DirectoryOrFile, RenamedItem::DirectoryWithShortcut, RenamedItem::Shortcut] {
            assert_eq!(decide_rename_across(renamed, source, target), RenameAcross::Within, "{renamed:?}, {source:?} to {target:?}");
        }
    }
    for (source, target) in [(OWN, ONE), (ONE, OWN), (ONE, OTHER)] {
        assert_eq!(decide_rename_across(RenamedItem::DirectoryOrFile, source, target), RenameAcross::CopiedByProgram, "{source:?} to {target:?}");
        assert_eq!(decide_rename_across(RenamedItem::Shortcut, source, target), RenameAcross::Refused, "{source:?} to {target:?}");
    }
}

#[test]
fn a_directory_of_the_accounts_that_holds_a_shortcut_is_refused_into_a_shared_folder_alone() {
    assert_eq!(decide_rename_across(RenamedItem::DirectoryWithShortcut, OWN, ONE), RenameAcross::Refused);
    for (source, target) in [(ONE, OWN), (ONE, OTHER)] {
        assert_eq!(decide_rename_across(RenamedItem::DirectoryWithShortcut, source, target), RenameAcross::CopiedByProgram, "{source:?} to {target:?}");
    }
}
