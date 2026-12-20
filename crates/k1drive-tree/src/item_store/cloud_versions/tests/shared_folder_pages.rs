//! The pages of a shared folder's listing (`docs/design/shared-folders.md` §3.3, §3.4): written
//! below the directory the folder is shown at, bound in the owner's drive, each row of the file
//! system inside its directory, and swept within that file system alone; and the account's
//! listing, which leaves what is in a shared folder to the folder's.

use crate::item_store::tests::listed_drive::{in_other_drive, listed_directory, listed_file, listed_gone, listed_root, listed_shortcut, other_reference, reference, store_with_listed_root, write_listing_of_changes};
use crate::item_store::tests::shared_folder::{find_shared_folder, shared_folder_id, write_delta_listing, write_full_listing};
use crate::item_store::tests::shown_items::{assert_rules_hold, bound, row, show};
use crate::model::{ChangePageEnd, CloudChange, CloudItemReference, CloudItemState, Item, ItemPlace, LocalItemId, Placement, SkipReason};
use crate::{CloudFileSystemId, ItemVersions, ListedChangeOutcome, ListedChangeRefusal, StepCommitOutcome, TreeStore};

const ROOT: LocalItemId = LocalItemId::ROOT;

/// The row of the item `item_id` of the other drive.
fn other_row(store: &mut TreeStore, item_id: &str) -> Option<Item> {
    store.item_store().find_bound_item(&other_reference(item_id)).unwrap()
}

/// The place the cloud has the item of the other drive `item_id` at.
fn cloud_place(store: &mut TreeStore, item_id: &str) -> Option<ItemPlace> {
    other_row(store, item_id).and_then(|row| row.cloud).and_then(|cloud| cloud.place)
}

/// The place the cloud has the account's own item `item_id` at.
fn bound_place(store: &mut TreeStore, item_id: &str) -> Option<ItemPlace> {
    store.item_store().find_bound_item(&reference(item_id)).unwrap().and_then(|row| row.cloud).and_then(|cloud| cloud.place)
}

fn at(parent_local_item_id: LocalItemId, name: &str) -> Option<ItemPlace> {
    Some(ItemPlace { parent_local_item_id, name: name.into() })
}

/// The cloud file system the row of the item of the other drive `item_id` is of.
fn file_system_of(store: &mut TreeStore, item_id: &str) -> CloudFileSystemId {
    other_row(store, item_id).unwrap_or_else(|| panic!("the owner's item {item_id} has no row")).cloud_file_system
}

fn is_full_listing_requested(store: &mut TreeStore, file_system: CloudFileSystemId) -> bool {
    store.item_store().reader().is_full_listing_requested(file_system).unwrap()
}

/// What the listing of `T` names of it: `T` itself, the file `A`, and the directory `B` with the
/// file `C`.
fn all_of_folder() -> [CloudChange; 4] {
    [
        in_other_drive(listed_directory("T", "OWNER-ROOT", "Shared", "e-T")),
        in_other_drive(listed_file("A", "T", "a", (3, "h-a"), "e-A")),
        in_other_drive(listed_directory("B", "T", "b", "e-B")),
        in_other_drive(listed_file("C", "B", "c", (3, "h-c"), "e-C")),
    ]
}

/// What the listing of `B` names of it, shared by itself.
fn all_of_inner_folder() -> [CloudChange; 2] {
    [in_other_drive(listed_directory("B", "T", "b", "e-B")), in_other_drive(listed_file("C", "B", "c", (3, "h-c"), "e-C"))]
}

/// A store whose drive holds the file `F` and the shortcut `S` to the folder `T` of the other
/// drive, which a full listing of it said holds [`all_of_folder`]; the directory it is shown at,
/// and its file system.
fn store_with_shared_folder() -> (TreeStore, LocalItemId, CloudFileSystemId) {
    let mut store = store_with_listed_root();
    write_listing_of_changes(&mut store, &[listed_file("F", "R", "f", (3, "h-f"), "e-F"), listed_shortcut("S", "R", "shared", "T")]);
    let directory = bound(&mut store, "S").local_item_id;
    let folder = shared_folder_id(&mut store, "T");
    let outcomes = write_full_listing(&mut store, folder, &all_of_folder(), "folder-link");
    assert!(outcomes.iter().all(|outcome| *outcome == ListedChangeOutcome::Written), "{outcomes:?}");
    (store, directory, folder)
}

