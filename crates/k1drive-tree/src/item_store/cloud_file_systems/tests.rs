use super::*;
use crate::item_store::tests::listed_drive::{in_other_drive, listed_directory, listed_file, listed_gone, listed_root, listed_shortcut, other_reference, reference, store_with_listed_root, write_listing_of_changes};
use crate::item_store::tests::shared_folder::{find_shared_folder, shared_folder_id, write_full_listing, SharedFolder};
use crate::item_store::tests::shown_items::{assert_rules_hold, show};
use crate::item_store::tests::{is_refused, is_refused_by_schema, make_directory, make_file, place};
use crate::model::{ChangePageEnd, Item, ItemPlace, LocalVersionChange};
use crate::sync_plan::ItemVersions;
use crate::{StepCommitOutcome, TreeStore};

const ROOT: LocalItemId = LocalItemId::ROOT;

/// The place the cloud has the row at.
fn cloud_place(row: &Item) -> Option<&ItemPlace> {
    row.cloud.as_ref().and_then(|cloud| cloud.place.as_ref())
}

#[test]
fn the_accounts_own_file_system_is_there_from_the_stores_making() {
    let mut store = TreeStore::in_memory().unwrap();
    assert_eq!(store.item_store().reader().find_own_drive().unwrap(), None);
    let is_known = |store: &mut TreeStore| store.item_store().reader().read_cloud_file_systems().unwrap().find(CloudFileSystemId::OWN).is_some();
    assert!(!is_known(&mut store), "its folder is not known yet");
    store.set_drive_id("d1").unwrap();
    assert_eq!(store.item_store().reader().find_own_drive().unwrap(), DriveId::new("d1"));
    write_full_listing(&mut store, CloudFileSystemId::OWN, &[listed_root()], "link");
    let own = store.item_store().reader().read_cloud_file_systems().unwrap().find(CloudFileSystemId::OWN).cloned();
    assert_eq!(own, Some(CloudFileSystem { id: CloudFileSystemId::OWN, folder: reference("R"), shown_at: ROOT, inside: None }));
    assert!(is_refused_by_schema(store.conn.execute("DELETE FROM cloud_file_systems", []).map_err(TreeError::from)));
}

#[test]
fn a_file_system_goes_with_its_shortcut_and_its_rows_are_the_accounts_own() {
    let mut shared = SharedFolder::listed();
    let directory = shared.show_directory("D", "T", "d");
    let file = shared.show_file("F", "D", "f");
    let made = make_file(&mut shared.store, directory, "made");
    let listing = shared.store.item_store().begin_full_listing(shared.id).unwrap();
    let in_part = [in_other_drive(listed_file("X", "E", "x", (3, "h-x"), "e-X"))];
    shared.store.item_store().write_listed_changes(listing.id, &in_part, listing.began_at_count, &ChangePageEnd::NextPage("page-2".into())).unwrap();

    write_listing_of_changes(&mut shared.store, &[listed_gone("S")]);
    assert_eq!(find_shared_folder(&mut shared.store, "T"), None);
    assert_eq!(shared.find("X"), None, "what its listing wrote in part goes at once, with no full listing");
    for item in [directory, file, made] {
        let row = shared.row(item);
        assert_eq!((row.cloud.is_some(), row.cloud_file_system), (false, CloudFileSystemId::OWN), "{row:?}");
        assert!(row.local.is_some(), "the plan takes it off the folder, or sends it into the account's own files");
    }
    assert_eq!(shared.store.item_store().reader().list_full_listings_requested().unwrap(), []);
    assert_rules_hold(&mut shared.store);

    // Added again, the folder is a new file system, listed from its beginning.
    write_listing_of_changes(&mut shared.store, &[listed_shortcut("S2", "R", "shared", "T")]);
    let again = shared_folder_id(&mut shared.store, "T");
    assert_ne!(again, shared.id, "an id is not given twice");
    assert_eq!(shared.store.change_cursor(again).unwrap(), None);
}

