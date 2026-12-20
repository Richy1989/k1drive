use crate::item_store::tests::listed_drive::{listed_directory, listed_file, listed_gone, listed_root, store_with_listed_root, write_listing_of_changes};
use crate::item_store::tests::shown_items::bound;
use crate::item_store::tests::{make_directory, reference};
use crate::model::{ChangePageEnd, CloudChange, CloudItemId, ItemPlace, ItemVersion, LocalItemId};
use crate::{CloudFileSystemId, ConfirmedCloudVersion, RowsOfStore, Store, TreeStore};
use k1drive_cloud::{KnownFolders, LeftOut, Placement};
use std::collections::HashSet;
use std::sync::Arc;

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
    // Moved, it holds what it held, and the folder it left is to be listed but for this page's own.
    write_listing_of_changes(&mut store, &[directory("E", "R"), listed("D", "5")]);
    assert_eq!(kept(&store), ["D@5", "E@3", "R@1"]);
    write_listing_of_changes(&mut store, &[to_list_again("D"), CloudChange::Unread(CloudItemId::new("E"))]);
    assert_eq!(kept(&store), ["R@1"]);
}

#[test]
fn a_folder_the_cloud_has_no_more_is_not_kept_as_listed() {
    let mut store = store_with_listed_folders();
    write_listing_of_changes(&mut store, &[listed_gone("D")]);
    assert!(kept(&store).is_empty(), "nor is the one that was in it, and the root lost an item");
    // Restored from the trash with the tag it had, it is to be listed: its inside is not known.
    write_listing_of_changes(&mut store, &[directory("D", "R"), listed("R", "2")]);
    assert_eq!(kept(&store), ["R@2"]);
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
    let listing = store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
    let (moved, root) = (bound(&mut store, "F"), LocalItemId::ROOT);
    let version = ItemVersion { place: Some(ItemPlace { parent_local_item_id: root, name: "moved".into() }), content: moved.cloud.unwrap().content };
    store.item_store().confirm_cloud_version(moved.local_item_id, &ConfirmedCloudVersion::Present { version, item_tag: "ours".into(), web_link_extension: None }).unwrap();
    let page = [file("G", "E"), listed_file("F", "E", "F", (2, "h2"), "other"), listed("E", "5")];
    let outcome = store.item_store().write_listed_changes(listing.id, &page, listing.began_at_count, &ChangePageEnd::UpToDate("next".into())).unwrap();
    assert_eq!(outcome.outdated_items, [CloudItemId::new("F")]);
    assert_eq!(kept(&store), ["D@2"], "neither at the new tag nor at the one before; the root has the item now");
}