/// The same with the shortcut `S2` to `B`, the folder inside `T`, listed too: the directories and
/// the file systems of the outer folder and of the inner one.
fn store_with_folder_inside_shared_folder() -> (TreeStore, [(LocalItemId, CloudFileSystemId); 2]) {
    let (mut store, directory, outer) = store_with_shared_folder();
    write_listing_of_changes(&mut store, &[listed_shortcut("S2", "R", "inner", "B")]);
    let inner = find_shared_folder(&mut store, "B").expect("the folder is shared by itself");
    write_full_listing(&mut store, inner.id, &all_of_inner_folder(), "inner-link");
    assert_rules_hold(&mut store);
    (store, [(directory, outer), (inner.shown_at, inner.id)])
}

#[test]
fn a_shared_folders_page_is_written_below_its_directory_and_bound_in_the_owners_drive() {
    let (mut store, directory, folder) = store_with_shared_folder();
    assert_eq!(cloud_place(&mut store, "A"), at(directory, "a"), "what is in the folder is in the directory it is shown at");
    let below = other_row(&mut store, "B").unwrap().local_item_id;
    assert_eq!(cloud_place(&mut store, "C"), at(below, "c"));
    assert_eq!(other_row(&mut store, "T"), None, "the folder is shown at the shortcut's row and has none of its own");
    assert_eq!(bound_place(&mut store, "S"), at(ROOT, "shared"), "the shortcut keeps the account's place and name");
    assert_eq!(["A", "B", "C"].map(|item_id| file_system_of(&mut store, item_id)), [folder; 3]);
    assert_eq!((bound(&mut store, "S").cloud_file_system, bound(&mut store, "F").cloud_file_system), (CloudFileSystemId::OWN, CloudFileSystemId::OWN));
    assert_eq!(store.item_store().reader().list_listings_under_way().unwrap(), []);
    assert_eq!(store.change_cursor(folder).unwrap(), Some("folder-link".into()));
    assert_eq!(store.change_cursor(CloudFileSystemId::OWN).unwrap(), Some("link".into()), "each has its own cursor");
    assert_rules_hold(&mut store);
}

#[test]
fn a_shared_folders_page_refuses_a_root_and_an_item_of_another_drive() {
    let (mut store, directory, folder) = store_with_shared_folder();
    let page = [listed_root(), listed_file("G", "R", "g", (3, "h-g"), "e-G"), in_other_drive(listed_file("D", "T", "d", (3, "h-d"), "e-D"))];
    let outcomes = write_delta_listing(&mut store, folder, &page, "folder-link-2");
    assert_eq!(outcomes, [ListedChangeOutcome::Refused(ListedChangeRefusal::RootOutsideFolder), ListedChangeOutcome::Refused(ListedChangeRefusal::OtherDrive), ListedChangeOutcome::Written]);
    assert_eq!(store.item_store().find_bound_item(&reference("G")).unwrap(), None);
    assert_eq!(cloud_place(&mut store, "D"), at(directory, "d"));
}

#[test]
fn the_folders_removal_takes_what_is_in_it_and_leaves_the_shortcut() {
    let (mut store, directory, folder) = store_with_shared_folder();
    let outcomes = write_delta_listing(&mut store, folder, &[listed_gone("T")], "folder-link-2");
    assert_eq!(outcomes, [ListedChangeOutcome::Written]);
    for item_id in ["A", "B", "C"] {
        assert_eq!(cloud_place(&mut store, item_id), None, "{item_id}: the owner took the folder away");
    }
    assert!(row(&mut store, directory).cloud.is_some(), "the shortcut is the account's, and stays");
    assert!(find_shared_folder(&mut store, "T").is_some());
    assert_rules_hold(&mut store);
}

