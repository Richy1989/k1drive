use std::collections::BTreeMap;

use super::{ListedChangeOutcome, ListedChangeRefusal, ListedPageOutcome, ListingId, ListingKind, ListingUnderWay};
use crate::item_store::item_row::write_item;
use crate::item_store::tests::{is_refused, is_refused_by_schema, item, make_directory, make_file, place, reference, synced};
use crate::item_store::tests::listed_drive::{listed_directory, listed_gone, listed_notebook, listed_root, listed_state};
use crate::item_store::tests::shown_items::show;
use crate::model::{ChangeCursor, ChangePageEnd, CloudChange, CloudContent, CloudItemId, CloudItemState, ContentPresence, ContentVersion, FolderVisibility, Item, ItemKind, ItemVersion, LocalItemId, LocalVersionChange, Placement, SkipReason};
use crate::{ConfirmedCloudVersion, CloudFileSystemId, TreeStore};

const ROOT: LocalItemId = LocalItemId::ROOT;

/// The root of the drive as a listing gives it.
fn root() -> CloudChange {
    listed_root()
}

/// The directory `id` as a listing gives it: in `parent` under `name`.
fn directory(id: &str, parent: &str, name: &str) -> CloudChange {
    listed_directory(id, parent, name, &format!("e-{id}"))
}

/// The file `id` as a listing gives it: in `parent` under `name`, with the content `version`.
fn file(id: &str, parent: &str, name: &str, version: &str) -> CloudChange {
    let content = CloudContent { size: Some(version.len() as u64), mtime: 1000, hash: Some(format!("h-{version}").into()), content_tag: Some(format!("c-{version}").into()), mime: Some("text/plain".into()) };
    CloudChange::Present(listed_state(id, Some(parent), name, Some(content), &format!("e-{id}-{version}")))
}

fn gone(id: &str) -> CloudChange {
    listed_gone(id)
}

/// The content [`file`] gives as `version`, as the row has it.
fn content(version: &str) -> ContentVersion {
    ContentVersion::Hashed { size: version.len() as u64, mtime: 1000, mtime_nsec: 0, hash: Some(format!("h-{version}").into()), content_tag: Some(format!("c-{version}").into()) }
}

fn version(parent: LocalItemId, name: &str, content_version: Option<&str>) -> Option<ItemVersion> {
    Some(ItemVersion { place: Some(place(parent, name)), content: content_version.map(content) })
}

/// What follows a page of a listing that goes on.
fn next_link(link: &str) -> ChangePageEnd {
    ChangePageEnd::NextPage(link.into())
}

/// What follows the last page of a listing.
fn up_to_date(link: &str) -> ChangePageEnd {
    ChangePageEnd::UpToDate(link.into())
}

/// A store that knows its drive, `d1`, in which a full listing has begun.
fn store_of_drive() -> TreeStore {
    let mut store = TreeStore::in_memory().unwrap();
    store.set_drive_id("d1").unwrap();
    store.item_store().begin_full_listing(CloudFileSystemId::OWN).unwrap();
    store
}

/// A store that knows its drive, whose root, `R`, was listed by a full listing that ended
/// with the change cursor `link-0`.
fn listed_store() -> TreeStore {
    let mut store = store_of_drive();
    write_fetched_at(&mut store, &[root()], 0, &up_to_date("link-0"));
    store
}

fn count(store: &mut TreeStore) -> u64 {
    store.item_store().confirmation_count().unwrap()
}

fn ids(read_again: Vec<CloudItemId>) -> Vec<String> {
    read_again.iter().map(|id| id.as_str().to_owned()).collect()
}

/// A full listing begins: the count it begins at.
fn begin_full_listing(store: &mut TreeStore) -> u64 {
    store.item_store().begin_full_listing(CloudFileSystemId::OWN).unwrap().began_at_count
}

/// The listing under way but its id: its kind, the count it began at, the link to its
/// next page.
fn kind_count_and_link(store: &mut TreeStore) -> Option<(ListingKind, u64, Option<String>)> {
    under_way(store).map(|listing| (listing.kind, listing.began_at_count, listing.next_page.map(ChangeCursor::into_string)))
}

/// A listing of changes begins: the count it begins at, which a fetch that begins now has.
fn begin_delta_listing(store: &mut TreeStore) -> u64 {
    store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap().began_at_count
}

/// The id of the listing under way; when none is, of a listing of changes that begins.
fn listing(store: &mut TreeStore) -> ListingId {
    match under_way(store) {
        Some(listing) => listing.id,
        None => store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap().id,
    }
}

/// Writes a page of the listing under way, or of a listing of changes that begins with it,
/// whose fetch began at the count `fetch_began_at_count`, followed by `link`: what became
/// of it.
fn write_page(store: &mut TreeStore, changes: &[CloudChange], fetch_began_at_count: u64, link: &ChangePageEnd) -> ListedPageOutcome {
    let listing = listing(store);
    store.item_store().write_listed_changes(listing, changes, fetch_began_at_count, link).unwrap()
}

/// Writes a page fetched now, of a listing that goes on; what is to be read again.
fn write(store: &mut TreeStore, changes: &[CloudChange]) -> Vec<String> {
    let fetch_began_at_count = count(store);
    write_fetched_at(store, changes, fetch_began_at_count, &next_link("next"))
}

/// [`write_page`]; what is to be read again.
fn write_fetched_at(store: &mut TreeStore, changes: &[CloudChange], fetch_began_at_count: u64, link: &ChangePageEnd) -> Vec<String> {
    ids(write_page(store, changes, fetch_began_at_count, link).outdated_items)
}

fn under_way(store: &mut TreeStore) -> Option<ListingUnderWay> {
    store.item_store().find_listing_under_way(CloudFileSystemId::OWN).unwrap()
}

fn bound(store: &mut TreeStore, cloud_id: &str) -> Option<Item> {
    store.item_store().find_bound_item(&reference(cloud_id)).unwrap()
}

/// The row of the item of the cloud `cloud_id`.
fn listed(store: &mut TreeStore, cloud_id: &str) -> Item {
    bound(store, cloud_id).unwrap_or_else(|| panic!("the item of OneDrive {cloud_id} has no row"))
}

fn cloud_place(store: &mut TreeStore, cloud_id: &str) -> Option<crate::model::ItemPlace> {
    listed(store, cloud_id).cloud.and_then(|cloud| cloud.place)
}