/// The account removes a shortcut and adds one to the same folder again, under another name: in
/// one listing, in one page or in two, in any order.
#[test]
fn a_file_system_stays_while_its_shortcut_is_replaced_within_one_listing() {
    let (gone, comes) = (listed_gone("S"), listed_shortcut("S2", "R", "again", "T"));
    for (what, pages) in [("one page", vec![vec![gone.clone(), comes.clone()]]), ("gone first", vec![vec![gone.clone()], vec![comes.clone()]]), ("come first", vec![vec![comes], vec![gone]])] {
        let mut shared = SharedFolder::listed();
        let file = shared.show_file("F", "T", "f");
        let before = shared.row(file);
        let listing = shared.store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
        for (at, page) in pages.iter().enumerate() {
            let end = if at + 1 == pages.len() { ChangePageEnd::UpToDate("link-2".into()) } else { ChangePageEnd::NextPage("page-2".into()) };
            shared.store.item_store().write_listed_changes(listing.id, page, listing.began_at_count, &end).unwrap();
        }
        let directory = shared.row(shared.shortcut);
        assert_eq!((directory.cloud_item.clone(), cloud_place(&directory)), (Some(reference("S2")), Some(&place(ROOT, "again"))), "{what}");
        assert_eq!(directory.local.unwrap().place, Some(place(ROOT, "shared")), "{what}: the plan renames it");
        assert_eq!(shared_folder_id(&mut shared.store, "T"), shared.id, "{what}");
        assert_eq!(shared.store.change_cursor(shared.id).unwrap(), Some("folder-link".into()), "{what}: it is not listed anew");
        assert_eq!(shared.row(file), before, "{what}");
        assert_eq!(shared.store.item_store().find_bound_item(&reference("S")).unwrap(), None, "{what}");
        assert_rules_hold(&mut shared.store);
    }
}

/// What the account's listing says of a shortcut on one page, gone, and on the next, added again, no
/// commit between the two decides: one of a removal in another shared folder, of another shortcut,
/// of a directory that holds one. The folder keeps its rows, its downloads and its pin.
#[test]
fn a_commit_of_a_removal_takes_the_file_systems_it_removed_and_no_other() {
    let mut shared = SharedFolder::listed();
    let file = shared.show_file("F", "T", "f");
    let downloaded = ItemVersions::of(&shared.row(file));
    assert_eq!(shared.store.item_store().commit_download_content(&downloaded, None).unwrap(), StepCommitOutcome::Written);
    let made = make_file(&mut shared.store, shared.shortcut, "made");
    shared.store.item_store().set_item_pin(shared.shortcut, true).unwrap();
    write_listing_of_changes(&mut shared.store, &[listed_shortcut("S2", "R", "second", "U"), listed_directory("P", "R", "p", "e-P"), listed_shortcut("S3", "P", "third", "V")]);
    let [second, above, third] = ["S2", "P", "S3"].map(|item_id| show(&mut shared.store, item_id));
    for (folder, directory) in [("U", "E"), ("V", "G")] {
        let id = shared_folder_id(&mut shared.store, folder);
        write_full_listing(&mut shared.store, id, &[in_other_drive(listed_directory(directory, folder, "in-it", "e-1"))], "link");
    }
    let in_second = shared.show("E");
    let before = [shared.row(file), shared.row(made)];
    assert_eq!(before[0].content_presence, crate::ContentPresence::OnDisk);
    let is_kept = |shared: &mut SharedFolder, when: &str| {
        assert_eq!(find_shared_folder(&mut shared.store, "T").map(|found| (found.id, found.shown_at)), Some((shared.id, shared.shortcut)), "{when}");
        assert_eq!([shared.row(file), shared.row(made)], before, "{when}");
        assert!(shared.store.item_store().reader().is_pinned(file).unwrap(), "{when}");
    };

    let listing = shared.store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
    shared.store.item_store().write_listed_changes(listing.id, &[listed_gone("S")], listing.began_at_count, &ChangePageEnd::NextPage("page-2".into())).unwrap();
    is_kept(&mut shared, "its shortcut named gone");

    shared.remove(in_second);
    let removed = ItemVersions::of(&shared.row(in_second));
    assert_eq!(shared.store.item_store().commit_send_directory_removal(&removed, &[]).unwrap(), StepCommitOutcome::Written);
    is_kept(&mut shared, "a removal in another shared folder");
    assert!(find_shared_folder(&mut shared.store, "U").is_some());

    shared.remove(second);
    let removed = ItemVersions::of(&shared.row(second));
    assert_eq!(shared.store.item_store().commit_send_shortcut_removal(&removed).unwrap(), StepCommitOutcome::Written);
    is_kept(&mut shared, "the removal of another shortcut");
    assert_eq!(find_shared_folder(&mut shared.store, "U"), None);

    shared.remove(third);
    shared.remove(above);
    let [removed, below] = [above, third].map(|item| ItemVersions::of(&shared.row(item)));
    assert_eq!(shared.store.item_store().commit_send_directory_removal(&removed, &[below]).unwrap(), StepCommitOutcome::Written);
    is_kept(&mut shared, "the removal of a directory that holds another");
    assert_eq!(find_shared_folder(&mut shared.store, "V"), None);

    shared.store.item_store().write_listed_changes(listing.id, &[listed_shortcut("S4", "R", "shared", "T")], listing.began_at_count, &ChangePageEnd::UpToDate("link-2".into())).unwrap();
    is_kept(&mut shared, "added again");
    assert_rules_hold(&mut shared.store);
    assert_eq!(shared.row(shared.shortcut).cloud_item, Some(reference("S4")));
}