#[test]
fn a_full_listing_sweeps_its_own_file_system_and_no_other() {
    let (mut store, directory, folder) = store_with_shared_folder();
    // The account's full listing names the root, the file and the shortcut, and nothing in it.
    write_full_listing(&mut store, CloudFileSystemId::OWN, &[listed_root(), listed_file("F", "R", "f", (3, "h-f"), "e-F"), listed_shortcut("S", "R", "shared", "T")], "link-2");
    for item_id in ["A", "B", "C"] {
        assert!(cloud_place(&mut store, item_id).is_some(), "{item_id} is the shared folder's listing's to take");
    }
    // The shared folder's full listing names `A` alone.
    write_full_listing(&mut store, folder, &[in_other_drive(listed_file("A", "T", "a", (3, "h-a"), "e-A"))], "folder-link-2");
    assert!(cloud_place(&mut store, "A").is_some());
    assert_eq!((cloud_place(&mut store, "B"), cloud_place(&mut store, "C")), (None, None), "what it did not see is gone");
    assert!(bound(&mut store, "F").cloud.is_some(), "the account's file is not its to take");
    assert!(row(&mut store, directory).cloud.is_some());
    assert_rules_hold(&mut store);
}

/// A listing names items in any order: what it says of a directory's children before it says where
/// the directory is, is written, and so is a removal among them, though another folder in the same
/// drive is shared too.
#[test]
fn children_listed_before_their_directory_are_written_beside_another_shared_folder() {
    let (mut store, [(directory, outer), _]) = store_with_folder_inside_shared_folder();
    let child = |id: &str| in_other_drive(listed_file(id, "D", &id.to_lowercase(), (3, "h"), &format!("e-{id}")));
    let listing = store.item_store().begin_delta_listing(outer).unwrap();
    let mut write = |changes: &[CloudChange], end: ChangePageEnd| store.item_store().write_listed_changes(listing.id, changes, listing.began_at_count, &end).unwrap();
    write(&[child("X"), child("Y"), child("Z")], ChangePageEnd::NextPage("page-2".into()));
    write(&[listed_gone("Y"), in_other_drive(listed_directory("D", "T", "d", "e-D"))], ChangePageEnd::UpToDate("outer-link-2".into()));
    let below = other_row(&mut store, "D").unwrap().local_item_id;
    assert_eq!(["X", "Y", "Z"].map(|id| cloud_place(&mut store, id)), [at(below, "x"), None, at(below, "z")]);
    assert_eq!(cloud_place(&mut store, "D"), at(directory, "d"));
    assert_rules_hold(&mut store);
}

/// A shared folder's listing stopped between two pages, after it named the children of a directory
/// and before it said where the directory is. They are of the shared folder all the same, and the
/// end of the account's full listing takes nothing of them; the folder's listing goes on from there.
#[test]
fn the_end_of_the_accounts_full_listing_leaves_what_an_interrupted_listing_of_a_shared_folder_wrote() {
    let (mut store, directory, folder) = store_with_shared_folder();
    let listing = store.item_store().begin_delta_listing(folder).unwrap();
    let write = |store: &mut TreeStore, changes: &[CloudChange], end: ChangePageEnd| store.item_store().write_listed_changes(listing.id, changes, listing.began_at_count, &end).unwrap();
    write(&mut store, &[in_other_drive(listed_file("X", "D", "x", (3, "h-x"), "e-X"))], ChangePageEnd::NextPage("page-2".into()));
    let before = other_row(&mut store, "X").unwrap();
    assert_eq!(before.cloud_file_system, folder, "also while nothing says where its directory is");

    write_full_listing(&mut store, CloudFileSystemId::OWN, &[listed_root(), listed_shortcut("S", "R", "shared", "T")], "link-2");
    assert_eq!(bound_place(&mut store, "F"), None, "the account's file that its listing did not name is gone");
    assert_eq!(other_row(&mut store, "X"), Some(before));

    write(&mut store, &[in_other_drive(listed_directory("D", "T", "d", "e-D"))], ChangePageEnd::UpToDate("folder-link-2".into()));
    let below = other_row(&mut store, "D").unwrap().local_item_id;
    assert_eq!((cloud_place(&mut store, "X"), cloud_place(&mut store, "D")), (at(below, "x"), at(directory, "d")));
    assert_rules_hold(&mut store);
}