fn every_row(store: &mut TreeStore) -> Vec<Item> {
    let numbers: Vec<i64> = store.conn.prepare("SELECT local_item_id FROM items ORDER BY local_item_id").unwrap().query_map([], |row| row.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    numbers.into_iter().map(|number| item(store, LocalItemId::new(number))).collect()
}

/// What the rows say the cloud has, in OneDrive's own words: for each bound row, by its item
/// id, its kind, its place there with the parent named by its item id, its content, item tag
/// and placement. Two stores that were given the same listing in another order say the
/// same here, whatever local item ids they gave.
fn cloud_side(store: &mut TreeStore) -> BTreeMap<String, String> {
    let rows = every_row(store);
    let item_id_of = |id: LocalItemId| rows.iter().find(|row| row.local_item_id == id).and_then(|row| row.cloud_item.as_ref()).map(|reference| reference.item_id.as_str().to_owned());
    let said = |row: &Item| {
        let reference = row.cloud_item.as_ref()?;
        let cloud = row.cloud.as_ref().map(|cloud| (cloud.place.as_ref().map(|place| (item_id_of(place.parent_local_item_id), place.name.clone())), cloud.content.clone()));
        Some((reference.item_id.as_str().to_owned(), format!("{:?} {cloud:?} {:?} {:?}", row.kind, row.cloud_item_tag, row.placement)))
    };
    rows.iter().filter_map(said).collect()
}

/// A step of the client confirmed something of `item` with the cloud: the cloud has
/// `cloud` of it now, under `item_tag`, or does not have it; the row is stamped, and the step
/// writes that the two sides agree on it. The count the row was stamped with.
fn confirm(store: &mut TreeStore, item_id: LocalItemId, cloud: Option<ItemVersion>, item_tag: Option<&str>) -> u64 {
    let confirmed = match (cloud, item_tag) {
        (Some(version), Some(item_tag)) => ConfirmedCloudVersion::Present { web_link_extension: None, version, item_tag: item_tag.into() },
        (None, None) => ConfirmedCloudVersion::Removed,
        said => panic!("a confirmation is a version with its item tag, or a removal: {said:?}"),
    };
    let count = store.item_store().confirm_cloud_version(item_id, &confirmed).unwrap();
    let mut row = item(store, item_id);
    row.synced_place = row.cloud.as_ref().and_then(|cloud| cloud.place.clone());
    row.synced_content = row.cloud.as_ref().and_then(|cloud| cloud.content.clone());
    write_item(&store.conn, &row).unwrap();
    count
}

/// What one row says of the cloud side cannot contradict itself, whoever writes it: a
/// place is a parent and a name; a file the cloud has, has a content there, and nothing else
/// has one; a content the cloud gave is told by no change count; no row is its own parent;
/// the root has no place; and there is no cloud version and no item tag without a binding.
#[test]
fn the_schema_refuses_an_cloud_version_that_contradicts_its_row() {
    let store = TreeStore::in_memory().unwrap();
    store
        .bench_sql(
            "INSERT INTO items (local_item_id, kind, cloud_drive_id, cloud_item_id, cloud_parent_id, cloud_name, cloud_folded_name) VALUES (5, 'directory', 'd1', 'D', 1, 'dir', 'dir');
             INSERT INTO items (local_item_id, kind, cloud_drive_id, cloud_item_id, cloud_parent_id, cloud_name, cloud_folded_name, cloud_size) VALUES (6, 'file', 'd1', 'F', 5, 'file', 'file', 3);
             INSERT INTO items (local_item_id, kind, local_parent_id, local_name, local_folded_name, local_size) VALUES (7, 'file', 1, 'made-here', 'made-here', 0);
             INSERT INTO items (local_item_id, kind, cloud_drive_id, cloud_item_id) VALUES (8, 'file', 'd1', 'G');",
        )
        .unwrap();
    for (what, sql) in [
        ("a parent and no name", "UPDATE items SET cloud_name = NULL WHERE local_item_id = 5"),
        ("a name and no parent", "UPDATE items SET cloud_name = 'gone', cloud_folded_name = 'gone' WHERE local_item_id = 8"),
        ("its own parent", "UPDATE items SET cloud_parent_id = 5 WHERE local_item_id = 5"),
        ("a directory with a content", "UPDATE items SET cloud_size = 1 WHERE local_item_id = 5"),
        ("a file OneDrive has with no content", "UPDATE items SET cloud_size = NULL WHERE local_item_id = 6"),
        ("a file OneDrive does not have with a content", "UPDATE items SET cloud_size = 1 WHERE local_item_id = 8"),
        ("a content of OneDrive told by a change count", "UPDATE items SET cloud_change_count = 1 WHERE local_item_id = 6"),
        ("a place with no binding", "UPDATE items SET cloud_parent_id = 1, cloud_name = 'made-here', cloud_folded_name = 'made-here' WHERE local_item_id = 7"),
        ("an item tag with no binding", "UPDATE items SET cloud_item_tag = 'e' WHERE local_item_id = 7"),
        ("a binding gone from a row with an OneDrive version", "UPDATE items SET cloud_drive_id = NULL, cloud_item_id = NULL WHERE local_item_id = 5"),
        ("the root with a place", "UPDATE items SET cloud_parent_id = 5, cloud_name = 'root', cloud_folded_name = 'root' WHERE local_item_id = 1"),
        ("no placement", "UPDATE items SET placement = NULL WHERE local_item_id = 5"),
        ("no count of the confirmation", "UPDATE items SET confirmed_at_count = NULL WHERE local_item_id = 5"),
    ] {
        assert!(is_refused_by_schema(store.bench_sql(sql)), "{what}");
    }
}

/// An item's parent has a row on the cloud side too, a directory's or a file's, whose inside
/// the item then is: the schema refuses a row made with, or moved to, a parent there that has
/// no row, and refuses to delete a row another names as its parent there.
#[test]
fn the_schema_refuses_an_cloud_parent_that_has_no_row_and_keeps_one_that_is_named() {
    let store = TreeStore::in_memory().unwrap();
    store
        .bench_sql(
            "INSERT INTO items (local_item_id, kind, cloud_drive_id, cloud_item_id) VALUES (5, 'directory', 'd1', 'D');
             INSERT INTO items (local_item_id, kind, cloud_drive_id, cloud_item_id, cloud_parent_id, cloud_name, cloud_folded_name, cloud_size) VALUES (6, 'file', 'd1', 'F', 5, 'file', 'file', 3);",
        )
        .unwrap();
    store.bench_sql("INSERT INTO items (local_item_id, kind, cloud_drive_id, cloud_item_id, cloud_parent_id, cloud_name, cloud_folded_name) VALUES (7, 'directory', 'd1', 'B', 6, 'x', 'x');").unwrap();
    for (what, sql) in [
        ("made in a directory that has no row", "INSERT INTO items (kind, cloud_drive_id, cloud_item_id, cloud_parent_id, cloud_name, cloud_folded_name) VALUES ('directory', 'd1', 'B', 99, 'x', 'x')"),
        ("moved into a directory that has no row", "UPDATE items SET cloud_parent_id = 99 WHERE local_item_id = 6"),
        ("a directory deleted from over its child", "DELETE FROM items WHERE local_item_id = 5"),
        ("a file deleted from over its inside", "DELETE FROM items WHERE local_item_id = 6"),
    ] {
        assert!(is_refused_by_schema(store.bench_sql(sql)), "{what}");
    }
    store.bench_sql("DELETE FROM items WHERE local_item_id = 7; DELETE FROM items WHERE local_item_id = 6; DELETE FROM items WHERE local_item_id = 5;").unwrap();
}

/// The root's item is row 1: the root a listing gives is bound to it, has no place and has
/// its item tag. A row that had the root's reference first, as the parent of a child listed
/// before it, goes, and what the cloud has in it is in row 1. The root is not written as an
/// item with a place, and is not taken as gone.
#[test]
fn the_roots_item_is_row_1() {
    let mut store = store_of_drive();
    write(&mut store, &[file("A", "R", "a", "1")]);
    let holder = listed(&mut store, "R");
    assert_ne!(holder.local_item_id, ROOT);
    assert_eq!(holder.cloud, None);

    write(&mut store, &[root()]);
    let root_row = item(&mut store, ROOT);
    assert_eq!(root_row.cloud_item, Some(reference("R")));
    assert_eq!(root_row.cloud, Some(ItemVersion { place: None, content: None }));
    assert_eq!(root_row.cloud_item_tag.as_ref().map(|tag| tag.as_str()), Some("e-R"));
    assert_eq!(store.item_store().find_item(holder.local_item_id).unwrap(), None);
    assert_eq!(cloud_place(&mut store, "A"), Some(place(ROOT, "a")));

    write(&mut store, &[directory("D", "R", "D")]);
    write(&mut store, &[directory("R", "D", "root")]);
    write(&mut store, &[gone("R")]);
    assert_eq!(item(&mut store, ROOT), root_row);
    assert_eq!(cloud_place(&mut store, "A"), Some(place(ROOT, "a")), "nothing goes with a root listed as gone");
}

/// An item the client did not know gets a row with its binding and its kind, and its
/// cloud version is what the listing says: its place, for a file its content, the item tag
/// and the placement. Nothing else is in the row: the folder does not show the item, and
/// nothing is agreed on.
#[test]
fn an_item_the_client_did_not_know_gets_a_row_with_what_the_listing_says() {
    let mut store = listed_store();
    let CloudChange::Present(long) = file("L", "R", "long", "1") else { unreachable!() };
    write(&mut store, &[directory("D", "R", "Docs"), file("A", "D", "a.txt", "1"), CloudChange::Present(CloudItemState { placement: Placement::Skipped(SkipReason::NameTooLong), ..long })]);
    let docs = listed(&mut store, "D");
    assert_eq!(
        docs,
        Item {
            local_item_id: docs.local_item_id,
            cloud_item: Some(reference("D")),
            kind: ItemKind::Directory,
            local: None,
            cloud: version(ROOT, "Docs", None),
            cloud_item_tag: Some("e-D".into()),
            cloud_mime: None,
            synced_place: None,
            synced_content: None,
            content_presence: ContentPresence::NotOnDisk,
            content_before_write: None,
            placement: Placement::Placed,
            is_name_ignored: false,
            confirmed_at_count: 0,
            unsent_since: None,
            is_executable: false,
            duplicate_number: None,
            cloud_web_link_extension: None,
            cloud_file_system: crate::CloudFileSystemId::OWN,
        }
    );
    let a = listed(&mut store, "A");
    assert_eq!(
        a,
        Item { local_item_id: a.local_item_id, cloud_item: Some(reference("A")), kind: ItemKind::File, cloud: version(docs.local_item_id, "a.txt", Some("1")), cloud_item_tag: Some("e-A-1".into()), cloud_mime: Some("text/plain".into()), ..docs.clone() }
    );
    assert_eq!(listed(&mut store, "L").placement, Placement::Skipped(SkipReason::NameTooLong));
}

/// A file the cloud gives no hash for has a content told by its content tag alone, and a time
/// the cloud gave is whole seconds: written to the synced content from the same value, the
/// two are equal.
#[test]
fn a_file_with_no_hash_has_a_content_told_by_its_content_tag() {
    let mut store = listed_store();
    let CloudChange::Present(mut state) = file("A", "R", "a", "1") else { unreachable!() };
    state.content.as_mut().unwrap().hash = None;
    write(&mut store, &[CloudChange::Present(state)]);
    let mut a = listed(&mut store, "A");
    let listed_content = a.cloud.clone().unwrap().content;
    assert_eq!(listed_content, Some(ContentVersion::Hashed { size: 1, mtime: 1000, mtime_nsec: 0, hash: None, content_tag: Some("c-1".into()) }));
    a.synced_place = a.cloud.clone().unwrap().place;
    a.synced_content = listed_content;
    write_item(&store.conn, &a).unwrap();
    assert_eq!(store.item_store().list_changed_in_cloud(None, 10).unwrap(), Vec::new(), "the two sides agree on what OneDrive has");
}

/// The MIME type the cloud gives for a file's content is written with its version, follows
/// what a later listing says, also that there is none, and goes with the version of a file
/// listed gone. A directory has none, whatever the listing says. It is the cloud's of the
/// item, and goes with the binding to the row that takes it.
#[test]
fn the_mime_type_of_a_files_content_is_written_with_its_version() {
    let mut store = listed_store();
    let kept = make_file(&mut store, ROOT, "kept");
    synced(&mut store, kept, "K");
    let CloudChange::Present(folder) = directory("D", "R", "D") else { unreachable!() };
    let CloudChange::Present(picture) = file("K", "R", "kept", "1") else { unreachable!() };
    // A directory's state has no content to say a MIME type in: one is given it all the same.
    let with_mime = |state: &CloudItemState, mime: Option<&str>| {
        let content = state.content.clone().unwrap_or(CloudContent { size: Some(0), mtime: 0, hash: None, content_tag: None, mime: None });
        CloudChange::Present(CloudItemState { content: Some(CloudContent { mime: mime.map(str::to_owned), ..content }), ..state.clone() })
    };
    write(&mut store, &[with_mime(&folder, Some("inode/directory")), with_mime(&picture, Some("image/jpeg")), file("A", "D", "a", "1")]);
    assert_eq!((item(&mut store, kept).cloud_mime.as_deref(), listed(&mut store, "A").cloud_mime.as_deref(), listed(&mut store, "D").cloud_mime), (Some("image/jpeg"), Some("text/plain"), None));

    write(&mut store, &[with_mime(&picture, Some("image/png"))]);
    assert_eq!(item(&mut store, kept).cloud_mime.as_deref(), Some("image/png"));
    let taker = store.item_store().give_up_binding(kept, false).unwrap();
    assert_eq!((item(&mut store, kept).cloud_mime, item(&mut store, taker).cloud_mime.as_deref()), (None, Some("image/png")));
    write(&mut store, &[with_mime(&picture, None)]);
    assert_eq!(item(&mut store, taker).cloud_mime, None);

    let other = make_file(&mut store, ROOT, "other");
    synced(&mut store, other, "O");
    write(&mut store, &[file("O", "R", "other", "1")]);
    write(&mut store, &[gone("O")]);
    assert_eq!(item(&mut store, other).cloud_mime, None);
    for (what, sql) in [
        ("a MIME type with no binding", "INSERT INTO items (kind, cloud_mime) VALUES ('file', 'text/plain')"),
        ("a MIME type of a file OneDrive does not have", "UPDATE items SET cloud_mime = 'text/plain' WHERE cloud_item_id = 'O'"),
        ("a MIME type of a directory", "UPDATE items SET cloud_mime = 'text/plain' WHERE cloud_item_id = 'D'"),
    ] {
        assert!(is_refused_by_schema(store.bench_sql(sql)), "{what}");
    }
}

/// A parent named before it arrives gets its row at that first mention, with its binding
/// alone, and is filled when it arrives, in a later page or in the same one. One that never
/// arrives stays as it is while a row names it, and what is in it cannot be shown.
#[test]
fn a_parent_named_before_it_arrives_gets_its_row_at_its_first_mention() {
    let mut store = listed_store();
    write(&mut store, &[file("A", "D", "a.txt", "1")]);
    let docs = listed(&mut store, "D");
    assert_eq!((docs.kind, docs.cloud.clone(), docs.cloud_item_tag.clone(), docs.local.clone()), (ItemKind::Directory, None, None, None));
    let a = listed(&mut store, "A");
    assert_eq!(a.cloud, version(docs.local_item_id, "a.txt", Some("1")));
    assert_eq!(store.item_store().find_folder_visibility(a.local_item_id).unwrap(), FolderVisibility::NotKnownYet, "its directory was never listed");

    write(&mut store, &[directory("D", "R", "Docs")]);
    assert_eq!(listed(&mut store, "D"), Item { cloud: version(ROOT, "Docs", None), cloud_item_tag: Some("e-D".into()), ..docs });
    assert_eq!(store.item_store().find_folder_visibility(a.local_item_id).unwrap(), FolderVisibility::CanBeShown);

    write(&mut store, &[file("C", "N", "c", "1"), directory("N", "M", "N"), directory("M", "R", "M")]);
    let (m, n) = (listed(&mut store, "M").local_item_id, listed(&mut store, "N").local_item_id);
    assert_eq!((cloud_place(&mut store, "C"), cloud_place(&mut store, "N"), cloud_place(&mut store, "M")), (Some(place(n, "c")), Some(place(m, "N")), Some(place(ROOT, "M"))));
}

/// What a page says is in a OneNote notebook, at any depth, has the notebook's row above it,
/// whichever is named first, in one page or in two: a file, also when its row was made at the
/// first mention of a parent. The folder shows the file and none of its inside, and all of it
/// is gone with the notebook, also when the listing names the notebook alone.
#[test]
fn what_a_listing_says_is_in_a_notebook_is_below_its_file_whichever_is_named_first() {
    let [notebook, section, group, inner] = [listed_notebook("NB", "R", "Notes"), file("S", "NB", "Untitled Section.one", "1"), directory("G", "NB", "Group"), file("GS", "G", "Inside.one", "1")];
    let whole = [notebook.clone(), section.clone(), group.clone(), inner.clone()];
    let mut turned = whole.clone();
    turned.reverse();
    let mut said = Vec::new();
    for pages in [vec![whole.to_vec()], vec![turned.to_vec()], vec![vec![inner, section], vec![group, notebook]]] {
        let mut store = listed_store();
        for page in &pages {
            let fetch_began_at_count = count(&mut store);
            let outcome = write_page(&mut store, page, fetch_began_at_count, &next_link("next"));
            assert!(outcome.changes.iter().all(|change| *change == ListedChangeOutcome::Written), "{outcome:?}");
        }
        let (notebook, group) = (listed(&mut store, "NB"), listed(&mut store, "G").local_item_id);
        assert_eq!((notebook.kind, notebook.cloud_web_link_extension.as_deref(), notebook.placement), (ItemKind::File, Some(".onenote.html"), Placement::Placed));
        assert_eq!(notebook.cloud.unwrap().place, Some(place(ROOT, "Notes.onenote.html")));
        assert_eq!((cloud_place(&mut store, "S"), cloud_place(&mut store, "GS")), (Some(place(notebook.local_item_id, "Untitled Section.one")), Some(place(group, "Inside.one"))));
        let visibility = |store: &mut TreeStore, id: &str| {
            let item = listed(store, id).local_item_id;
            store.item_store().find_folder_visibility(item).unwrap()
        };
        assert_eq!(visibility(&mut store, "NB"), FolderVisibility::CanBeShown);
        for inside in ["S", "G", "GS"] {
            assert_eq!(visibility(&mut store, inside), FolderVisibility::CannotBeShown, "{inside}");
        }
        said.push(cloud_side(&mut store));

        write(&mut store, &[gone("NB")]);
        for id in ["NB", "S", "G", "GS"] {
            assert_eq!(bound(&mut store, id), None, "{id}");
        }
    }
    assert!(said.iter().all(|one| *one == said[0]), "{said:?}");
}

/// An item of which the folder has nothing takes the kind a listing says: the cloud made a
/// notebook of a directory, or a directory of a notebook. One the folder shows keeps it: a
/// directory listed as a notebook is one the folder cannot show from then on, and a full
/// listing ends with it seen, so that it is not asked for again without end; a notebook
/// listed as a directory is refused.
#[test]
fn an_item_the_folder_has_nothing_of_takes_the_kind_a_listing_says() {
    let mut store = listed_store();
    write(&mut store, &[directory("D", "R", "Notes"), file("S", "D", "s.one", "1"), listed_notebook("N", "R", "Plans")]);
    let before = ["D", "N"].map(|id| listed(&mut store, id).local_item_id);
    write(&mut store, &[listed_notebook("D", "R", "Notes"), directory("N", "R", "Plans")]);
    let (was_directory, was_notebook) = (listed(&mut store, "D"), listed(&mut store, "N"));
    assert_eq!([was_directory.local_item_id, was_notebook.local_item_id], before, "each keeps its row");
    assert_eq!((was_directory.kind, was_directory.cloud.unwrap().place), (ItemKind::File, Some(place(ROOT, "Notes.onenote.html"))));
    assert_eq!((was_notebook.kind, was_notebook.cloud, was_notebook.cloud_web_link_extension), (ItemKind::Directory, version(ROOT, "Plans", None), None));

    let mut store = listed_store();
    write(&mut store, &[directory("D", "R", "Notes"), file("S", "D", "s.one", "1"), listed_notebook("N", "R", "Plans")]);
    for id in ["D", "S", "N"] {
        show(&mut store, id);
    }
    write_fetched_at(&mut store, &[], 0, &up_to_date("link"));
    let shown = listed(&mut store, "D").local_item_id;
    let fetch_began_at_count = begin_full_listing(&mut store);
    let outcome = write_page(&mut store, &[root(), listed_notebook("D", "R", "Notes"), file("S", "D", "s.one", "1"), directory("N", "R", "Plans")], fetch_began_at_count, &up_to_date("link-2"));
    assert_eq!(outcome.changes, [ListedChangeOutcome::Written, ListedChangeOutcome::Written, ListedChangeOutcome::Written, ListedChangeOutcome::Refused(ListedChangeRefusal::KindChanged)]);
    let kept = listed(&mut store, "D");
    assert_eq!((kept.kind, kept.placement, kept.cloud, kept.cloud_web_link_extension), (ItemKind::Directory, Placement::Skipped(SkipReason::Unsupported), version(ROOT, "Notes", None), None));
    assert_eq!(store.item_store().find_folder_visibility(shown).unwrap(), FolderVisibility::CannotBeShown, "the plan takes it off the folder");
}

/// Nothing of a row is touched but what is the cloud's: the local version, the synced place
/// and content, whether the content is on disk and what it was before a write stay as they
/// were through a listed change and a listed removal.
#[test]
fn a_listing_writes_nothing_of_a_row_but_what_cloud_has() {
    let mut store = listed_store();
    let report = make_file(&mut store, ROOT, "report");
    synced(&mut store, report, "A");
    store.item_store().apply(&LocalVersionChange::OpenedForWriting { item: report }).unwrap();
    let before = item(&mut store, report);
    assert!(before.content_before_write.is_some() && before.content_presence == ContentPresence::OnDisk && before.synced_content.is_some());

    write(&mut store, &[file("A", "R", "renamed", "22")]);
    assert_eq!(item(&mut store, report), Item { cloud: version(ROOT, "renamed", Some("22")), cloud_item_tag: Some("e-A-22".into()), cloud_mime: Some("text/plain".into()), ..before.clone() });

    write(&mut store, &[gone("A")]);
    assert_eq!(item(&mut store, report), before, "gone from OneDrive, and the row stays for the plan");
}

/// Two items of the cloud may hold one name within a listing that has not ended: an
/// exchange of two names spread over two pages, and a rotation of three across two
/// directories in one.
#[test]
fn two_items_may_hold_one_name_while_a_listing_goes_on() {
    let mut store = listed_store();
    write(&mut store, &[file("A", "R", "a", "1"), file("B", "R", "b", "1"), directory("D", "R", "D"), file("C", "D", "c", "1")]);
    let d = listed(&mut store, "D").local_item_id;

    write(&mut store, &[file("A", "R", "b", "1")]);
    assert_eq!((cloud_place(&mut store, "A"), cloud_place(&mut store, "B")), (Some(place(ROOT, "b")), Some(place(ROOT, "b"))));
    write(&mut store, &[file("B", "R", "a", "1")]);
    assert_eq!((cloud_place(&mut store, "A"), cloud_place(&mut store, "B")), (Some(place(ROOT, "b")), Some(place(ROOT, "a"))));

    write(&mut store, &[file("A", "D", "c", "1"), file("C", "R", "a", "1"), file("B", "R", "b", "1")]);
    assert_eq!(
        (cloud_place(&mut store, "A"), cloud_place(&mut store, "C"), cloud_place(&mut store, "B")),
        (Some(place(d, "c")), Some(place(ROOT, "a")), Some(place(ROOT, "b")))
    );
}

/// A directory moved under what was its child, in either order of the two changes.
#[test]
fn a_directory_is_moved_under_what_was_its_child() {
    for moved in [[directory("C", "R", "C"), directory("P", "C", "P")], [directory("P", "C", "P"), directory("C", "R", "C")]] {
        let mut store = listed_store();
        write(&mut store, &[directory("P", "R", "P"), directory("C", "P", "C")]);
        write(&mut store, &moved);
        let c = listed(&mut store, "C").local_item_id;
        assert_eq!((cloud_place(&mut store, "C"), cloud_place(&mut store, "P")), (Some(place(ROOT, "C")), Some(place(c, "P"))));
    }
}

/// An item the listing says is gone has no cloud version from then on. Its row stays
/// while the folder shows the item or something is agreed on; a row left with its binding
/// and nothing else goes, a directory with what was in it, and a parent that was never
/// listed with its last child.
#[test]
fn an_item_listed_gone_has_no_cloud_version_and_a_row_left_with_its_binding_alone_goes() {
    let mut store = listed_store();
    let kept = make_file(&mut store, ROOT, "kept");
    synced(&mut store, kept, "K");
    write(&mut store, &[file("K", "R", "kept", "1"), directory("D", "R", "D"), file("A", "D", "a", "1"), file("X", "U", "x", "1")]);
    let before = item(&mut store, kept);
    assert!(bound(&mut store, "U").is_some());

    write(&mut store, &[gone("D"), gone("A"), gone("K"), gone("X"), gone("never-known")]);
    assert_eq!(item(&mut store, kept), Item { cloud: None, cloud_item_tag: None, cloud_mime: None, ..before });
    for id in ["D", "A", "X", "U", "never-known"] {
        assert_eq!(bound(&mut store, id), None, "{id}");
    }
    assert_eq!(every_row(&mut store).len(), 2, "the root and the file the folder shows");
}

/// What the cloud has below a directory listed gone is gone with it, also when the listing
/// does not name it. What the same page moves out of the directory stays, and what it moves
/// into it is gone, in either order of the changes.
#[test]
fn what_is_below_a_directory_listed_gone_is_gone_with_it() {
    for at_first in [true, false] {
        let mut store = listed_store();
        write(&mut store, &[directory("D", "R", "D"), directory("E", "D", "E"), file("A", "E", "a", "1"), file("B", "D", "b", "1"), file("O", "D", "out", "1"), file("N", "R", "in", "1")]);
        let mut page = vec![file("O", "R", "out", "1"), file("N", "E", "in", "1")];
        page.insert(if at_first { 0 } else { 2 }, gone("D"));
        write(&mut store, &page);
        for id in ["D", "E", "A", "B", "N"] {
            assert_eq!(bound(&mut store, id), None, "{id}, the removal listed first: {at_first}");
        }
        assert_eq!(cloud_place(&mut store, "O"), Some(place(ROOT, "out")));
    }
}

/// An item is deleted and another is created at its name, in either order of the two.
#[test]
fn an_item_is_deleted_and_another_created_at_its_name() {
    for page in [[gone("A"), file("B", "R", "name", "2")], [file("B", "R", "name", "2"), gone("A")]] {
        let mut store = listed_store();
        write(&mut store, &[file("A", "R", "name", "1")]);
        write(&mut store, &page);
        assert_eq!(bound(&mut store, "A"), None);
        assert_eq!(listed(&mut store, "B").cloud, version(ROOT, "name", Some("2")));
    }
}

/// Of several changes of one item in a page the last one counts.
#[test]
fn the_last_change_of_an_item_in_a_page_counts() {
    let mut store = listed_store();
    write(&mut store, &[file("A", "R", "a", "1"), gone("A"), file("B", "R", "b", "1"), gone("B"), file("B", "R", "b", "2")]);
    assert_eq!(bound(&mut store, "A"), None);
    assert_eq!(listed(&mut store, "B").cloud, version(ROOT, "b", Some("2")));
}

/// What becomes of each change is answered, in the order they were given: written, or
/// refused with its reason, and the rest of the page is written. The kind of an item the
/// folder shows never changes: a listing that says otherwise is refused for that item; so is
/// an item whose parent is itself or is not said, one with no id, and the root given a
/// place or listed gone. Of several changes of one item the last counts, and each has its
/// outcome. No row is made for an item that is refused, nor for its parent.
#[test]
fn each_change_is_answered_written_or_refused_with_its_reason_and_a_refused_one_makes_no_row() {
    use ListedChangeOutcome::{Refused, Written};
    let mut store = listed_store();
    write(&mut store, &[directory("D", "R", "D"), file("A", "R", "a", "1")]);
    show(&mut store, "D");
    show(&mut store, "A");
    let mut expected = cloud_side(&mut store);
    let rows_made_so_far = every_row(&mut store).last().unwrap().local_item_id.as_i64();
    let CloudChange::Present(orphan) = file("N", "R", "no-parent", "1") else { unreachable!() };
    let now = count(&mut store);
    let outcome = write_page(
        &mut store,
        &[
            file("D", "R", "D", "1"),
            directory("A", "R", "a"),
            CloudChange::Present(CloudItemState { parent: None, ..orphan.clone() }),
            CloudChange::Present(CloudItemState { parent: Some(crate::item_store::tests::listed_drive::reference("")), ..orphan }),
            file("S", "S", "in-itself", "1"),
            file("", "NEVER-NAMED", "no-id", "1"),
            directory("R", "D", "root"),
            gone("C"),
            file("C", "R", "c", "1"),
            gone("C"),
            gone("never-known"),
            gone(""),
        ],
        now,
        &next_link("next"),
    );
    assert_eq!(
        outcome.changes,
        [
            Refused(ListedChangeRefusal::KindChanged),
            Refused(ListedChangeRefusal::KindChanged),
            Refused(ListedChangeRefusal::NoParent),
            Refused(ListedChangeRefusal::NoParent),
            Refused(ListedChangeRefusal::PlacedInItself),
            Refused(ListedChangeRefusal::NoItemId),
            Refused(ListedChangeRefusal::RootGivenPlace),
            Written,
            Written,
            Written,
            Written,
            Refused(ListedChangeRefusal::NoItemId),
        ]
    );
    assert_eq!(outcome.outdated_items, Vec::new());
    assert!(outcome.is_cursor_written());
    assert_eq!(cloud_side(&mut store), expected, "the refused items left no row and changed none");
    assert_eq!(make_file(&mut store, ROOT, "made-next").as_i64(), rows_made_so_far + 1, "the page made no row: none for a refused item, and none for its parent");

    assert_eq!(write_page(&mut store, &[gone("R"), file("B", "R", "b", "1")], now, &next_link("next")).changes, [Refused(ListedChangeRefusal::RootListedGone), Written]);
    expected.insert("B".to_owned(), cloud_side(&mut store)["B"].clone());
    assert_eq!(cloud_side(&mut store), expected);
}

/// A listing that contradicts itself about the root is refused for the
/// root, and the rest of the page is written: a root with the empty text for an id, and a
/// root whose id is that of a file or of an item the folder shows. Row 1 stays as it was.
#[test]
fn a_root_no_row_can_be_is_refused_for_itself_and_the_rest_of_the_page_is_written() {
    use ListedChangeOutcome::{Refused, Written};
    let root_with_id = |id: &str| {
        let CloudChange::Root(state) = root() else { unreachable!() };
        CloudChange::Root(CloudItemState { item: crate::item_store::tests::listed_drive::reference(id), ..state })
    };
    let mut store = store_of_drive();
    assert_eq!(write_page(&mut store, &[root_with_id(""), file("A", "R", "a", "1")], 0, &next_link("next")).changes, [Refused(ListedChangeRefusal::NoItemId), Written]);
    assert_eq!(item(&mut store, ROOT).cloud_item, None);
    assert!(bound(&mut store, "A").is_some());

    write(&mut store, &[root()]);
    let shown = make_directory(&mut store, ROOT, "shown");
    synced(&mut store, shown, "S");
    let root_row = item(&mut store, ROOT);
    assert_eq!(write_page(&mut store, &[root_with_id("A"), file("B", "R", "b", "1")], 0, &next_link("next")).changes, [Refused(ListedChangeRefusal::RootIdOfAnotherItem), Written]);
    assert_eq!(write_page(&mut store, &[root_with_id("S"), file("C", "R", "c", "1")], 0, &next_link("next")).changes, [Refused(ListedChangeRefusal::RootIdOfAnotherItem), Written]);
    assert_eq!(item(&mut store, ROOT), root_row);
    assert_eq!((cloud_place(&mut store, "B"), cloud_place(&mut store, "C")), (Some(place(ROOT, "b")), Some(place(ROOT, "c"))));
}

/// What a store holds before the pages of [`the_order_of_the_changes_in_a_page_does_not_matter`].
fn listed_tree() -> Vec<CloudChange> {
    vec![
        root(),
        directory("D1", "R", "D1"),
        file("A", "D1", "a", "1"),
        directory("D2", "R", "D2"),
        file("B", "R", "b", "1"),
        directory("D3", "R", "D3"),
        file("C", "D3", "c", "1"),
        file("E", "D3", "e", "1"),
    ]
}

fn permutations(of: &[usize]) -> Vec<Vec<usize>> {
    if of.len() <= 1 {
        return vec![of.to_vec()];
    }
    let mut all = Vec::new();
    for at in 0..of.len() {
        let mut rest = of.to_vec();
        let first = rest.remove(at);
        all.extend(permutations(&rest).into_iter().map(|mut order| {
            order.insert(0, first);
            order
        }));
    }
    all
}

/// The order of the changes within a page does not matter: a new directory, a file moved,
/// a directory moved with what is in it, a file gone, and a directory gone while a file is
/// moved out of it into the new one, written in every order, leave the same rows.
#[test]
fn the_order_of_the_changes_in_a_page_does_not_matter() {
    let page = [directory("N", "R", "New"), file("A", "D2", "a", "1"), directory("D1", "D2", "D1"), gone("B"), gone("D3"), file("E", "N", "e", "1")];
    let written = |order: &[usize]| {
        let mut store = store_of_drive();
        write(&mut store, &listed_tree());
        let changes: Vec<CloudChange> = order.iter().map(|&at| page[at].clone()).collect();
        write(&mut store, &changes);
        cloud_side(&mut store)
    };
    let orders = permutations(&(0..page.len()).collect::<Vec<_>>());
    assert_eq!(orders.len(), 720);
    let expected = written(&orders[0]);
    assert_eq!(expected.keys().map(String::as_str).collect::<Vec<_>>(), ["A", "D1", "D2", "E", "N", "R"]);
    for order in &orders[1..] {
        assert_eq!(written(order), expected, "the changes in the order {order:?}");
    }
}

/// The same for a larger page, shuffled: sixty changes over a tree of forty items, with
/// new directories whose parents come after them, moves, removals and a directory gone
/// with what is in it.
#[test]
fn a_larger_page_shuffled_leaves_the_same_rows() {
    let mut tree = vec![root()];
    tree.extend((0..10).map(|n| directory(&format!("D{n}"), &if n == 0 { "R".to_owned() } else { format!("D{}", n / 2) }, &format!("d{n}"))));
    tree.extend((0..30).map(|n| file(&format!("F{n}"), &format!("D{}", n % 10), &format!("f{n}"), "1")));
    let mut page = Vec::new();
    page.extend((0..10).map(|n| file(&format!("F{n}"), &format!("D{}", (n + 3) % 10), &format!("f{n}"), "2")));
    page.extend((10..16).map(|n| gone(&format!("F{n}"))));
    page.extend((0..5).map(|n| directory(&format!("N{n}"), &if n == 0 { "R".to_owned() } else { format!("N{}", n - 1) }, &format!("n{n}"))));
    page.extend((0..10).map(|n| file(&format!("G{n}"), &format!("N{}", n % 5), &format!("g{n}"), "1")));
    page.extend([directory("D9", "N4", "d9"), gone("D8"), directory("D3", "R", "d3")]);
    let written = |page: &[CloudChange]| {
        let mut store = store_of_drive();
        write(&mut store, &tree);
        write(&mut store, page);
        cloud_side(&mut store)
    };
    let expected = written(&page);
    assert!(!expected.contains_key("F18") && !expected.contains_key("D8") && expected.contains_key("F8"), "what was in the directory that is gone went with it, and what was moved out stayed");
    // A generator of the test's own, so that a failure shows the same orders again.
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = |below: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % below
    };
    for round in 0..25 {
        for at in (1..page.len()).rev() {
            page.swap(at, next(at + 1));
        }
        assert_eq!(written(&page), expected, "shuffle {round}");
    }
}

