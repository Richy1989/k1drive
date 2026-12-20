use k1drive_tree::{CloudItemId, CloudItemKind, CloudItemReference, DriveId};

use super::*;

fn reference(id: &str) -> CloudItemReference {
    CloudItemReference { drive_id: DriveId::new("D").unwrap(), item_id: CloudItemId::new(id) }
}

/// The file `id` in the root under `name`, as its service placed it.
fn state(id: &str, name: &str, placement: Placement) -> CloudItemState {
    CloudItemState { item: reference(id), parent: Some(reference("R")), name: name.into(), kind: CloudItemKind::File, content: None, item_tag: None, placement, child_count: None, created_at: None, web_link_extension: None, shortcut_target: None }
}

fn placement_of(change: CloudChange) -> Placement {
    let CloudChange::Present(state) = change else { panic!("{change:?}") };
    state.placement
}

#[test]
fn the_folders_reasons_are_added_to_the_services_own() {
    let cases = [
        (state("1", &"я".repeat(128), Placement::Placed), Placement::Skipped(SkipReason::NameTooLong)),
        (state("2", ".k1drive-new-1", Placement::Placed), Placement::Skipped(SkipReason::ReservedName)),
        (state("3", "..", Placement::Placed), Placement::Skipped(SkipReason::Unsupported)),
        (state("4", "a.txt", Placement::Placed), Placement::Placed),
        (state("5", "a.txt", Placement::Skipped(SkipReason::Shared)), Placement::Skipped(SkipReason::Shared)),
        (state("6", ".k1drive-new-1", Placement::Skipped(SkipReason::PersonalVault)), Placement::Skipped(SkipReason::PersonalVault)),
    ];
    for (state, placement) in cases {
        let id = state.item.item_id.clone();
        assert_eq!(placement_of(place_in_folder(CloudChange::Present(state))), placement, "{id:?}");
    }
}

/// A web link's name is as long as the folder shows it, with its extension.
#[test]
fn a_web_links_name_is_too_long_with_its_extension() {
    let web_link = |name: &str| CloudItemState { web_link_extension: Some(".gsheet.html".to_owned()), ..state("7", name, Placement::Placed) };
    assert_eq!(placement_of(place_in_folder(CloudChange::Present(web_link(&"a".repeat(243))))), Placement::Placed, "255 bytes with it");
    assert_eq!(placement_of(place_in_folder(CloudChange::Present(web_link(&"a".repeat(244))))), Placement::Skipped(SkipReason::NameTooLong));
}

/// An item id that could name something else (`usable_id`) keeps the item out of the
/// folder, whatever its service says.
#[test]
fn an_id_that_cannot_be_a_file_name_is_not_placed() {
    for id in ["", ".", "..", "a/b", "a\0b"] {
        assert_eq!(placement_of(place_in_folder(CloudChange::Present(state(id, "ok.txt", Placement::Skipped(SkipReason::Shared))))), Placement::Skipped(SkipReason::Unsupported), "{id:?}");
    }
    assert_eq!(placement_of(place_in_folder(CloudChange::Present(state("8F6C!101", "ok.txt", Placement::Placed)))), Placement::Placed);
}

#[test]
fn the_root_and_a_removal_are_left_as_the_service_said_them() {
    let root = CloudChange::Root(CloudItemState { parent: None, name: String::new(), kind: CloudItemKind::Directory, ..state("R", "", Placement::Placed) });
    assert_eq!(place_in_folder(root.clone()), root);
    let removed = CloudChange::Removed(CloudItemId::new(".."));
    assert_eq!(place_in_folder(removed.clone()), removed);
}

mod listed_into_items {
    //! The changes the cloud implementation reads of the fake OneDrive's feed, placed in
    //! the folder, given to the entry that writes a listing into the rows of `items`
    //! (`ItemStore::write_listed_changes`): the rows then say what the fake OneDrive has.
    //! The pages are asked for as a cycle asks for them, one after the other until the one
    //! that is up to date; nothing is staged in between.