/// `B`, a folder inside `T`, is shared by itself too: each listing that names the file in it leaves
/// it to the listing of `B`, and `B` itself is in the outer folder as one that is shown at its
/// shortcut; and so it stays, whichever listing comes next (`docs/design/shared-folders.md` §3.3).
#[test]
fn a_folder_inside_a_shared_folder_that_is_shared_by_itself_is_listed_by_itself_alone() {
    let (mut store, [(directory, outer), (inner_directory, inner)]) = store_with_folder_inside_shared_folder();
    for (is_full, cursor) in [(true, "outer-link-2"), (false, "outer-link-3")] {
        let outcomes = if is_full { write_full_listing(&mut store, outer, &all_of_folder(), cursor) } else { write_delta_listing(&mut store, outer, &all_of_folder(), cursor) };
        assert_eq!(outcomes[3], ListedChangeOutcome::LeftToInnerListing, "{cursor}");
        assert!(outcomes[..3].iter().all(|outcome| *outcome == ListedChangeOutcome::Written), "{outcomes:?}");
        assert_eq!(cloud_place(&mut store, "C"), at(inner_directory, "c"), "{cursor}");
        write_delta_listing(&mut store, inner, &all_of_inner_folder(), "inner-link-2");
        assert_eq!(cloud_place(&mut store, "C"), at(inner_directory, "c"), "{cursor}");
    }
    let folder_row = other_row(&mut store, "B").expect("a row of the folder inside the shared folder");
    assert_eq!((cloud_place(&mut store, "B"), folder_row.is_shown_at_shortcut(), folder_row.cloud_file_system), (at(directory, "b"), true, outer));
    assert_eq!((file_system_of(&mut store, "C"), file_system_of(&mut store, "A")), (inner, outer));
    assert!(!is_full_listing_requested(&mut store, outer) && !is_full_listing_requested(&mut store, inner));
    assert_rules_hold(&mut store);
}

/// The owner makes a directory with a file in it inside the inner folder, and the outer folder's
/// listing says it first: they are written, of the inner file system, and its own listing finds
/// them there.
#[test]
fn what_is_new_in_the_inner_folder_is_made_by_the_outer_listing_of_the_inner_file_system() {
    let (mut store, [(_, outer), (inner_directory, inner)]) = store_with_folder_inside_shared_folder();
    let new = [in_other_drive(listed_directory("D", "B", "d", "e-D")), in_other_drive(listed_file("X", "D", "x", (3, "h-x"), "e-X"))];
    assert_eq!(write_delta_listing(&mut store, outer, &new, "outer-link-2"), [ListedChangeOutcome::Written; 2]);
    let below = other_row(&mut store, "D").unwrap().local_item_id;
    assert_eq!((cloud_place(&mut store, "D"), cloud_place(&mut store, "X")), (at(inner_directory, "d"), at(below, "x")));
    assert_eq!(["D", "X"].map(|item_id| file_system_of(&mut store, item_id)), [inner; 2]);
    assert_rules_hold(&mut store);

    assert_eq!(write_delta_listing(&mut store, inner, &new, "inner-link-2"), [ListedChangeOutcome::Written; 2]);
    assert_eq!((cloud_place(&mut store, "D"), cloud_place(&mut store, "X")), (at(inner_directory, "d"), at(below, "x")));
    assert_rules_hold(&mut store);
}

