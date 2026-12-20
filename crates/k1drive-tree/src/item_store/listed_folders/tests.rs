use crate::item_store::tests::listed_drive::{listed_directory, listed_file, listed_gone, listed_root, store_with_listed_root, write_listing_of_changes};
use crate::item_store::tests::shown_items::bound;
use crate::item_store::tests::{make_directory, reference};
use crate::model::{ChangePageEnd, CloudChange, CloudItemId, ItemPlace, ItemVersion, LocalItemId};
use crate::{ConfirmedCloudVersion, TreeStore};

fn directory(id: &str, parent: &str) -> CloudChange {
    listed_directory(id, parent, id, &format!("e-{id}"))
}

fn file(id: &str, parent: &str) -> CloudChange {
    listed_file(id, parent, id, (1, "h"), &format!("e-{id}"))
}

/// The inside of `id` was listed at `tag`.
fn listed(id: &str, tag: &str) -> CloudChange {
    CloudChange::Listed { folder: CloudItemId::new(id), tag: Some(tag.into()) }
}

fn to_list_again(id: &str) -> CloudChange {
    CloudChange::Listed { folder: CloudItemId::new(id), tag: None }
}

/// Every folder kept as listed, as `<id in the cloud>@<tag>`.
fn kept(store: &TreeStore) -> Vec<String> {
    let mut statement = store.conn.prepare("SELECT coalesce(cloud_item_id, '?') || '@' || listed_tag FROM listed_folders LEFT JOIN items ON local_item_id = listed_item_id ORDER BY 1").unwrap();
    statement.query_map([], |row| row.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
}

/// The root with the folders `D` and, in it, `E`, all three listed.
fn store_with_listed_folders() -> TreeStore {
    let mut store = store_with_listed_root();
    write_listing_of_changes(&mut store, &[directory("D", "R"), directory("E", "D"), file("F", "E"), listed("R", "1"), listed("D", "2"), listed("E", "3")]);
    assert_eq!(kept(&store), ["D@2", "E@3", "R@1"]);
    store
}

#[test]
fn a_folder_is_kept_with_the_tag_it_was_listed_at_until_a_page_says_to_list_it_again() {
    let mut store = store_with_listed_folders();
    write_listing_of_changes(&mut store, &[listed("D", "4")]);
    assert_eq!(kept(&store), ["D@4", "E@3", "R@1"]);
    // Moved, it holds what it held.
    write_listing_of_changes(&mut store, &[directory("E", "R")]);
    assert_eq!(kept(&store), ["D@4", "E@3", "R@1"]);
    write_listing_of_changes(&mut store, &[to_list_again("D"), CloudChange::Unread(CloudItemId::new("E"))]);
    assert_eq!(kept(&store), ["R@1"]);
}

#[test]
fn a_folder_the_cloud_has_no_more_is_not_kept_as_listed() {
    let mut store = store_with_listed_folders();
    write_listing_of_changes(&mut store, &[listed_gone("D")]);
    assert_eq!(kept(&store), ["R@1"], "nor is the one that was in it");
    // Restored from the trash with the tag it had, it is to be listed: its inside is not known.
    write_listing_of_changes(&mut store, &[directory("D", "R")]);
    assert_eq!(kept(&store), ["R@1"]);
}

#[test]
fn a_folder_with_no_row_is_not_kept_as_listed() {
    let mut store = store_with_listed_root();
    write_listing_of_changes(&mut store, &[listed("unknown", "1"), file("F", "R"), listed("F", "2")]);
    assert!(kept(&store).is_empty(), "nor is a file");
    write_listing_of_changes(&mut store, &[directory("D", "R"), listed("D", "1")]);
    write_listing_of_changes(&mut store, &[listed_gone("D"), listed("D", "1")]);
    assert!(kept(&store).is_empty(), "nor a folder the same page says is gone");
}

/// An item was confirmed after the page was asked for: the page is older than that. Stopped before
/// the item is read again, the next listing has to look into its folder.
#[test]
fn no_folder_of_a_page_with_an_outdated_item_is_kept_as_listed() {
    let mut store = store_with_listed_folders();
    let listing = store.item_store().begin_delta_listing().unwrap();
    let (moved, root) = (bound(&mut store, "F"), LocalItemId::ROOT);
    let version = ItemVersion { place: Some(ItemPlace { parent_local_item_id: root, name: "moved".into() }), content: moved.cloud.unwrap().content };
    store.item_store().confirm_cloud_version(moved.local_item_id, &ConfirmedCloudVersion::Present { version, item_tag: "ours".into(), web_link_extension: None }).unwrap();
    let page = [file("G", "E"), listed_file("F", "E", "F", (2, "h2"), "other"), listed("E", "5")];
    let outcome = store.item_store().write_listed_changes(listing.id, &page, listing.began_at_count, &ChangePageEnd::UpToDate("next".into())).unwrap();
    assert_eq!(outcome.outdated_items, [CloudItemId::new("F")]);
    assert_eq!(kept(&store), ["D@2", "R@1"], "neither at the new tag nor at the one before");
}

#[test]
fn a_full_listing_begins_with_no_folder_listed_and_goes_on_with_those_it_listed() {
    let mut store = store_with_listed_folders();
    let listing = store.item_store().begin_full_listing().unwrap();
    assert!(kept(&store).is_empty());
    let write = |store: &mut TreeStore, changes: &[CloudChange], end: ChangePageEnd| store.item_store().write_listed_changes(listing.id, changes, listing.began_at_count, &end).unwrap();
    write(&mut store, &[listed_root(), directory("D", "R"), directory("E", "R"), listed("R", "6")], ChangePageEnd::NextPage("2".into()));
    write(&mut store, &[listed("E", "7")], ChangePageEnd::NextPage("3".into()));
    assert_eq!(kept(&store), ["E@7", "R@6"]);
    write(&mut store, &[listed("D", "8")], ChangePageEnd::UpToDate("end".into()));
    assert_eq!(kept(&store), ["D@8", "E@7", "R@6"]);
}

#[test]
fn a_folder_whose_binding_another_row_takes_is_not_kept_as_listed() {
    let mut store = store_with_listed_folders();
    let other = make_directory(&mut store, LocalItemId::ROOT, "other");
    let from = bound(&mut store, "E").local_item_id;
    store.conn.execute("UPDATE items SET cloud_item_id = 'X' WHERE local_item_id = ?1", [from.as_i64()]).unwrap();
    assert_eq!(kept(&store), ["D@2", "R@1"]);
    store.item_store().bind_item(other, &reference("E")).unwrap();
    assert_eq!(kept(&store), ["D@2", "R@1"]);
}