/// A page written twice leaves the rows as written once, and answers the same.
#[test]
fn a_page_written_twice_leaves_the_rows_as_once() {
    let mut store = store_of_drive();
    write(&mut store, &listed_tree());
    let page = [directory("N", "R", "New"), file("F", "N", "f", "1"), file("A", "D2", "a", "2"), gone("B"), gone("D3"), file("X", "U", "x", "1")];
    let first_answer = write(&mut store, &page);
    let once = every_row(&mut store);
    assert_eq!(write(&mut store, &page), first_answer);
    assert_eq!(every_row(&mut store), once);
}

/// A listing that moves a directory with ten thousand items below it writes one row.
#[test]
fn a_directory_moved_with_ten_thousand_items_below_it_is_one_row_written() {
    let mut store = listed_store();
    let mut tree = vec![directory("D", "R", "D"), directory("E", "R", "E")];
    tree.extend((0..100).map(|n| directory(&format!("S{n}"), "D", &format!("s{n}"))));
    tree.extend((0..9900).map(|n| file(&format!("F{n}"), &format!("S{}", n % 100), &format!("f{n}"), "1")));
    write(&mut store, &tree);
    store
        .bench_sql(
            "CREATE TEMP TABLE written (item INTEGER);
             CREATE TEMP TRIGGER written_update AFTER UPDATE ON items BEGIN INSERT INTO written VALUES (NEW.local_item_id); END;
             CREATE TEMP TRIGGER written_insert AFTER INSERT ON items BEGIN INSERT INTO written VALUES (NEW.local_item_id); END;
             CREATE TEMP TRIGGER written_delete AFTER DELETE ON items BEGIN INSERT INTO written VALUES (OLD.local_item_id); END;",
        )
        .unwrap();
    write(&mut store, &[directory("D", "E", "D")]);
    let written: Vec<i64> = store.conn.prepare("SELECT item FROM written").unwrap().query_map([], |row| row.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    let (d, e) = (listed(&mut store, "D").local_item_id, listed(&mut store, "E").local_item_id);
    assert_eq!(written, [d.as_i64()]);
    assert_eq!(cloud_place(&mut store, "D"), Some(place(e, "D")));
    let deep = listed(&mut store, "F9899").local_item_id;
    assert_eq!(store.item_store().find_folder_visibility(deep).unwrap(), FolderVisibility::CanBeShown);
}

fn present(parent: LocalItemId, name: &str, content_version: Option<&str>, item_tag: &str) -> ConfirmedCloudVersion {
    ConfirmedCloudVersion::Present { web_link_extension: None, version: version(parent, name, content_version).unwrap(), item_tag: item_tag.into() }
}

/// The guard against an outdated listing: a page fetched before a confirmation and written
/// after it. What it says of the row is not taken, and the item's id is answered for it to
/// be read again; the same page saying what was confirmed is taken; so is a page of a fetch
/// that began after the confirmation.
#[test]
fn a_page_fetched_before_a_confirmation_does_not_overwrite_what_was_confirmed() {
    let mut store = listed_store();
    write(&mut store, &[file("A", "R", "a", "1"), file("B", "R", "b", "1")]);
    let a = listed(&mut store, "A").local_item_id;
    let fetch_began_at_count = begin_delta_listing(&mut store);
    confirm(&mut store, a, version(ROOT, "a", Some("333")), Some("e-A-333"));
    let confirmed = item(&mut store, a);

    assert_eq!(write_fetched_at(&mut store, &[file("A", "R", "a", "22"), file("B", "R", "b", "22")], fetch_began_at_count, &next_link("next")), ["A"]);
    assert_eq!(item(&mut store, a), confirmed);
    assert_eq!(listed(&mut store, "B").cloud, version(ROOT, "b", Some("22")), "the rest of the page is written");

    assert_eq!(write_fetched_at(&mut store, &[gone("A")], fetch_began_at_count, &next_link("next")), ["A"]);
    assert_eq!(item(&mut store, a), confirmed);

    assert_eq!(write_fetched_at(&mut store, &[file("A", "R", "a", "333")], fetch_began_at_count, &next_link("next")), Vec::<String>::new());
    let confirmed = Item { cloud_mime: Some("text/plain".to_owned()), ..confirmed };
    assert_eq!(item(&mut store, a), confirmed, "the page says what was confirmed, and gives the MIME type the confirmation did not");

    assert_eq!(write(&mut store, &[file("A", "R", "a", "4444")]), Vec::<String>::new());
    assert_eq!(item(&mut store, a), Item { cloud: version(ROOT, "a", Some("4444")), cloud_item_tag: Some("e-A-4444".into()), ..confirmed });
}

/// The guard for a confirmed removal: a page fetched before it does not bring the item
/// back, and its removal there is what was confirmed. The row stays, with no version on
/// either side, while that listing goes on, at its end, and through the item read again;
/// it goes at the end of a listing that began after the confirmation.
#[test]
fn a_page_fetched_before_a_confirmed_removal_does_not_bring_the_item_back() {
    let mut store = listed_store();
    write(&mut store, &[file("A", "R", "a", "1")]);
    let a = listed(&mut store, "A").local_item_id;
    let fetch_began_at_count = begin_delta_listing(&mut store);
    confirm(&mut store, a, None, None);
    let removed = item(&mut store, a);
    assert_eq!((removed.local.clone(), removed.cloud.clone(), removed.synced_place.clone()), (None, None, None));

    assert_eq!(write_fetched_at(&mut store, &[file("A", "R", "a", "1")], fetch_began_at_count, &next_link("next")), ["A"]);
    assert_eq!(write_fetched_at(&mut store, &[gone("A")], fetch_began_at_count, &next_link("next")), Vec::<String>::new());
    assert_eq!(write_fetched_at(&mut store, &[], fetch_began_at_count, &up_to_date("link-1")), Vec::<String>::new());
    assert_eq!(under_way(&mut store), None);
    assert_eq!(write(&mut store, &[gone("A")]), Vec::<String>::new(), "the item read again, and not found");
    assert_eq!(item(&mut store, a), removed);

    let later = count(&mut store);
    write_fetched_at(&mut store, &[], later, &up_to_date("link-2"));
    assert_eq!(store.item_store().find_item(a).unwrap(), None);
}

/// The row of a confirmed removal is kept by the count the listing began at, not by the
/// count of the call that ends it: a listing that began before the removal and ends with a
/// page fetched after it leaves the row, and the next listing takes it.
#[test]
fn the_row_of_a_confirmed_removal_stays_until_a_listing_ends_that_began_after_it() {
    let mut store = listed_store();
    write_fetched_at(&mut store, &[file("A", "R", "a", "1"), file("B", "R", "b", "1")], 0, &up_to_date("link-1"));
    let a = listed(&mut store, "A").local_item_id;
    let began_at_count = count(&mut store);
    write_fetched_at(&mut store, &[file("B", "R", "b", "22")], began_at_count, &next_link("next-1"));
    confirm(&mut store, a, None, None);

    let later = count(&mut store);
    assert!(later > began_at_count);
    write_fetched_at(&mut store, &[], later, &up_to_date("link-2"));
    assert_eq!(under_way(&mut store), None);
    assert!(bound(&mut store, "A").is_some(), "the listing began before the removal was confirmed");

    write_fetched_at(&mut store, &[], later, &up_to_date("link-3"));
    assert_eq!(bound(&mut store, "A"), None);
}

/// What a directory listed gone takes with it is guarded too, and the removal is written
/// whole or not at all: a file confirmed in it after the fetch began is met by the walk,
/// so nothing is taken, and the directory and the file are read again.
#[test]
fn a_directory_listed_gone_is_not_written_while_something_was_confirmed_in_it_after_the_fetch_began() {
    let mut store = listed_store();
    write(&mut store, &[directory("D", "R", "D"), file("A", "D", "a", "1"), file("B", "D", "b", "1")]);
    let (d, a) = (listed(&mut store, "D").local_item_id, listed(&mut store, "A").local_item_id);
    let fetch_began_at_count = begin_delta_listing(&mut store);
    confirm(&mut store, a, version(d, "a", Some("22")), Some("e-A-22"));
    let before = cloud_side(&mut store);

    let outcome = write_page(&mut store, &[gone("D")], fetch_began_at_count, &next_link("next"));
    assert_eq!((outcome.changes.clone(), ids(outcome.outdated_items)), (vec![ListedChangeOutcome::Outdated], vec!["D".to_owned(), "A".to_owned()]));
    assert_eq!(cloud_side(&mut store), before);

    let later = count(&mut store);
    assert_eq!(write_fetched_at(&mut store, &[gone("D"), gone("A")], later, &next_link("next")), Vec::<String>::new());
    assert_eq!((listed(&mut store, "D").cloud, bound(&mut store, "B"), listed(&mut store, "A").cloud), (None, None, None), "the directory's row stays for the place agreed on of the file");
}

/// A full listing in several pages over the rows of an earlier one: it marks what it sees,
/// and at its end what it did not see has no cloud version, as if listed gone. Nothing
/// is taken before its last page. What was confirmed after it began and it did not see is
/// answered to be read again, and the listing does not end before that was given: its link
/// is not written. A listing of changes after it takes nothing it does not name.
#[test]
fn a_full_listing_takes_what_it_did_not_see_at_its_end_and_nothing_before() {
    let mut store = listed_store();
    let kept = make_file(&mut store, ROOT, "kept");
    synced(&mut store, kept, "K");
    write_fetched_at(&mut store, &[directory("D", "R", "D"), file("A", "D", "a", "1"), file("B", "R", "b", "1"), file("K", "R", "kept", "1"), file("U", "R", "u", "1")], 0, &up_to_date("link-1"));
    let u = listed(&mut store, "U").local_item_id;
    let before = cloud_side(&mut store);

    let began_at_count = begin_full_listing(&mut store);
    assert_eq!(began_at_count, count(&mut store));
    confirm(&mut store, u, version(ROOT, "u", Some("22")), Some("e-U-22"));
    let confirmed = cloud_side(&mut store);
    assert_eq!(write_fetched_at(&mut store, &[root(), directory("D", "R", "D")], began_at_count, &next_link("next-1")), Vec::<String>::new());
    assert_eq!(cloud_side(&mut store), confirmed, "nothing is taken before the listing's last page");
    assert_ne!(confirmed, before);

    let last_page = write_page(&mut store, &[file("B", "R", "b", "22")], began_at_count, &up_to_date("link-2"));
    assert_eq!((last_page.changes.clone(), ids(last_page.outdated_items.clone()), last_page.is_cursor_written()), (vec![ListedChangeOutcome::Written], vec!["U".to_owned()], false));
    assert_eq!(cloud_side(&mut store).keys().map(String::as_str).collect::<Vec<_>>(), ["B", "D", "K", "R", "U"]);
    assert_eq!(bound(&mut store, "A"), None);
    assert_eq!(listed(&mut store, "K").cloud, None, "the folder shows it: its row stays");
    assert_eq!(listed(&mut store, "B").cloud, version(ROOT, "b", Some("22")));
    assert_eq!(listed(&mut store, "U").cloud, version(ROOT, "u", Some("22")));
    assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), Some("link-1".into()), "the listing has not ended: U is to be read again");
    assert_eq!(kind_count_and_link(&mut store), Some((ListingKind::Full, began_at_count, Some("next-1".to_owned()))));

    let later = count(&mut store);
    assert!(write_page(&mut store, &[file("U", "R", "u", "22")], later, &up_to_date("link-2")).is_cursor_written());
    assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), Some("link-2".into()));
    assert_eq!(under_way(&mut store), None);
    assert_eq!(cloud_side(&mut store).keys().map(String::as_str).collect::<Vec<_>>(), ["B", "D", "K", "R", "U"]);

    let after = cloud_side(&mut store);
    write_fetched_at(&mut store, &[], later, &up_to_date("link-3"));
    assert_eq!(cloud_side(&mut store), after, "the full listing ended: a listing of changes takes nothing it does not name");
}