/// The owner moves a file, and a directory with a file in it, out of the inner folder into the
/// outer: the outer folder's listing takes them. What is in the directory comes with it, though a
/// listing of changes does not name it, and the outer folder is listed whole next, as it left what
/// it was told of it before to the inner one.
#[test]
fn what_moves_from_the_inner_folder_to_the_outer_is_taken_by_the_outer_listing() {
    let (mut store, [(directory, outer), (inner_directory, inner)]) = store_with_folder_inside_shared_folder();
    write_delta_listing(&mut store, inner, &[in_other_drive(listed_directory("D", "B", "d", "e-D")), in_other_drive(listed_file("X", "D", "x", (3, "h-x"), "e-X"))], "inner-link-2");

    assert_eq!(write_delta_listing(&mut store, outer, &[in_other_drive(listed_file("C", "T", "c", (3, "h-c"), "e-C2"))], "outer-link-2"), [ListedChangeOutcome::Written]);
    assert_eq!((cloud_place(&mut store, "C"), file_system_of(&mut store, "C")), (at(directory, "c"), outer));
    assert!(!is_full_listing_requested(&mut store, outer), "the page says all there is to say of a file");

    write_delta_listing(&mut store, outer, &[in_other_drive(listed_directory("D", "T", "d", "e-D2"))], "outer-link-3");
    let below = other_row(&mut store, "D").unwrap().local_item_id;
    assert_eq!((cloud_place(&mut store, "D"), cloud_place(&mut store, "X")), (at(directory, "d"), at(below, "x")));
    assert_eq!(["D", "X"].map(|item_id| file_system_of(&mut store, item_id)), [outer; 2]);
    assert!(is_full_listing_requested(&mut store, outer));

    // The inner folder's listing says they are gone from it, which is not of them any more.
    write_delta_listing(&mut store, inner, &[listed_gone("C"), listed_gone("D"), listed_gone("X")], "inner-link-3");
    assert_eq!((cloud_place(&mut store, "C"), cloud_place(&mut store, "D"), cloud_place(&mut store, "X")), (at(directory, "c"), at(directory, "d"), at(below, "x")));
    assert_eq!(cloud_place(&mut store, "B"), at(directory, "b"));
    assert_eq!(row(&mut store, inner_directory).cloud_file_system, CloudFileSystemId::OWN);
    assert_rules_hold(&mut store);
}

/// The outer folder's full listing is at its last page when the directory comes from the inner one:
/// the sweep takes nothing of what came with it, which that listing had left to the inner folder's.
#[test]
fn the_outer_folders_full_listing_does_not_sweep_what_comes_from_the_inner_folder_in_it() {
    let (mut store, [(directory, outer), (_, inner)]) = store_with_folder_inside_shared_folder();
    let in_inner = [in_other_drive(listed_directory("D", "B", "d", "e-D")), in_other_drive(listed_file("X", "D", "x", (3, "h-x"), "e-X"))];
    write_delta_listing(&mut store, inner, &in_inner, "inner-link-2");
    let listing = store.item_store().begin_full_listing(outer).unwrap();
    let first_page = [all_of_folder().as_slice(), &in_inner].concat();
    store.item_store().write_listed_changes(listing.id, &first_page, listing.began_at_count, &ChangePageEnd::NextPage("page-2".into())).unwrap();
    let last_page = [in_other_drive(listed_directory("D", "T", "d", "e-D2"))];
    assert!(store.item_store().write_listed_changes(listing.id, &last_page, listing.began_at_count, &ChangePageEnd::UpToDate("outer-link-2".into())).unwrap().is_cursor_written());
    let below = other_row(&mut store, "D").unwrap().local_item_id;
    assert_eq!((cloud_place(&mut store, "D"), cloud_place(&mut store, "X")), (at(directory, "d"), at(below, "x")));
    assert!(is_full_listing_requested(&mut store, outer), "the next one says what it has of them now");
    assert_rules_hold(&mut store);
}