    use k1drive_cloud::{ChangeCursor, ChangeFeedFrom, ChangePageEnd, CloudDrive};
    use k1drive_onedrive::OneDrive;
    use k1drive_tree::{CloudChange, CloudItemKind, CloudItemState, ContentVersion, FolderVisibility, ItemKind, ListedChangeOutcome, CloudFileSystemId, ListingUnderWay, Placement, TreeStore};

    use super::{place_in_folder, reference};
    use crate::fake_onedrive::{FakeGraph, FakeItem, ROOT};

    fn folder(id: &str, parent: &str, name: &str) -> FakeItem {
        FakeItem { id: id.into(), parent: Some(parent.into()), name: name.into(), folder: true, content: Vec::new(), hash: None, size: 0, item_tag: format!("e-{id}"), content_tag: format!("c-{id}"), mtime: 0 }
    }

    fn drive(graph: &FakeGraph) -> OneDrive {
        OneDrive::new(graph.client())
    }

    /// Lists the fake's drive from `from` until it is up to date, as the listing `listing`
    /// the store began, each page written as it comes with what followed it. Nothing was
    /// confirmed meanwhile, so every change is written and nothing is to be read again.
    async fn list(graph: &FakeGraph, store: &mut TreeStore, listing: &ListingUnderWay, mut from: ChangeFeedFrom) -> ChangeCursor {
        let drive = drive(graph);
        loop {
            let page = drive.read_changes(&from).await.unwrap();
            let changes: Vec<CloudChange> = page.changes.into_iter().map(place_in_folder).collect();
            let outcome = store.item_store().write_listed_changes(listing.id, &changes, listing.began_at_count, &page.end).unwrap();
            assert_eq!(outcome.changes, vec![ListedChangeOutcome::Written; changes.len()]);
            assert!(outcome.is_cursor_written());
            match page.end {
                ChangePageEnd::NextPage(next) => from = ChangeFeedFrom::Cursor(next),
                ChangePageEnd::UpToDate(cursor) => return cursor,
            }
        }
    }

    /// Each of `ids` has in its row what the fake has of it: its kind, its directory, its
    /// name, for a file its content, and its item tag.
    fn assert_rows_say_what_the_fake_has(graph: &FakeGraph, store: &mut TreeStore, ids: &[&str]) {
        for id in ids {
            let fake = graph.with(|cloud| cloud.item(id).cloned()).unwrap_or_else(|| panic!("the fake has no item {id}"));
            let row = store.item_store().find_bound_item(&reference(id)).unwrap().unwrap_or_else(|| panic!("the item {id} has no row"));
            let cloud = row.cloud.clone().unwrap_or_else(|| panic!("the row of {id} has no cloud version"));
            let place = cloud.place.unwrap();
            let directory = store.item_store().find_item(place.parent_local_item_id).unwrap().unwrap();
            assert_eq!(directory.cloud_item, Some(reference(fake.parent.as_deref().unwrap())), "the directory of {id}");
            assert_eq!(place.name.to_str(), Some(fake.name.as_str()), "the name of {id}");
            assert_eq!(row.kind, if fake.folder { ItemKind::Directory } else { ItemKind::File }, "the kind of {id}");
            let content = (!fake.folder).then(|| ContentVersion::Hashed { size: fake.size, mtime: fake.mtime, mtime_nsec: 0, hash: fake.hash.clone().map(Into::into), content_tag: Some(fake.content_tag.as_str().into()) });
            assert_eq!(cloud.content, content, "the content of {id}");
            assert_eq!(row.cloud_item_tag, Some(fake.item_tag.as_str().into()), "the item tag of {id}");
            assert_eq!(store.item_store().find_folder_visibility(row.local_item_id).unwrap(), FolderVisibility::CanBeShown, "{id}");
        }
        // Nothing is agreed on yet, so every item the cloud has is one that it changed.
        let listed = store.item_store().list_changed_in_cloud(None, 1000).unwrap();
        let mut listed: Vec<String> = listed.into_iter().filter(|item| item.cloud.is_some()).map(|item| item.cloud_item.unwrap().item_id.as_str().to_owned()).collect();
        listed.sort();
        let mut expected: Vec<String> = ids.iter().map(|id| (*id).to_owned()).collect();
        expected.sort();
        assert_eq!(listed, expected);
    }

