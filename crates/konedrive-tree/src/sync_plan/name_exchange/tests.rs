use super::*;

/// A new item of the folder and a new row of OneDrive of its kind under its
/// temporary name are one item, once no listing is under way. A case per answer, and per
/// thing that says the listed row is another item.
#[test]
fn an_item_and_the_row_listed_under_its_temporary_name_are_merged_when_the_row_can_only_be_the_item() {
    let one_item = ListedTemporaryName { is_one_kind: true, is_row_new_in_onedrive: true, is_listing_under_way: false };
    for (what, listed, outcome) in [
        ("a new item and a new row of its kind", one_item, ListedTemporaryNameOutcome::IsMerged),
        ("the same while a listing is under way", ListedTemporaryName { is_listing_under_way: true, ..one_item }, ListedTemporaryNameOutcome::WaitsForListing),
        ("a file and a directory", ListedTemporaryName { is_one_kind: false, ..one_item }, ListedTemporaryNameOutcome::IsAnotherItem),
        ("something is agreed on of the row", ListedTemporaryName { is_row_new_in_onedrive: false, ..one_item }, ListedTemporaryNameOutcome::IsAnotherItem),
        ("another item, while a listing is under way", ListedTemporaryName { is_one_kind: false, is_listing_under_way: true, ..one_item }, ListedTemporaryNameOutcome::IsAnotherItem),
    ] {
        assert_eq!(decide_listed_temporary_name(&listed), outcome, "{what}");
    }
}

/// A temporary name is one of the daemon's own names in a folder, and can be the name of a
/// directory entry: at every attempt.
#[test]
fn a_temporary_name_is_one_of_the_daemons_own_names_of_a_directory_entry() {
    use konedrive_fs::directory_entry_name::{check_directory_entry_name, RESERVED_PREFIX};
    assert!(TEMPORARY_NAME_PREFIX.starts_with(RESERVED_PREFIX));
    for attempt in [1, 2, TEMPORARY_NAME_TRIES] {
        let name = make_temporary_name(LocalItemId::new(7), attempt);
        assert!(name.as_encoded_bytes().starts_with(TEMPORARY_NAME_PREFIX.as_bytes()), "{name:?}");
        assert_eq!(check_directory_entry_name(&name), Ok(()), "{name:?}");
    }
}