/// The shared folder of the fixture with `B` in it, shown with the file `C` in it, and then shared
/// by itself: the row of the directory, of the file, and the inner file system.
fn shared_folder_with_one_inside() -> (SharedFolder, [LocalItemId; 2], CloudFileSystemId) {
    let mut shared = SharedFolder::listed();
    let directory = shared.show_directory("B", "T", "b");
    let file = shared.show_file("C", "B", "c");
    write_listing_of_changes(&mut shared.store, &[listed_shortcut("S2", "R", "inner", "B")]);
    let inner = shared_folder_id(&mut shared.store, "B");
    (shared, [directory, file], inner)
}

#[test]
fn a_shortcut_to_a_folder_the_outer_one_shows_takes_its_directory() {
    let (mut shared, [directory, file], inner) = shared_folder_with_one_inside();
    let row = shared.row(directory);
    assert_eq!((row.cloud_item.clone(), cloud_place(&row), row.cloud_file_system), (Some(reference("S2")), Some(&place(ROOT, "inner")), CloudFileSystemId::OWN));
    assert_eq!(row.local.unwrap().place, Some(place(shared.shortcut, "b")), "the directory here is the same one, which the plan moves");
    let found = find_shared_folder(&mut shared.store, "B").unwrap();
    assert_eq!((found.shown_at, found.inside), (directory, Some(shared.id)));
    let in_it = shared.row(file);
    assert_eq!((cloud_place(&in_it), in_it.cloud_file_system), (Some(&place(directory, "c")), inner));
    // The owner's folder has a row of its own in the outer one, which is not shown.
    let folder_row = shared.find("B").unwrap();
    assert!(folder_row.is_shown_at_shortcut() && folder_row.local.is_none());
    assert_eq!((cloud_place(&folder_row), folder_row.cloud_file_system), (Some(&place(shared.shortcut, "b")), shared.id));
    assert_rules_hold(&mut shared.store);
}

/// The pin of a directory holds on as its folder gets a shortcut, as that shortcut is replaced by
/// another, and as it goes and the directory is the outer folder's again; and goes when the folder
/// does.
#[test]
fn a_pin_stays_with_the_directory_a_shared_folder_is_shown_at() {
    let mut shared = SharedFolder::listed();
    let directory = shared.show_directory("B", "T", "b");
    let file = shared.show_file("C", "B", "c");
    shared.store.item_store().set_item_pin(directory, true).unwrap();
    let is_pinned = |shared: &mut SharedFolder| (shared.store.item_store().reader().is_pinned(file).unwrap(), shared.store.item_store().reader().count_pins().unwrap());
    write_listing_of_changes(&mut shared.store, &[listed_shortcut("S2", "R", "inner", "B")]);
    assert_eq!(is_pinned(&mut shared), (true, 1));

    let listing = shared.store.item_store().begin_delta_listing(CloudFileSystemId::OWN).unwrap();
    shared.store.item_store().write_listed_changes(listing.id, &[listed_gone("S2")], listing.began_at_count, &ChangePageEnd::NextPage("page-2".into())).unwrap();
    shared.store.item_store().write_listed_changes(listing.id, &[listed_shortcut("S3", "R", "inner", "B")], listing.began_at_count, &ChangePageEnd::UpToDate("link-2".into())).unwrap();
    assert_eq!(is_pinned(&mut shared), (true, 1), "replaced");
    write_listing_of_changes(&mut shared.store, &[listed_gone("S3")]);
    assert_eq!(is_pinned(&mut shared), (true, 1), "in the outer folder again");

    shared.store.item_store().set_item_pin(shared.shortcut, true).unwrap();
    write_listing_of_changes(&mut shared.store, &[listed_gone("S")]);
    assert_eq!(is_pinned(&mut shared), (false, 0));
}