/// A step's upload of X is confirmed; a
/// listing of changes fetched before that, one page with its link, says another client
/// changed X since. The call leaves X to be read again, and so writes no link and ends no
/// listing. The reading of X fails and the daemon stops: the store still has the old link,
/// the listing asked from it again names X again, and the row then says what the cloud has.
#[test]
fn a_page_that_leaves_an_item_to_read_again_writes_no_link_so_that_a_failed_reading_loses_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tree.sqlite");
    let mut store = TreeStore::open(&path).unwrap();
    store.set_drive_id("d1").unwrap();
    store.item_store().begin_full_listing(CloudFileSystemId::OWN).unwrap();
    write_fetched_at(&mut store, &[root(), file("X", "R", "x", "1"), file("B", "R", "b", "1")], 0, &up_to_date("link-0"));
    let x = listed(&mut store, "X").local_item_id;
    let fetch_began_at_count = begin_delta_listing(&mut store);
    confirm(&mut store, x, version(ROOT, "x", Some("22")), Some("e-X-22"));
    let confirmed = item(&mut store, x);

    let page = [file("X", "R", "x", "333"), file("B", "R", "b", "22")];
    let outcome = write_page(&mut store, &page, fetch_began_at_count, &up_to_date("link-1"));
    assert_eq!(outcome.changes, [ListedChangeOutcome::Outdated, ListedChangeOutcome::Written]);
    assert_eq!((ids(outcome.outdated_items.clone()), outcome.is_cursor_written()), (vec!["X".to_owned()], false));
    assert_eq!(item(&mut store, x), confirmed);
    assert_eq!(listed(&mut store, "B").cloud, version(ROOT, "b", Some("22")), "the rest of the page is written");
    assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), Some("link-0".into()), "the link of a page that left something to read again is not written");
    let not_ended = Some((ListingKind::Delta, fetch_began_at_count, None));
    assert_eq!(kind_count_and_link(&mut store), not_ended);
    drop(store);

    let mut store = TreeStore::open(&path).unwrap();
    assert_eq!((store.change_cursor(CloudFileSystemId::OWN).unwrap(), kind_count_and_link(&mut store)), (Some("link-0".into()), not_ended));
    let later = count(&mut store);
    let outcome = write_page(&mut store, &page, later, &up_to_date("link-1"));
    assert_eq!((outcome.changes.clone(), outcome.is_cursor_written()), (vec![ListedChangeOutcome::Written; 2], true));
    let row = listed(&mut store, "X");
    assert_eq!((row.cloud, row.cloud_item_tag.as_ref().map(|tag| tag.as_str())), (version(ROOT, "x", Some("333")), Some("e-X-333")));
    assert_eq!((store.change_cursor(CloudFileSystemId::OWN).unwrap(), under_way(&mut store)), (Some("link-1".into()), None));
}