/// The outer folder's listing may be behind the inner one's, after a stop between two pages: what
/// it says of an item the inner listing wrote is left, whatever version it is.
#[test]
fn an_older_version_the_outer_listing_names_of_an_item_of_the_inner_folder_is_left() {
    let (mut store, [(_, outer), (inner_directory, inner)]) = store_with_folder_inside_shared_folder();
    let version = |name: &str, hash: &str, item_tag: &str| in_other_drive(listed_file("C", "B", name, (3, hash), item_tag));
    write_delta_listing(&mut store, inner, &[version("renamed", "h-new", "e-new")], "inner-link-2");
    let before = other_row(&mut store, "C").unwrap();
    assert_eq!(write_delta_listing(&mut store, outer, &[version("c", "h-c", "e-C")], "outer-link-2"), [ListedChangeOutcome::LeftToInnerListing]);
    assert_eq!(other_row(&mut store, "C").as_ref(), Some(&before));
    assert_eq!(before.cloud.unwrap().place, at(inner_directory, "renamed"));
    // Nor does it say that the item is gone.
    write_delta_listing(&mut store, outer, &[listed_gone("C")], "outer-link-3");
    assert!(cloud_place(&mut store, "C").is_some());
    write_delta_listing(&mut store, inner, &[listed_gone("C")], "inner-link-3");
    assert_eq!(cloud_place(&mut store, "C"), None);
}

/// Two folders of one owner, side by side: `T` with `A`, with `D` and with `X` in `D`, which the
/// folder shows, and `U`. Their directories and file systems.
fn store_with_two_shared_folders() -> (TreeStore, [(LocalItemId, CloudFileSystemId); 2]) {
    let (mut store, directory, first) = store_with_shared_folder();
    write_delta_listing(&mut store, first, &[in_other_drive(listed_directory("D", "T", "d", "e-D")), in_other_drive(listed_file("X", "D", "x", (3, "h-x"), "e-X"))], "folder-link-2");
    write_listing_of_changes(&mut store, &[listed_shortcut("S2", "R", "second", "U")]);
    let second = find_shared_folder(&mut store, "U").unwrap();
    write_full_listing(&mut store, second.id, &[], "second-link");
    show(&mut store, "S");
    for item_id in ["A", "D", "X"] {
        let listed = other_row(&mut store, item_id).unwrap();
        assert_eq!(store.item_store().commit_show_item(&ItemVersions::of(&listed), false).unwrap(), StepCommitOutcome::Written);
    }
    (store, [(directory, first), (second.shown_at, second.id)])
}

/// The owner moves a directory from one shared folder to another: the second's listing names it
/// with what is in it, in any order, and the items keep their rows. The first's listing, which does
/// not have them any more, takes nothing of them, whichever comes first.
#[test]
fn a_directory_moved_between_two_shared_folders_keeps_its_rows() {
    let moved = [in_other_drive(listed_file("X", "D", "x", (3, "h-x"), "e-X")), in_other_drive(listed_directory("D", "U", "d", "e-D2"))];
    for (what, page) in [("the file first", moved.clone()), ("the directory first", [moved[1].clone(), moved[0].clone()])] {
        for is_first_listed_first in [false, true] {
            let (mut store, [(_, first), (second_directory, second)]) = store_with_two_shared_folders();
            let rows = ["D", "X"].map(|item_id| other_row(&mut store, item_id).unwrap().local_item_id);
            let what = format!("{what}, the first folder listed first: {is_first_listed_first}");
            if is_first_listed_first {
                write_full_listing(&mut store, first, &all_of_folder(), "folder-link-3");
                assert_eq!(cloud_place(&mut store, "D"), None, "{what}");
            }
            let outcomes = write_full_listing(&mut store, second, &page, "second-link-2");
            assert!(outcomes.iter().all(|outcome| *outcome == ListedChangeOutcome::Written), "{what}: {outcomes:?}");
            if !is_first_listed_first {
                write_full_listing(&mut store, first, &all_of_folder(), "folder-link-3");
            }
            assert_eq!(["D", "X"].map(|item_id| cloud_place(&mut store, item_id)), [at(second_directory, "d"), at(rows[0], "x")], "{what}");
            assert_eq!(["D", "X"].map(|item_id| other_row(&mut store, item_id).unwrap().local_item_id), rows, "{what}");
            assert_eq!(["D", "X"].map(|item_id| file_system_of(&mut store, item_id)), [second; 2], "{what}");
            assert_rules_hold(&mut store);
        }
    }
}