/// The shortcut to the inner folder goes: its directory is in the outer folder again, with all that
/// is in it, what was made here included, and the outer folder is listed whole next.
#[test]
fn what_is_in_a_folder_inside_another_is_the_outer_ones_once_its_shortcut_is_gone() {
    let (mut shared, [directory, file], inner) = shared_folder_with_one_inside();
    write_full_listing(&mut shared.store, inner, &[in_other_drive(listed_file("C", "B", "c", (3, "h-C"), "e-C"))], "inner-link");
    let made = make_file(&mut shared.store, directory, "made");
    shared.list(&[in_other_drive(listed_directory("B", "T", "b2", "e-B2"))]);

    write_listing_of_changes(&mut shared.store, &[listed_gone("S2")]);
    assert_eq!(find_shared_folder(&mut shared.store, "B"), None);
    let row = shared.row(directory);
    assert_eq!((row.cloud_item.clone(), cloud_place(&row), row.cloud_file_system), (Some(other_reference("B")), Some(&place(shared.shortcut, "b2")), shared.id));
    assert!(row.local.is_some() && !row.is_shown_at_shortcut());
    let in_it = shared.row(file);
    assert_eq!((cloud_place(&in_it), in_it.cloud_file_system), (Some(&place(directory, "c")), shared.id));
    assert_eq!(shared.row(made).cloud_file_system, shared.id, "sent into the owner's folder still");
    assert_eq!(shared.store.item_store().reader().list_full_listings_requested().unwrap(), [shared.id]);
    assert_rules_hold(&mut shared.store);
}

/// A directory comes into another file system with what is below it: what the cloud has in it, at
/// any depth, and what was made in it here; and nothing beside it.
#[test]
fn a_directory_takes_what_is_below_it_into_another_file_system() {
    let mut shared = SharedFolder::listed();
    let directory = shared.show_directory("D", "T", "d");
    let below = shared.show_directory("E", "D", "e");
    let file = shared.show_file("F", "E", "f");
    let beside = shared.show_file("G", "T", "g");
    let made = make_directory(&mut shared.store, below, "made");
    let made_in_it = make_file(&mut shared.store, made, "new");
    let taken = take_below(&shared.store.conn, directory, CloudFileSystemId::OWN, Seen::AsItWas).unwrap();
    assert_eq!(taken, 4);
    assert_eq!([below, file, made, made_in_it].map(|item| shared.row(item).cloud_file_system), [CloudFileSystemId::OWN; 4]);
    assert_eq!([directory, beside].map(|item| shared.row(item).cloud_file_system), [shared.id; 2]);
    assert_eq!(take_below(&shared.store.conn, directory, CloudFileSystemId::OWN, Seen::AsItWas).unwrap(), 0);
}

#[test]
fn a_row_a_file_system_is_shown_at_is_not_deleted() {
    let shared = SharedFolder::listed();
    assert!(is_refused_by_schema(shared.store.conn.execute("DELETE FROM items WHERE local_item_id = ?1", [shared.shortcut.as_i64()]).map_err(TreeError::from)));
    assert!(is_refused_by_schema(shared.store.conn.execute("DELETE FROM items WHERE local_item_id = ?1", [ROOT.as_i64()]).map_err(TreeError::from)));
}

/// The shortcut's row says another target: a shortcut's folder never changes, and the directory
/// keeps the one it shows.
#[test]
fn a_shortcut_that_shows_a_folder_is_left_whatever_its_target_is_said_to_be() {
    let mut shared = SharedFolder::listed();
    let file = shared.show_file("F", "T", "f");
    write_listing_of_changes(&mut shared.store, &[listed_shortcut("S", "R", "shared", "T2")]);
    assert_eq!((find_shared_folder(&mut shared.store, "T").map(|shared| shared.id), find_shared_folder(&mut shared.store, "T2")), (Some(shared.id), None));
    assert!(shared.row(file).cloud.is_some());
}