    #[test]
    fn a_notebook_the_fake_onedrive_lists_is_one_file_with_what_is_in_it_below() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let graph = FakeGraph::start().await;
            graph.with(|cloud| cloud.add_notebook("N", ROOT, "IT"));
            let page = drive(&graph).read_changes(&ChangeFeedFrom::Beginning).await.unwrap();
            let changes: Vec<CloudChange> = page.changes.into_iter().map(place_in_folder).collect();
            let said_of = |id: &str| -> Vec<CloudItemState> {
                changes.iter().filter(|change| change.item_id().as_str() == id).map(|change| match change {
                    CloudChange::Present(state) => state.clone(),
                    other => panic!("{id}: {other:?}"),
                }).collect()
            };
            let [notebook] = &said_of("N")[..] else { panic!("{changes:?}") };
            assert_eq!((k1drive_tree::name_in_store_of(notebook).to_str(), notebook.kind, notebook.placement), (Some("IT.onenote.html"), CloudItemKind::File, Placement::Placed));
            for (inside, parent) in [("NS", "N"), ("NG", "N"), ("NGS", "NG"), ("NB", "N"), ("NBS", "NB")] {
                let [item] = &said_of(inside)[..] else { panic!("{inside}: {changes:?}") };
                assert_eq!(item.parent.as_ref().map(|at| at.item_id.as_str()), Some(parent), "{inside}");
            }
        });
    }

    /// A drive listed in full, and then its changes: a file moved and renamed, another
    /// edited, a folder deleted with what is in it, a file and a folder made.
    #[test]
    fn the_rows_of_items_say_what_the_fake_onedrive_has_after_a_full_listing_and_after_its_changes() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let graph = FakeGraph::start().await;
            graph.with(|cloud| {
                cloud.add(folder("DOCS", ROOT, "Docs"));
                cloud.add(folder("OLD", "DOCS", "Old"));
                cloud.add_file("A", "DOCS", "a.txt", b"alpha");
                cloud.add_file("B", ROOT, "b.txt", b"beta");
                cloud.add_file("C", "OLD", "c.txt", b"gamma");
            });
            let mut store = TreeStore::in_memory().unwrap();
            store.set_drive_id("D").unwrap();

            let full = store.item_store().begin_full_listing(CloudFileSystemId::OWN).unwrap();
            let cursor = list(&graph, &mut store, &full, ChangeFeedFrom::Beginning).await;
            assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), Some(cursor.clone()));
            assert_eq!(store.item_store().find_listing_under_way(CloudFileSystemId::OWN).unwrap(), None);
            let root = store.item_store().find_bound_item(&reference(ROOT)).unwrap().unwrap();
            assert_eq!(root.local_item_id, k1drive_tree::LocalItemId::ROOT);
            assert_rows_say_what_the_fake_has(&graph, &mut store, &["DOCS", "OLD", "A", "B", "C"]);

            graph.with(|cloud| {
                cloud.rename("A", ROOT, "moved.txt");
                cloud.edit("B", b"another content");
                cloud.trash("OLD");
                cloud.add(folder("NEW", ROOT, "New"));
                cloud.add_file("N", "NEW", "n.txt", b"new");
            });
            let changes = store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
            let next_cursor = list(&graph, &mut store, &changes, ChangeFeedFrom::Cursor(cursor.clone())).await;
            assert_ne!(next_cursor, cursor);
            assert_rows_say_what_the_fake_has(&graph, &mut store, &["DOCS", "A", "B", "NEW", "N"]);
            for gone in ["OLD", "C"] {
                assert_eq!(store.item_store().find_bound_item(&reference(gone)).unwrap(), None, "{gone} is gone from the cloud, and nothing here kept its row");
            }
        });
    }
}