/// The other end of the same order: what the caller read again is given with the link of
/// the page that left it, and that call, which leaves nothing, writes the link. So for an
/// item a page says is gone, and for a page a listing goes on after.
#[test]
fn what_was_read_again_is_given_with_the_same_link_which_is_then_written() {
    let mut store = listed_store();
    write_fetched_at(&mut store, &[file("X", "R", "x", "1")], 0, &up_to_date("link-1"));
    let x = listed(&mut store, "X").local_item_id;
    let fetch_began_at_count = begin_delta_listing(&mut store);
    confirm(&mut store, x, version(ROOT, "x", Some("22")), Some("e-X-22"));

    let outcome = write_page(&mut store, &[gone("X")], fetch_began_at_count, &up_to_date("link-2"));
    assert_eq!((outcome.changes.clone(), ids(outcome.outdated_items.clone())), (vec![ListedChangeOutcome::Outdated], vec!["X".to_owned()]));
    assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), Some("link-1".into()));
    let later = count(&mut store);
    assert!(write_page(&mut store, &[file("X", "R", "x", "333")], later, &up_to_date("link-2")).is_cursor_written());
    assert_eq!((store.change_cursor(CloudFileSystemId::OWN).unwrap(), under_way(&mut store)), (Some("link-2".into()), None));
    assert_eq!(listed(&mut store, "X").cloud, version(ROOT, "x", Some("333")));

    assert_eq!(begin_delta_listing(&mut store), later);
    confirm(&mut store, x, version(ROOT, "x", Some("4444")), Some("e-X-4444"));
    assert!(!write_page(&mut store, &[file("X", "R", "x", "333")], later, &next_link("next-1")).is_cursor_written());
    assert_eq!(kind_count_and_link(&mut store), Some((ListingKind::Delta, later, None)));
    let read_at = count(&mut store);
    assert!(write_page(&mut store, &[file("X", "R", "x", "4444")], read_at, &next_link("next-1")).is_cursor_written());
    assert_eq!(kind_count_and_link(&mut store), Some((ListingKind::Delta, later, Some("next-1".to_owned()))));
    assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), Some("link-2".into()), "a link to the next page ends no listing");
}