#[test]
fn a_full_listing_begins_with_no_folder_listed_and_goes_on_with_those_it_listed() {
    let mut store = store_with_listed_folders();
    let listing = store.item_store().begin_full_listing(CloudFileSystemId::OWN).unwrap();
    assert!(kept(&store).is_empty());
    let write = |store: &mut TreeStore, changes: &[CloudChange], end: ChangePageEnd| store.item_store().write_listed_changes(listing.id, changes, listing.began_at_count, &end).unwrap();
    write(&mut store, &[listed_root(), directory("D", "R"), directory("E", "R"), listed("R", "6")], ChangePageEnd::NextPage("2".into()));
    write(&mut store, &[file("F", "E"), listed("E", "7")], ChangePageEnd::NextPage("3".into()));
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

/// The cloud confirmed to a step that the file `id` is in `folder`.
fn confirm_in(store: &mut TreeStore, id: &str, folder: &str) {
    let (item, folder) = (bound(store, id), bound(store, folder).local_item_id);
    let version = ItemVersion { place: Some(ItemPlace { parent_local_item_id: folder, name: id.into() }), content: item.cloud.unwrap().content };
    store.item_store().confirm_cloud_version(item.local_item_id, &ConfirmedCloudVersion::Present { version, item_tag: "ours".into(), web_link_extension: None }).unwrap();
}

/// A step may write what the cloud confirmed after a listing that was newer: only another listing of
/// the folder, whose tag does not move again, tells what is so.
#[test]
fn a_folder_is_listed_again_after_an_item_in_it_was_confirmed_or_left_it() {
    let mut store = store_with_listed_folders();
    confirm_in(&mut store, "F", "E");
    assert_eq!(kept(&store), ["D@2", "R@1"], "confirmed where it was");
    let mut store = store_with_listed_folders();
    confirm_in(&mut store, "F", "D");
    assert_eq!(kept(&store), ["R@1"], "confirmed elsewhere: both folders");
    let mut store = store_with_listed_folders();
    write_listing_of_changes(&mut store, &[file("F", "D")]);
    assert_eq!(kept(&store), ["D@2", "R@1"], "listed elsewhere: the folder it left");
    let mut store = store_with_listed_folders();
    write_listing_of_changes(&mut store, &[listed_gone("F")]);
    assert_eq!(kept(&store), ["D@2", "R@1"], "gone");
}

#[test]
fn a_listing_older_than_what_was_confirmed_in_the_folder_is_not_kept() {
    let mut store = store_with_listed_folders();
    let listing = store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
    confirm_in(&mut store, "F", "E");
    // The page does not know of the file, as one that was asked for before it was sent.
    let outcome = store.item_store().write_listed_changes(listing.id, &[listed("E", "5"), listed("D", "6")], listing.began_at_count, &ChangePageEnd::UpToDate("next".into())).unwrap();
    assert!(outcome.outdated_items.is_empty());
    assert_eq!(kept(&store), ["D@6", "R@1"]);
}

/// The unlisted folders, each by its path.
async fn unlisted(rows: &RowsOfStore, left_out: LeftOut, limit: usize) -> Vec<String> {
    rows.list_unlisted(left_out, limit).await.unwrap().iter().map(|folder| folder.path.join("/")).collect()
}

#[tokio::test]
async fn the_folders_to_be_listed_are_told_with_their_paths() {
    let mut store = store_with_listed_root();
    write_listing_of_changes(&mut store, &[directory("D", "R"), directory("E", "D"), directory("G", "E"), directory("H", "R"), file("F", "E"), listed("R", "1")]);
    let rows = RowsOfStore::new(Store::new(store));
    let ids = |ids: &[&str]| Arc::new(ids.iter().map(|id| CloudItemId::new(*id)).collect::<HashSet<_>>());
    assert_eq!(unlisted(&rows, LeftOut::default(), 9).await, ["D", "D/E", "D/E/G", "H"]);
    assert_eq!(unlisted(&rows, LeftOut::default(), 2).await, ["D", "D/E"]);
    assert_eq!(unlisted(&rows, LeftOut { folders: ids(&["D"]), ..LeftOut::default() }, 2).await, ["D/E", "D/E/G"]);
    assert_eq!(unlisted(&rows, LeftOut { with_all_below: ids(&["D"]), ..LeftOut::default() }, 9).await, ["H"]);
    let deepest = rows.list_unlisted(LeftOut { folders: ids(&["D", "E", "H"]), ..LeftOut::default() }, 9).await.unwrap();
    assert_eq!(deepest[0].above, [CloudItemId::new("E"), CloudItemId::new("D"), CloudItemId::new("R")]);
    let root = rows.find_root().await.unwrap().unwrap();
    assert_eq!((root.item_id, root.listed_tag), (CloudItemId::new("R"), Some("1".into())));
    assert_eq!(rows.find_path(&CloudItemId::new("F")).await.unwrap().unwrap(), ["D", "E", "F"]);
    assert_eq!(rows.find_path(&CloudItemId::new("R")).await.unwrap().unwrap(), Vec::<String>::new());
    assert_eq!(rows.find_path(&CloudItemId::new("none")).await.unwrap(), None);
}

/// A removal of the folder is held to this.
#[tokio::test]
async fn a_folder_is_known_whole_only_with_every_folder_below_it_and_no_listing_under_way() {
    let whole = |store: TreeStore| async move { RowsOfStore::new(Store::new(store)).find_tag_known_whole(&CloudItemId::new("D")).await.unwrap() };
    assert_eq!(whole(store_with_listed_folders()).await, Some("2".into()));
    let mut store = store_with_listed_folders();
    write_listing_of_changes(&mut store, &[to_list_again("E")]);
    assert_eq!(whole(store).await, None, "one below it is to be listed");
    let mut store = store_with_listed_folders();
    write_listing_of_changes(&mut store, &[to_list_again("D")]);
    assert_eq!(whole(store).await, None, "it is to be listed itself");
    let mut store = store_with_listed_folders();
    store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
    assert_eq!(whole(store).await, None, "a listing is under way");
}

#[tokio::test]
async fn what_is_in_a_folder_is_told_as_the_cloud_has_it() {
    let store = store_with_listed_folders();
    let rows = RowsOfStore::new(Store::new(store));
    let children = rows.list_children(&CloudItemId::new("D")).await.unwrap();
    let [child] = &children[..] else { panic!("{children:?}") };
    assert_eq!((child.item_id.as_str(), child.item_tag.clone(), child.placement, child.listed_tag.clone()), ("E", Some("e-E".into()), Placement::Placed, Some("3".into())));
    assert!(rows.list_children(&CloudItemId::new("none")).await.unwrap().is_empty());
}

#[test]
fn a_folder_is_not_kept_as_listed_while_an_item_in_it_is_refused() {
    let mut store = store_with_listed_folders();
    // The folder shows `F` as a file: it never becomes a directory.
    for id in ["D", "E", "F"] {
        crate::item_store::tests::shown_items::show(&mut store, id);
    }
    let listing = store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
    let changes = [directory("F", "E"), file("G", "D"), listed("D", "4"), listed("E", "5")];
    let outcome = store.item_store().write_listed_changes(listing.id, &changes, listing.began_at_count, &ChangePageEnd::UpToDate("link".into())).unwrap();
    assert!(matches!(outcome.changes[0], crate::ListedChangeOutcome::Refused(_)) && outcome.is_cursor_written());
    assert_eq!(kept(&store), ["D@4", "R@1"], "what the rows lack is listed again");
    write_listing_of_changes(&mut store, &[file("F", "E"), listed("E", "6")]);
    assert_eq!(kept(&store), ["D@4", "E@6", "R@1"]);
}

#[test]
fn a_full_listing_preserves_a_refused_item_and_its_children() {
    let mut store = store_with_listed_folders();
    for id in ["D", "E", "F"] {
        crate::item_store::tests::shown_items::show(&mut store, id);
    }
    let file_id = bound(&mut store, "F").local_item_id;
    store.item_store().set_item_pin(file_id, true).unwrap();
    let listing = store.item_store().begin_full_listing(CloudFileSystemId::OWN).unwrap();
    let changes = [listed_root(), directory("D", "R"), file("E", "D"), listed("D", "4")];
    let outcome = store.item_store().write_listed_changes(listing.id, &changes, listing.began_at_count, &ChangePageEnd::NextPage("more".into())).unwrap();
    assert!(matches!(outcome.changes[2], crate::ListedChangeOutcome::Refused(_)));
    store.item_store().write_listed_changes(listing.id, &[], listing.began_at_count, &ChangePageEnd::UpToDate("end".into())).unwrap();
    for id in ["E", "F"] {
        assert!(bound(&mut store, id).cloud.is_some(), "{id}");
    }
    assert!(store.item_store().is_pinned(file_id).unwrap());
    assert!(kept(&store).is_empty());
}
