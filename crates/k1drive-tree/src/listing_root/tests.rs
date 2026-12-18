use super::*;
use crate::sync_plan::tests::{id, made_file, moved_here, moved_in_cloud, reference, synced_directory, synced_file, ROOT};

/// The rows of `items`, by their id.
fn finder<'a>(items: &'a [Item]) -> impl Fn(LocalItemId) -> Option<&'a Item> {
    move |wanted| items.iter().find(|item| item.local_item_id == wanted)
}

/// `item`, a shortcut to the folder `T` of another drive.
fn shortcut(mut item: Item) -> Item {
    item.shortcut_target = Some(reference("T"));
    item
}

#[test]
fn an_item_is_in_the_root_of_its_directory_and_a_shortcut_is_the_root_of_what_is_in_it() {
    // The drive's root holds `d` and the shortcut `s`; `s` holds `t`, which holds `f`.
    let items = [synced_directory(2, ROOT, "d"), shortcut(synced_directory(3, ROOT, "s")), synced_directory(4, id(3), "t"), synced_file(5, id(4), "f"), synced_file(6, id(2), "g")];
    let root_of = |number: i64| find_listing_root(items.iter().find(|item| item.local_item_id == id(number)).unwrap(), finder(&items));
    assert_eq!(root_of(2), ListingRoot::Drive);
    assert_eq!(root_of(6), ListingRoot::Drive);
    assert_eq!(root_of(3), ListingRoot::Drive, "the shortcut's own row is in the drive: its place and name are the drive's");
    assert_eq!(root_of(4), ListingRoot::Shortcut(id(3)));
    assert_eq!(root_of(5), ListingRoot::Shortcut(id(3)), "at any depth");
}

#[test]
fn the_cloud_says_the_root_of_an_item_it_has_and_the_folder_of_one_it_does_not() {
    let items = [shortcut(synced_directory(3, ROOT, "s")), synced_directory(2, ROOT, "d")];
    let with = |item: Item| -> ListingRoot {
        let mut all = items.to_vec();
        all.push(item.clone());
        find_listing_root(&item, finder(&all))
    };
    // Moved in the cloud from the shortcut to the drive: the cloud's place says.
    assert_eq!(with(moved_in_cloud(synced_file(5, id(3), "f"), id(2), "f")), ListingRoot::Drive);
    // Moved here from the drive into the shortcut, not sent yet: the cloud's place says still.
    assert_eq!(with(moved_here(synced_file(5, id(2), "f"), id(3), "f")), ListingRoot::Drive);
    // Made here in the shortcut: the cloud has none of it, the folder's place says.
    assert_eq!(with(made_file(5, id(3), "f")), ListingRoot::Shortcut(id(3)));
    // Gone from both sides, a row with the place they last agreed on.
    let mut gone = synced_file(5, id(3), "f");
    (gone.local, gone.cloud) = (None, None);
    assert_eq!(with(gone), ListingRoot::Shortcut(id(3)));
}

#[test]
fn a_walk_that_meets_no_directory_ends_in_the_drives_root() {
    // `f` is in a directory a listing named before its own entry came: no row of it.
    let items = [shortcut(synced_directory(3, ROOT, "s")), synced_file(5, id(9), "f")];
    assert_eq!(find_listing_root(&items[1], finder(&items)), ListingRoot::Drive);
    // And in a directory whose row has no place on either side.
    let mut nowhere = synced_directory(9, id(3), "n");
    (nowhere.local, nowhere.cloud, nowhere.synced_place) = (None, None, None);
    let items = [shortcut(synced_directory(3, ROOT, "s")), nowhere, synced_file(5, id(9), "f")];
    assert_eq!(find_listing_root(&items[2], finder(&items)), ListingRoot::Drive);
    // The root of the folder is in the drive's.
    assert_eq!(find_listing_root(&crate::sync_plan::tests::root(), finder(&[])), ListingRoot::Drive);
}