/// What a full listing could not read is not taken for gone: it stays, at any depth, though the
/// page that says so is not the last; what is missing elsewhere goes. Said of a directory on the
/// page that has the directory, it takes nothing from that. A listing of changes is told nothing
/// by it, and the next full listing that reads the directory takes what is gone from it.
#[test]
fn a_full_listing_keeps_what_is_below_a_directory_it_could_not_read() {
    let unread = |id: &str| CloudChange::Unread(CloudItemId::new(id));
    let mut store = listed_store();
    let all = [directory("D", "R", "d"), directory("E", "D", "e"), file("F", "E", "f", "1"), file("G", "R", "g", "1")];
    write_fetched_at(&mut store, &all, 0, &up_to_date("link-1"));
    let before = listed(&mut store, "F").cloud;

    begin_full_listing(&mut store);
    write_fetched_at(&mut store, &[root(), directory("D", "R", "renamed"), unread("D"), unread("unknown")], 0, &next_link("next-1"));
    write_fetched_at(&mut store, &[], 0, &up_to_date("link-2"));
    assert_eq!(cloud_side(&mut store).keys().map(String::as_str).collect::<Vec<_>>(), ["D", "E", "F", "R"]);
    assert_eq!(listed(&mut store, "F").cloud, before);
    assert_eq!(listed(&mut store, "D").cloud, version(ROOT, "renamed", None));

    write_fetched_at(&mut store, &[unread("D")], 0, &up_to_date("link-3"));
    begin_full_listing(&mut store);
    write_fetched_at(&mut store, &[root(), directory("D", "R", "renamed"), directory("E", "D", "e")], 0, &up_to_date("link-4"));
    assert_eq!(cloud_side(&mut store).keys().map(String::as_str).collect::<Vec<_>>(), ["D", "E", "R"]);
}

/// A full listing is resumed after a stop, and its remaining pages come
/// with a later count. A new file a step sent, confirmed after the listing had passed its
/// place, was not seen and is not taken: the sweep is bounded by the count the listing
/// began at, which the store kept, and the file is read again.
#[test]
fn a_full_listing_resumed_with_a_later_count_does_not_take_what_was_confirmed_since_it_began() {
    let mut store = listed_store();
    write_fetched_at(&mut store, &[file("A", "R", "a", "1")], 0, &up_to_date("link-1"));
    let began_at_count = begin_full_listing(&mut store);
    write_fetched_at(&mut store, &[root(), file("A", "R", "a", "1")], began_at_count, &next_link("next-1"));
    let sent = make_file(&mut store, ROOT, "n");
    store.item_store().bind_item(sent, &reference("N")).unwrap();
    confirm(&mut store, sent, version(ROOT, "n", Some("1")), Some("e-N-1"));
    assert_eq!(kind_count_and_link(&mut store), Some((ListingKind::Full, began_at_count, Some("next-1".to_owned()))));

    let later = count(&mut store);
    assert!(later > began_at_count);
    let outcome = write_page(&mut store, &[], later, &up_to_date("link-2"));
    assert_eq!((ids(outcome.outdated_items.clone()), outcome.is_cursor_written()), (vec!["N".to_owned()], false));
    assert_eq!(item(&mut store, sent).cloud, version(ROOT, "n", Some("1")));
    assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), Some("link-1".into()));

    assert!(write_page(&mut store, &[file("N", "R", "n", "1")], later, &up_to_date("link-2")).is_cursor_written());
    assert_eq!(item(&mut store, sent).cloud, version(ROOT, "n", Some("1")));
    assert_eq!((store.change_cursor(CloudFileSystemId::OWN).unwrap(), under_way(&mut store)), (Some("link-2".into()), None));
    assert_eq!(cloud_side(&mut store).keys().map(String::as_str).collect::<Vec<_>>(), ["A", "N", "R"]);
}

/// Whether a listing is under way, a case each: none in a new store; a full one from its
/// beginning, with the count it began at; with the link to its next page once a page gave
/// one; none after the page with the change cursor; and a listing of changes between its
/// pages.
#[test]
fn the_store_says_whether_a_listing_is_under_way_and_where_it_goes_on() {
    let mut store = TreeStore::in_memory().unwrap();
    store.set_drive_id("d1").unwrap();
    assert_eq!(under_way(&mut store), None);
    let began_at_count = begin_full_listing(&mut store);
    assert_eq!(kind_count_and_link(&mut store), Some((ListingKind::Full, began_at_count, None)));
    write_fetched_at(&mut store, &[root()], 0, &next_link("next-1"));
    assert_eq!(kind_count_and_link(&mut store), Some((ListingKind::Full, began_at_count, Some("next-1".to_owned()))));
    write_fetched_at(&mut store, &[], 0, &up_to_date("link-0"));
    assert_eq!(under_way(&mut store), None);

    write_fetched_at(&mut store, &[file("A", "R", "a", "1")], 0, &next_link("next-2"));
    assert_eq!(kind_count_and_link(&mut store), Some((ListingKind::Delta, 0, Some("next-2".to_owned()))));
    assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), Some("link-0".into()));
    write_fetched_at(&mut store, &[], 0, &up_to_date("link-1"));
    assert_eq!((under_way(&mut store), store.change_cursor(CloudFileSystemId::OWN).unwrap()), (None, Some("link-1".into())));
}

/// A second full listing gives up the first: what only the first saw is not seen, its link
/// to a next page is forgotten, and the count the listing began at is the second's.
#[test]
fn a_second_full_listing_gives_up_the_first() {
    let mut store = listed_store();
    write_fetched_at(&mut store, &[file("A", "R", "a", "1"), file("B", "R", "b", "1")], 0, &up_to_date("link-1"));
    let a = listed(&mut store, "A").local_item_id;
    store.item_store().begin_full_listing(CloudFileSystemId::OWN).unwrap();
    write_fetched_at(&mut store, &[root(), file("A", "R", "a", "1")], 0, &next_link("next-1"));
    confirm(&mut store, a, version(ROOT, "a", Some("1")), Some("e-A-1"));

    let began_at_count = begin_full_listing(&mut store);
    assert_eq!(kind_count_and_link(&mut store), Some((ListingKind::Full, began_at_count, None)));
    assert_eq!(began_at_count, 1);
    write_fetched_at(&mut store, &[root(), file("B", "R", "b", "1")], began_at_count, &up_to_date("link-2"));
    assert_eq!(item(&mut store, a).cloud, None, "A was seen by the listing that was given up, and not by this one");
    assert_eq!(listed(&mut store, "B").cloud, version(ROOT, "b", Some("1")));
}

/// While a full listing is under way every page is its page, also one that brings what was
/// read again, with a later count: what it says the cloud has is seen by the listing and is
/// not taken at its end.
#[test]
fn what_is_read_again_while_a_full_listing_is_under_way_is_seen_by_it() {
    let mut store = listed_store();
    write_fetched_at(&mut store, &[file("A", "R", "a", "1"), file("B", "R", "b", "1")], 0, &up_to_date("link-1"));
    let a = listed(&mut store, "A").local_item_id;
    let began_at_count = begin_full_listing(&mut store);
    confirm(&mut store, a, version(ROOT, "a", Some("22")), Some("e-A-22"));
    assert_eq!(write_fetched_at(&mut store, &[root(), file("A", "R", "a", "1"), file("B", "R", "b", "1")], began_at_count, &next_link("next-1")), ["A"]);

    let later = count(&mut store);
    assert_eq!(write_fetched_at(&mut store, &[file("A", "R", "a", "22")], later, &next_link("next-1")), Vec::<String>::new());
    assert_eq!(write_fetched_at(&mut store, &[], later, &up_to_date("link-2")), Vec::<String>::new());
    assert_eq!(cloud_side(&mut store).keys().map(String::as_str).collect::<Vec<_>>(), ["A", "B", "R"]);
    assert_eq!(listed(&mut store, "A").cloud, version(ROOT, "a", Some("22")));
}

/// A directory is listed gone on one page, and a later page of the same listing says a
/// file that was in it is at the root: between the two the rows say the cloud does not have
/// the file, and the store says a listing is under way; after the second they say where it
/// is. A file the folder shows is the same item throughout.
#[test]
fn a_child_moved_out_of_a_directory_listed_gone_has_its_version_again_on_a_later_page() {
    let mut store = listed_store();
    let kept = make_file(&mut store, ROOT, "kept");
    synced(&mut store, kept, "K");
    write_fetched_at(&mut store, &[directory("D", "R", "D"), file("X", "D", "x", "1"), file("K", "D", "kept", "1")], 0, &up_to_date("link-1"));

    assert_eq!(write_fetched_at(&mut store, &[gone("D")], 0, &next_link("next-1")), Vec::<String>::new());
    assert_eq!((bound(&mut store, "X"), item(&mut store, kept).cloud), (None, None));
    assert!(under_way(&mut store).is_some(), "what the rows say is gone may be on a page still to come");

    write_fetched_at(&mut store, &[file("X", "R", "x", "1"), file("K", "R", "kept", "1")], 0, &up_to_date("link-2"));
    assert_eq!(under_way(&mut store), None);
    assert_eq!(cloud_place(&mut store, "X"), Some(place(ROOT, "x")));
    assert_eq!(listed(&mut store, "K").local_item_id, kept);
    assert_eq!(item(&mut store, kept).cloud, version(ROOT, "kept", Some("1")));
}