/// One file moved between the two: the first folder's listing says by its id that it is gone, also
/// after the second's named it.
#[test]
fn a_file_moved_between_two_shared_folders_is_not_taken_by_its_removal_from_the_first() {
    for is_first_listed_first in [false, true] {
        let (mut store, [(_, first), (second_directory, second)]) = store_with_two_shared_folders();
        let row_before = other_row(&mut store, "A").unwrap().local_item_id;
        let arrives = [in_other_drive(listed_file("A", "U", "a", (3, "h-a"), "e-A2"))];
        if is_first_listed_first {
            write_delta_listing(&mut store, first, &[listed_gone("A")], "folder-link-3");
            write_delta_listing(&mut store, second, &arrives, "second-link-2");
        } else {
            write_delta_listing(&mut store, second, &arrives, "second-link-2");
            write_delta_listing(&mut store, first, &[listed_gone("A")], "folder-link-3");
        }
        assert_eq!((cloud_place(&mut store, "A"), file_system_of(&mut store, "A")), (at(second_directory, "a"), second), "{is_first_listed_first}");
        assert_eq!(other_row(&mut store, "A").unwrap().local_item_id, row_before);
        assert_rules_hold(&mut store);
    }
}

/// A shortcut in somebody's shared folder is not shown, whatever it points to, the account's own
/// drive included: through the listings of both drives, full and of changes, the account's folder
/// stays where the account has it, with what is in it, and no folder is shared for it.
#[test]
fn a_shortcut_in_a_shared_folder_is_not_shown_and_takes_nothing() {
    let (mut store, _, folder) = store_with_shared_folder();
    write_listing_of_changes(&mut store, &[listed_directory("P", "R", "mine", "e-P"), listed_file("G", "P", "g", (3, "h-g"), "e-G")]);
    let (own, file) = (bound(&mut store, "P"), bound(&mut store, "G"));
    let in_shared_folder = |id: &str, name: &str, target: CloudItemReference| {
        let CloudChange::Present(state) = in_other_drive(listed_shortcut(id, "T", name, "unused")) else { unreachable!() };
        CloudChange::Present(CloudItemState { shortcut_target: Some(target), ..state })
    };
    let shortcuts = [in_shared_folder("S3", "back", own.cloud_item.clone().unwrap()), in_shared_folder("S4", "further", other_reference("Z"))];
    let all = [all_of_folder().as_slice(), &shortcuts].concat();
    let drive = [listed_root(), listed_shortcut("S", "R", "shared", "T"), listed_directory("P", "R", "mine", "e-P"), listed_file("G", "P", "g", (3, "h-g"), "e-G")];

    for (what, is_full, shared_page, own_page) in [("the changes of both", false, &shortcuts[..], &drive[2..]), ("all of both", true, &all[..], &drive[..]), ("the changes of both again", false, &shortcuts[..], &drive[2..])] {
        for (file_system, page) in [(folder, shared_page), (CloudFileSystemId::OWN, own_page)] {
            if is_full {
                write_full_listing(&mut store, file_system, page, "next-link");
            } else {
                write_delta_listing(&mut store, file_system, page, "next-link");
            }
            for item_id in ["S3", "S4"] {
                assert_eq!(other_row(&mut store, item_id).expect("the row of what the shared folder holds").placement, Placement::Skipped(SkipReason::Shared), "{what}");
            }
            let shared: Vec<CloudFileSystemId> = store.item_store().reader().read_cloud_file_systems().unwrap().list_shared_folders().map(|shared| shared.id).collect();
            assert_eq!(shared, [folder], "{what}: the one that has a listing");
            assert_eq!((bound(&mut store, "P").cloud, bound(&mut store, "G").cloud), (own.cloud.clone(), file.cloud.clone()), "{what}");
            assert_rules_hold(&mut store);
        }
    }
}