/// A store that was lost: the check at start binds the shortcut's directory by its mark, says the
/// folder shown there, and what is in it is the folder's before any listing.
#[test]
fn a_folder_shown_by_a_mark_is_the_one_the_listing_finds() {
    let mut store = TreeStore::in_memory().unwrap();
    store.set_drive_id("d1").unwrap();
    let directory = make_directory(&mut store, ROOT, "shared");
    let file = make_file(&mut store, directory, "f");
    store.item_store().bind_item(directory, &reference("S")).unwrap();
    store.item_store().show_shared_folder_by_mark(directory, &other_reference("T")).unwrap();
    store.item_store().show_shared_folder_by_mark(directory, &other_reference("T")).unwrap();
    let shared = find_shared_folder(&mut store, "T").unwrap();
    assert_eq!(shared.shown_at, directory);
    assert_eq!(store.item_store().find_item(file).unwrap().unwrap().cloud_file_system, shared.id);

    write_full_listing(&mut store, CloudFileSystemId::OWN, &[listed_root(), listed_shortcut("S", "R", "shared", "T")], "link");
    assert_eq!(find_shared_folder(&mut store, "T"), Some(shared));
    assert_rules_hold(&mut store);
}

/// The account's first listing after the store was lost has yet to name the shortcut of a folder
/// shown by its mark: a removal committed between two of its pages leaves the folder.
#[test]
fn a_folder_shown_by_a_mark_stays_while_its_shortcut_is_not_listed_yet() {
    let mut store = TreeStore::in_memory().unwrap();
    store.set_drive_id("d1").unwrap();
    let directory = make_directory(&mut store, ROOT, "shared");
    let file = make_file(&mut store, directory, "f");
    store.item_store().bind_item(directory, &reference("S")).unwrap();
    store.item_store().show_shared_folder_by_mark(directory, &other_reference("T")).unwrap();
    store.item_store().set_item_pin(directory, true).unwrap();
    let shared = find_shared_folder(&mut store, "T");
    let before = store.item_store().find_item(file).unwrap();
    let listing = store.item_store().begin_full_listing(CloudFileSystemId::OWN).unwrap();
    let page = [listed_root(), listed_directory("D", "R", "d", "e-D")];
    store.item_store().write_listed_changes(listing.id, &page, listing.began_at_count, &ChangePageEnd::NextPage("page-2".into())).unwrap();
    let removed = show(&mut store, "D");
    store.item_store().apply(&LocalVersionChange::Removed { item: removed }).unwrap();
    let removed = ItemVersions::of(&store.item_store().find_item(removed).unwrap().unwrap());
    assert_eq!(store.item_store().commit_send_directory_removal(&removed, &[]).unwrap(), StepCommitOutcome::Written);

    assert!(shared.is_some());
    assert_eq!((find_shared_folder(&mut store, "T"), store.item_store().find_item(file).unwrap()), (shared.clone(), before));
    assert!(store.item_store().reader().is_pinned(file).unwrap());
    store.item_store().write_listed_changes(listing.id, &[listed_shortcut("S", "R", "shared", "T")], listing.began_at_count, &ChangePageEnd::UpToDate("link".into())).unwrap();
    assert_eq!(find_shared_folder(&mut store, "T"), shared);
    assert_rules_hold(&mut store);
}

/// The directory that is a folder in the cloud is the one the folder is shown at, else the one
/// bound to it; and the file system inside a directory with no row is nobody's.
#[test]
fn a_folders_directory_is_the_one_it_is_shown_at() {
    let (mut shared, [directory, _], _) = shared_folder_with_one_inside();
    let find = |shared: &mut SharedFolder, folder: &CloudItemReference| shared.store.item_store().reader().find_directory_of(folder).unwrap();
    let outer = shared.shortcut;
    assert_eq!([other_reference("T"), other_reference("B")].map(|folder| find(&mut shared, &folder)), [Some(outer), Some(directory)]);
    assert_eq!((find(&mut shared, &reference("R")), find(&mut shared, &other_reference("Z"))), (Some(ROOT), None));
    assert!(is_refused(find_inside(&shared.store.conn, LocalItemId::new(999))));
}

/// A shortcut is shown below a directory at any depth; the directory of the shortcut itself has
/// none below it.
#[test]
fn a_shortcut_is_found_below_the_directories_above_it() {
    let mut store = store_with_listed_root();
    write_listing_of_changes(&mut store, &[listed_directory("P", "R", "p", "e-P"), listed_directory("Q", "P", "q", "e-Q"), listed_directory("N", "R", "n", "e-N"), listed_shortcut("S", "Q", "shared", "T")]);
    let [above, parent, beside, shortcut] = ["P", "Q", "N", "S"].map(|item_id| show(&mut store, item_id));
    let is_below = |store: &mut TreeStore, directory| store.item_store().reader().is_shortcut_shown_below(directory).unwrap();
    assert_eq!([ROOT, above, parent, beside, shortcut].map(|directory| is_below(&mut store, directory)), [true, true, true, false, false]);
}