/// The change cursor stays while a full listing is under way, and its end writes the next: a store
/// with none is one that no listing read to its end. No listing of changes begins beside the full one.
#[test]
fn the_change_cursor_stays_until_the_full_listing_that_follows_it_ends() {
    let mut store = listed_store();
    write_fetched_at(&mut store, &[file("A", "R", "a", "1")], 0, &up_to_date("link-1"));
    assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), Some("link-1".into()));
    let began_at_count = begin_full_listing(&mut store);
    write_fetched_at(&mut store, &[root()], began_at_count, &next_link("next-1"));
    assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), Some("link-1".into()));
    assert!(is_refused(store.item_store().begin_delta_listing(CloudFileSystemId::OWN)));
    write_fetched_at(&mut store, &[file("A", "R", "a", "1")], began_at_count, &up_to_date("link-2"));
    assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), Some("link-2".into()));
}

/// A full listing that is stopped goes on in a store opened again, from the link to its
/// next page: what it saw before the stop is seen.
#[test]
fn a_full_listing_goes_on_in_a_store_opened_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tree.sqlite");
    let mut store = TreeStore::open(&path).unwrap();
    store.set_drive_id("d1").unwrap();
    store.item_store().begin_full_listing(CloudFileSystemId::OWN).unwrap();
    write_fetched_at(&mut store, &[root(), file("A", "R", "a", "1"), file("B", "R", "b", "1")], 0, &up_to_date("link-0"));
    let began_at_count = begin_full_listing(&mut store);
    write_fetched_at(&mut store, &[root(), file("A", "R", "a", "1")], 0, &next_link("next-1"));
    drop(store);

    let mut store = TreeStore::open(&path).unwrap();
    assert_eq!(kind_count_and_link(&mut store), Some((ListingKind::Full, began_at_count, Some("next-1".to_owned()))));
    write_fetched_at(&mut store, &[], 0, &up_to_date("link-1"));
    assert_eq!(cloud_side(&mut store).keys().map(String::as_str).collect::<Vec<_>>(), ["A", "R"]);
}

/// The link the next listing is asked from is written with the answer that gave it; a link
/// to a next page leaves it as it was.
#[test]
fn the_change_cursor_is_written_with_the_answer_that_gave_it() {
    let mut store = listed_store();
    write(&mut store, &[file("A", "R", "a", "1")]);
    assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), Some("link-0".into()));
    write_fetched_at(&mut store, &[file("B", "R", "b", "1")], 0, &up_to_date("link-1"));
    assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), Some("link-1".into()));
}

/// A directory `D` with a hundred directories in it and 9 900 files in those, as a listing
/// gives them.
fn ten_thousand_below() -> Vec<CloudChange> {
    let mut tree = vec![directory("D", "R", "D")];
    tree.extend((0..100).map(|n| directory(&format!("S{n}"), "D", &format!("s{n}"))));
    tree.extend((0..9900).map(|n| file(&format!("F{n}"), &format!("S{}", n % 100), &format!("f{n}"), "1")));
    tree
}

/// A directory with ten thousand items below it listed gone, one of which was confirmed
/// after the fetch began: the walk finds that one, whatever the number below, and the
/// removal is not written. Given again after it was read, it takes them all. How long each
/// page took is printed.
#[test]
fn a_directory_with_ten_thousand_items_below_it_listed_gone_takes_all_or_nothing() {
    let mut store = listed_store();
    write(&mut store, &ten_thousand_below());
    let (guarded, its_directory) = (listed(&mut store, "F5050").local_item_id, listed(&mut store, "S50").local_item_id);
    let fetch_began_at_count = begin_delta_listing(&mut store);
    confirm(&mut store, guarded, version(its_directory, "f5050", Some("22")), Some("e-F5050-22"));
    let before = cloud_side(&mut store);

    let began = std::time::Instant::now();
    let read_again = write_fetched_at(&mut store, &[gone("D")], fetch_began_at_count, &next_link("next"));
    println!("a directory with ten thousand items below it listed gone, not written: the page took {:?}", began.elapsed());
    assert_eq!(read_again, ["D", "F5050"]);
    assert_eq!(cloud_side(&mut store), before);

    let later = count(&mut store);
    let began = std::time::Instant::now();
    let read_again = write_fetched_at(&mut store, &[gone("D"), gone("F5050")], later, &next_link("next"));
    println!("a directory with ten thousand items below it listed gone, written: the page took {:?}", began.elapsed());
    assert_eq!(read_again, Vec::<String>::new());
    let left: Vec<String> = every_row(&mut store).into_iter().filter_map(|row| row.cloud_item).map(|reference| reference.item_id.as_str().to_owned()).collect();
    assert_eq!(left, ["R", "S50", "F5050"], "the row that was stamped stays, and the directory the two sides agreed it is in");
    assert_eq!((item(&mut store, guarded).cloud, listed(&mut store, "S50").cloud), (None, None));
}

/// A full listing's end takes what it did not see, whatever its number, but what was
/// confirmed after the listing began. How long the page took is printed.
#[test]
fn a_full_listing_that_did_not_see_ten_thousand_items_takes_all_but_what_was_confirmed_since() {
    let mut store = listed_store();
    write_fetched_at(&mut store, &ten_thousand_below(), 0, &up_to_date("link-0"));
    let (guarded, its_directory) = (listed(&mut store, "F5050").local_item_id, listed(&mut store, "S50").local_item_id);
    let fetch_began_at_count = begin_full_listing(&mut store);
    confirm(&mut store, guarded, version(its_directory, "f5050", Some("22")), Some("e-F5050-22"));

    let began = std::time::Instant::now();
    let read_again = write_fetched_at(&mut store, &[root()], fetch_began_at_count, &up_to_date("link-1"));
    println!("a full listing that did not see ten thousand items: its last page took {:?}", began.elapsed());
    assert_eq!(read_again, ["F5050"]);
    let left: Vec<String> = every_row(&mut store).into_iter().filter_map(|row| row.cloud_item).map(|reference| reference.item_id.as_str().to_owned()).collect();
    assert_eq!(left, ["R", "S50", "F5050"]);
    assert_eq!(item(&mut store, guarded).cloud, version(its_directory, "f5050", Some("22")));
}

/// The two sides agree on what the cloud has of the item of the cloud `cloud_id`.
fn agree(store: &mut TreeStore, cloud_id: &str) -> LocalItemId {
    let mut row = listed(store, cloud_id);
    row.synced_place = row.cloud.as_ref().and_then(|cloud| cloud.place.clone());
    row.synced_content = row.cloud.as_ref().and_then(|cloud| cloud.content.clone());
    write_item(&store.conn, &row).unwrap();
    row.local_item_id
}

/// The items whose cloud version is not the synced one, a case each: new in the cloud,
/// moved there, of another content there, and removed there are among them; one the two
/// sides agree on, the root, and a parent that was never listed are not. They are read a
/// bounded number at a time, by local item id.
#[test]
fn the_items_cloud_changed_are_those_whose_cloud_version_is_not_the_synced_one() {
    let mut store = listed_store();
    write(&mut store, &[directory("D", "R", "D"), file("S", "D", "same", "1"), file("M", "D", "moved", "1"), file("C", "D", "changed", "1"), file("G", "D", "gone", "1")]);
    for id in ["D", "S", "M", "C", "G"] {
        agree(&mut store, id);
    }
    let changed = |store: &mut TreeStore| -> Vec<String> {
        let items = store.item_store().list_changed_in_cloud(None, 100).unwrap();
        items.into_iter().map(|item| item.cloud_item.unwrap().item_id.as_str().to_owned()).collect()
    };
    assert_eq!(changed(&mut store), Vec::<String>::new());

    write(&mut store, &[file("M", "R", "moved", "1"), file("C", "D", "changed", "22"), gone("G"), file("N", "U", "new", "1")]);
    assert!(bound(&mut store, "U").is_some(), "a parent that was never listed has a row");
    assert_eq!(changed(&mut store), ["M", "C", "G", "N"]);

    let first = store.item_store().list_changed_in_cloud(None, 3).unwrap();
    assert_eq!(first.len(), 3);
    let rest = store.item_store().list_changed_in_cloud(Some(first[2].local_item_id), 3).unwrap();
    assert_eq!(rest.iter().map(|item| item.cloud_item.clone().unwrap()).collect::<Vec<_>>(), [reference("N")]);

    for id in ["M", "C", "N"] {
        agree(&mut store, id);
    }
    assert_eq!(changed(&mut store), ["G"]);
}

/// The items the cloud has in a directory under one name as the cloud compares names: those
/// whose names fold to the same. The folded name is written with the name a listing gives,
/// follows a listed rename, and goes with the version of an item listed gone.
#[test]
fn the_items_of_one_folded_name_in_a_directory_of_cloud_are_found() {
    let mut store = listed_store();
    write(&mut store, &[directory("D", "R", "Docs"), file("A", "D", "Report.TXT", "1"), file("B", "D", "report.txt", "1"), file("C", "R", "REPORT.txt", "1"), file("E", "D", "other", "1")]);
    let d = listed(&mut store, "D").local_item_id;
    let found = |store: &mut TreeStore, directory: LocalItemId, name: &str| -> Vec<String> {
        let items = store.item_store().list_children_in_cloud_with_folded_name(directory, &crate::FoldedName::of(std::ffi::OsStr::new(name), crate::folded_name::ONEDRIVES)).unwrap();
        items.into_iter().map(|item| item.cloud_item.unwrap().item_id.as_str().to_owned()).collect()
    };
    assert_eq!(found(&mut store, d, "REPORT.TXT"), ["A", "B"]);
    assert_eq!(found(&mut store, ROOT, "report.txt"), ["C"]);
    assert_eq!(found(&mut store, ROOT, "DOCS"), ["D"]);

    write(&mut store, &[file("A", "D", "E\u{301}t\u{e9}", "1"), gone("B")]);
    assert_eq!((found(&mut store, d, "report.txt"), found(&mut store, d, "\u{c9}TE\u{301}")), (Vec::<String>::new(), vec!["A".to_owned()]));
}

/// What the cloud has in a directory, by name, and what it has in it and below it: as the
/// rows say, whatever the folder shows there.
#[test]
fn what_cloud_has_in_a_directory_and_below_it_is_read_from_the_rows() {
    let mut store = listed_store();
    write(&mut store, &[directory("D", "R", "D"), directory("E", "D", "E"), file("B", "D", "b", "1"), file("A", "D", "a", "1"), file("C", "E", "c", "1"), file("O", "R", "outside", "1")]);
    make_file(&mut store, ROOT, "made-here");
    let (d, e) = (listed(&mut store, "D").local_item_id, listed(&mut store, "E").local_item_id);
    let ids = |items: Vec<Item>| -> Vec<String> { items.into_iter().map(|item| item.cloud_item.unwrap().item_id.as_str().to_owned()).collect() };

    assert_eq!(ids(store.item_store().list_children_in_cloud(d).unwrap()), ["E", "A", "B"]);
    assert_eq!(ids(store.item_store().list_children_in_cloud(ROOT).unwrap()), ["D", "O"]);
    assert_eq!(ids(store.item_store().list_children_in_cloud(e).unwrap()), ["C"]);
    let mut below = ids(store.item_store().list_below_in_cloud(d).unwrap());
    below.sort();
    assert_eq!(below, ["A", "B", "C", "E"]);
    assert_eq!(store.item_store().list_below_in_cloud(e).unwrap().len(), 1);
    assert_eq!(store.item_store().list_below_in_cloud(LocalItemId::new(999)).unwrap(), Vec::new());
}

/// Whether the folder can show an item as the cloud has it, a case each. It can: its own
/// placement and that of every directory above it say so, up to the root; and the root. It
/// cannot: its own placement says no, or that of a directory above it, also one whose own
/// directory was never listed. Not known yet: a directory above it was never listed, or the
/// rows above it name each other in a circle. Not in the cloud: an item made here, and a row
/// that is a binding alone. An id with no row is refused.
#[test]
fn whether_the_folder_can_show_an_item_is_one_of_four_cases() {
    use FolderVisibility::{CanBeShown, CannotBeShown, NotInCloud, NotKnownYet};
    let mut store = listed_store();
    let skipped = |change: CloudChange, reason: SkipReason| {
        let CloudChange::Present(row) = change else { unreachable!() };
        CloudChange::Present(CloudItemState { placement: Placement::Skipped(reason), ..row })
    };
    write(
        &mut store,
        &[
            directory("D", "R", "D"),
            directory("E", "D", "E"),
            file("A", "E", "a", "1"),
            skipped(file("L", "D", "long", "1"), SkipReason::NameTooLong),
            skipped(directory("V", "R", "Vault"), SkipReason::PersonalVault),
            directory("W", "V", "W"),
            file("B", "W", "b", "1"),
            file("X", "U", "x", "1"),
            skipped(directory("S", "U", "Shared"), SkipReason::Shared),
            file("Z", "S", "z", "1"),
            directory("P", "Q", "P"),
            directory("Q", "P", "Q"),
            file("Y", "Q", "y", "1"),
        ],
    );
    let here = make_file(&mut store, ROOT, "made-here");
    for (id, visibility) in [
        ("D", CanBeShown),
        ("A", CanBeShown),
        ("L", CannotBeShown),
        ("V", CannotBeShown),
        ("W", CannotBeShown),
        ("B", CannotBeShown),
        ("S", CannotBeShown),
        ("Z", CannotBeShown),
        ("X", NotKnownYet),
        ("P", NotKnownYet),
        ("Y", NotKnownYet),
        ("U", NotInCloud),
    ] {
        let item = listed(&mut store, id).local_item_id;
        assert_eq!(store.item_store().find_folder_visibility(item).unwrap(), visibility, "{id}");
    }
    assert_eq!(store.item_store().find_folder_visibility(ROOT).unwrap(), CanBeShown);
    assert_eq!(store.item_store().find_folder_visibility(here).unwrap(), NotInCloud);
    assert!(is_refused(store.item_store().find_folder_visibility(LocalItemId::new(999))));
}

/// A full listing of `count` items in pages of 200 into `store`: a directory for every
/// hundred files, the files of a directory after it. How long each page took to write.
fn list_in_full(store: &mut TreeStore, count: usize) -> Vec<std::time::Duration> {
    let mut items = Vec::with_capacity(count + 1);
    items.push(root());
    for n in 0..count {
        let directory_id = format!("D{}", n / 100);
        if n % 100 == 0 {
            items.push(directory(&directory_id, "R", &directory_id));
        } else {
            items.push(file(&format!("F{n}"), &directory_id, &format!("f{n}"), "1"));
        }
    }
    let listing = store.item_store().begin_full_listing(CloudFileSystemId::OWN).unwrap().id;
    let pages: Vec<&[CloudChange]> = items.chunks(200).collect();
    let mut took = Vec::new();
    for (at, page) in pages.iter().enumerate() {
        let link = if at + 1 == pages.len() { up_to_date("link") } else { next_link("next") };
        let began = std::time::Instant::now();
        store.item_store().write_listed_changes(listing, page, 0, &link).unwrap();
        took.push(began.elapsed());
    }
    took
}

/// A page of 200 changes over what [`list_in_full`] listed: a hundred files moved to
/// another directory with another content, fifty gone, fifty new in a new directory.
fn page_of_changes() -> Vec<CloudChange> {
    let mut page = vec![directory("NEW", "R", "new")];
    page.extend((0..100).map(|n| file(&format!("F{}", n * 7 + 1), "D3", &format!("f{}", n * 7 + 1), "22")));
    page.extend((0..50).map(|n| gone(&format!("F{}", n * 7 + 2))));
    page.extend((0..49).map(|n| file(&format!("G{n}"), "NEW", &format!("g{n}"), "1")));
    page
}

/// The cost of a page, measured in the build the tests run in and printed: a full listing
/// of 100 000 items in pages of 200, and a page of 200 changes over 1 000 rows and over
/// 100 000, in memory and in a store on disk. Run by hand, once:
/// `cargo test -p k1drive-tree a_page_costs -- --ignored --nocapture`.
/// What it holds: a page over a hundred times the rows does not cost ten times as much.
#[test]
#[ignore = "a measurement: it lists 100 000 items three times"]
fn a_page_costs_the_same_whatever_the_store_holds() {
    let mean = |took: &[std::time::Duration]| took.iter().sum::<std::time::Duration>() / took.len() as u32;
    let page = page_of_changes();
    let measure = |what: &str, small: &mut TreeStore, large: &mut TreeStore| {
        small.set_drive_id("d1").unwrap();
        large.set_drive_id("d1").unwrap();
        list_in_full(small, 1_000);
        let listing = list_in_full(large, 100_000);
        println!("{what}: a full listing of 100 000 items in {} pages of 200 took {:?}; a page took {:?} on average over the first fifty and {:?} over the last fifty", listing.len(), listing.iter().sum::<std::time::Duration>(), mean(&listing[..50]), mean(&listing[listing.len() - 50..]));
        let mut took = Vec::new();
        for store in [small, large] {
            let listing = store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
            let began = std::time::Instant::now();
            store.item_store().write_listed_changes(listing.id, &page, listing.began_at_count, &up_to_date("link-2")).unwrap();
            took.push(began.elapsed());
        }
        println!("{what}: a page of {} changes took {:?} over 1 000 rows and {:?} over 100 000", page.len(), took[0], took[1]);
        assert!(took[1] < took[0] * 10, "{what}: the cost of a page grew with the rows of the store");
        assert!(mean(&listing[listing.len() - 50..]) < mean(&listing[..50]) * 10, "{what}: the pages of a full listing grew dearer as the store filled");
    };
    measure("in memory", &mut TreeStore::in_memory().unwrap(), &mut TreeStore::in_memory().unwrap());
    // On disk, below the build's own directory.
    let dir = tempfile::tempdir_in(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target")).unwrap();
    measure("on disk", &mut TreeStore::open(&dir.path().join("small.sqlite")).unwrap(), &mut TreeStore::open(&dir.path().join("large.sqlite")).unwrap());
}

/// What the cloud confirmed of an item, written into its row.
mod confirmed_cloud_version;
/// A page says which listing it is a page of.
mod listing_under_way;
/// A row a page leaves to be read again, against all else a page or its end can do.
mod outdated_row;
/// The pages of a shortcut's listing.
mod shared_folder_pages;
/// The duplicate numbers a listing that ends gives, under Google Drive's rule of names.
mod duplicate_numbers;

/// A file the cloud gives no valid size of is written, and not shown, whether it is new or was
/// shown before; the rest of the page is as it was listed. A size that came right shows it.
#[test]
fn a_file_with_no_valid_size_is_not_shown_until_it_has_one() {
    let sizeless = |change: CloudChange| match change {
        CloudChange::Present(state) => CloudChange::Present(CloudItemState { content: state.content.clone().map(|content| CloudContent { size: None, ..content }), ..state }),
        other => panic!("{other:?}"),
    };
    let mut store = listed_store();
    let listing = store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
    let page = [file("A", "R", "a.txt", "one"), file("B", "R", "b.txt", "two")];
    let outcome = store.item_store().write_listed_changes(listing.id, &page, listing.began_at_count, &up_to_date("link-1")).unwrap();
    assert_eq!(outcome.changes, [ListedChangeOutcome::Written; 2]);

    let listing = store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
    let page = [sizeless(file("A", "R", "a.txt", "one more")), sizeless(file("N", "R", "new.onetoc2", "new")), file("B", "R", "b.txt", "two more")];
    let outcome = store.item_store().write_listed_changes(listing.id, &page, listing.began_at_count, &up_to_date("link-2")).unwrap();
    assert_eq!((outcome.changes.as_slice(), outcome.is_cursor_written()), (&[ListedChangeOutcome::Written; 3][..], true));
    let placement = |store: &mut TreeStore, id: &str| store.item_store().find_bound_item(&reference(id)).unwrap().unwrap().placement;
    assert_eq!(["A", "N", "B"].map(|id| placement(&mut store, id)), [Placement::Skipped(SkipReason::NoValidSize), Placement::Skipped(SkipReason::NoValidSize), Placement::Placed]);
    let not_shown = store.read_items(|items| items.list_items_not_shown(None, 10)).unwrap();
    assert_eq!(not_shown.iter().map(|item| item.reason).collect::<Vec<_>>(), [SkipReason::NoValidSize; 2], "Issues lists both");

    let listing = store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
    store.item_store().write_listed_changes(listing.id, &[file("A", "R", "a.txt", "one more")], listing.began_at_count, &up_to_date("link-3")).unwrap();
    assert_eq!(placement(&mut store, "A"), Placement::Placed);
}

/// A row of a file that is not shown has 0 where it has no size: the file comes into the folder with a
/// size of the cloud's and never with that 0, whatever kept it out.
#[test]
fn the_0_of_a_row_with_no_valid_size_is_never_taken_for_the_size_of_a_shown_file() {
    let mut store = listed_store();
    let mut list = |change: CloudChange| {
        let listing = store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
        store.item_store().write_listed_changes(listing.id, &[change], listing.began_at_count, &up_to_date("link")).unwrap();
        let row = store.item_store().find_bound_item(&reference("A")).unwrap().unwrap();
        (row.placement, row.cloud.and_then(|cloud| cloud.content).map(|content| content.size()))
    };
    let CloudChange::Present(state) = file("A", "R", "a.txt", "one") else { panic!("a file") };
    let sizeless = |placement: Placement| CloudChange::Present(CloudItemState { placement, content: state.content.clone().map(|content| CloudContent { size: None, ..content }), ..state.clone() });
    let (too_long, no_valid_size) = (Placement::Skipped(SkipReason::NameTooLong), Placement::Skipped(SkipReason::NoValidSize));
    assert_eq!(list(sizeless(too_long)), (too_long, Some(0)));
    assert_eq!(list(sizeless(Placement::Placed)), (no_valid_size, Some(0)), "renamed in the cloud, its content as it was");
    assert_eq!(list(sizeless(Placement::Placed)), (no_valid_size, Some(0)), "named again");
    assert_eq!(list(file("A", "R", "a.txt", "one")), (Placement::Placed, Some(3)));
    assert_eq!(list(sizeless(Placement::Placed)), (Placement::Placed, Some(3)), "its size is known by now");
}

/// The service's own reason stays: an item of it is not shown whatever its size.
#[test]
fn a_reason_the_cloud_gave_stays_for_a_file_with_no_valid_size() {
    let mut store = listed_store();
    let CloudChange::Present(state) = file("V", "R", "v", "v") else { panic!("a file") };
    let vault = CloudItemState { placement: Placement::Skipped(SkipReason::PersonalVault), content: state.content.clone().map(|content| CloudContent { size: None, ..content }), ..state };
    let listing = store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
    store.item_store().write_listed_changes(listing.id, &[CloudChange::Present(vault)], listing.began_at_count, &up_to_date("link-1")).unwrap();
    assert_eq!(store.item_store().find_bound_item(&reference("V")).unwrap().unwrap().placement, Placement::Skipped(SkipReason::PersonalVault));
}
