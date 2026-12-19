//! The pages of a shortcut's listing (`docs/design/shared-folders.md` §3.4): written below the
//! shortcut's row, bound in the target's drive, and swept within the shortcut alone; and the
//! drive's listing, which leaves what is below a shortcut to the shortcut's.

use crate::item_store::tests::listed_drive::{in_other_drive, listed_directory, listed_file, listed_gone, listed_root, listed_shortcut, other_reference, store_with_listed_root, write_listing_of_changes};
use crate::item_store::tests::shown_items::{assert_rules_hold, bound, row};
use crate::model::{ChangePageEnd, CloudChange, CloudItemState, Item, ItemPlace, LocalItemId, Placement, SkipReason};
use crate::{ListedChangeOutcome, ListedChangeRefusal, ListingRoot, TreeStore};

const ROOT: LocalItemId = LocalItemId::ROOT;

/// The row of the item `item_id` of the other drive.
fn other_row(store: &mut TreeStore, item_id: &str) -> Option<Item> {
    store.item_store().find_bound_item(&other_reference(item_id)).unwrap()
}

/// The place the cloud has the item of the other drive `item_id` at.
fn cloud_place(store: &mut TreeStore, item_id: &str) -> Option<ItemPlace> {
    other_row(store, item_id).and_then(|row| row.cloud).and_then(|cloud| cloud.place)
}

/// One listing of `root`, full or of changes, that says `changes` in one page and ends with
/// the change cursor `cursor`; what became of each change.
fn write_listing(store: &mut TreeStore, root: ListingRoot, is_full: bool, changes: &[CloudChange], cursor: &str) -> Vec<ListedChangeOutcome> {
    let listing = if is_full { store.item_store().begin_full_listing(root) } else { store.item_store().begin_delta_listing(root) }.unwrap();
    let outcome = store.item_store().write_listed_changes(listing.id, changes, listing.began_at_count, &ChangePageEnd::UpToDate(cursor.into())).unwrap();
    assert!(outcome.is_cursor_written(), "the listing left something to read again: {outcome:?}");
    outcome.changes
}

/// A store whose drive holds the file `F` and the shortcut `S` to the folder `T` of the other
/// drive, which a full listing of the shortcut said holds the file `A` and the directory `B`
/// with the file `C`; the shortcut's row.
fn store_with_listed_shortcut() -> (TreeStore, LocalItemId) {
    let mut store = store_with_listed_root();
    write_listing_of_changes(&mut store, &[listed_file("F", "R", "f", (3, "h-f"), "e-F"), listed_shortcut("S", "R", "shared", "T")]);
    let shortcut = bound(&mut store, "S").local_item_id;
    let page = [
        in_other_drive(listed_directory("T", "OWNER-ROOT", "Shared", "e-T")),
        in_other_drive(listed_file("A", "T", "a", (3, "h-a"), "e-A")),
        in_other_drive(listed_directory("B", "T", "b", "e-B")),
        in_other_drive(listed_file("C", "B", "c", (3, "h-c"), "e-C")),
    ];
    let outcomes = write_listing(&mut store, ListingRoot::Shortcut(shortcut), true, &page, "folder-link");
    assert!(outcomes.iter().all(|outcome| *outcome == ListedChangeOutcome::Written), "{outcomes:?}");
    (store, shortcut)
}

#[test]
fn a_shortcuts_page_is_written_below_its_row_and_bound_in_the_targets_drive() {
    let (mut store, shortcut) = store_with_listed_shortcut();
    assert_eq!(cloud_place(&mut store, "A"), Some(ItemPlace { parent_local_item_id: shortcut, name: "a".into() }), "what is in the target is in the shortcut");
    let directory = other_row(&mut store, "B").unwrap().local_item_id;
    assert_eq!(cloud_place(&mut store, "C"), Some(ItemPlace { parent_local_item_id: directory, name: "c".into() }));
    assert_eq!(other_row(&mut store, "T"), None, "the target is the shortcut's row and has none of its own");
    let shortcut_row = row(&mut store, shortcut);
    assert_eq!(shortcut_row.cloud.unwrap().place, Some(ItemPlace { parent_local_item_id: ROOT, name: "shared".into() }), "the shortcut keeps the drive's place and name");
    assert_eq!(shortcut_row.shortcut_target, Some(other_reference("T")));

    let c = other_row(&mut store, "C").unwrap().local_item_id;
    let items = store.item_store();
    let reader = items.reader();
    assert_eq!(reader.find_listing_root(c).unwrap(), ListingRoot::Shortcut(shortcut));
    assert_eq!(reader.find_listing_root(shortcut).unwrap(), ListingRoot::Drive);
    assert_eq!(reader.find_listing_root_within(shortcut).unwrap(), ListingRoot::Shortcut(shortcut), "what is in the shortcut's directory is its own");
    assert_eq!(reader.find_listing_root_within(directory).unwrap(), ListingRoot::Shortcut(shortcut));
    assert_eq!(reader.find_listing_root_within(ROOT).unwrap(), ListingRoot::Drive);
    assert_eq!(reader.list_roots_under_way().unwrap(), Vec::new());
    assert_eq!(store.change_cursor(ListingRoot::Shortcut(shortcut)).unwrap(), Some("folder-link".into()));
    assert_eq!(store.change_cursor(ListingRoot::Drive).unwrap(), Some("link".into()), "each root has its own cursor");
    assert_rules_hold(&mut store);
}

#[test]
fn a_shortcuts_page_refuses_a_root_and_an_item_of_another_drive() {
    let (mut store, shortcut) = store_with_listed_shortcut();
    let page = [listed_root(), listed_file("G", "R", "g", (3, "h-g"), "e-G"), in_other_drive(listed_file("D", "T", "d", (3, "h-d"), "e-D"))];
    let outcomes = write_listing(&mut store, ListingRoot::Shortcut(shortcut), false, &page, "folder-link-2");
    assert_eq!(outcomes, [ListedChangeOutcome::Refused(ListedChangeRefusal::RootOutsideTarget), ListedChangeOutcome::Refused(ListedChangeRefusal::OtherDrive), ListedChangeOutcome::Written]);
    assert_eq!(store.item_store().find_bound_item(&crate::item_store::tests::listed_drive::reference("G")).unwrap(), None);
    assert_eq!(cloud_place(&mut store, "D"), Some(ItemPlace { parent_local_item_id: shortcut, name: "d".into() }));
}

#[test]
fn the_targets_removal_takes_what_is_below_the_shortcut_and_leaves_the_shortcut() {
    let (mut store, shortcut) = store_with_listed_shortcut();
    let outcomes = write_listing(&mut store, ListingRoot::Shortcut(shortcut), false, &[listed_gone("T")], "folder-link-2");
    assert_eq!(outcomes, [ListedChangeOutcome::Written]);
    for item_id in ["A", "B", "C"] {
        assert_eq!(cloud_place(&mut store, item_id), None, "{item_id}: the owner took the folder away");
    }
    let shortcut_row = row(&mut store, shortcut);
    assert!(shortcut_row.cloud.is_some(), "the shortcut is the drive's, and stays");
    assert_eq!(shortcut_row.shortcut_target, Some(other_reference("T")));
    assert_rules_hold(&mut store);
}

#[test]
fn a_full_listing_sweeps_its_own_root_and_no_other() {
    let (mut store, shortcut) = store_with_listed_shortcut();
    // The drive's full listing names the root, the file and the shortcut, and nothing below it.
    write_listing(&mut store, ListingRoot::Drive, true, &[listed_root(), listed_file("F", "R", "f", (3, "h-f"), "e-F"), listed_shortcut("S", "R", "shared", "T")], "link-2");
    for item_id in ["A", "B", "C"] {
        assert!(cloud_place(&mut store, item_id).is_some(), "{item_id} is the shortcut's listing's to take");
    }
    // The shortcut's full listing names `A` alone.
    let page = [in_other_drive(listed_file("A", "T", "a", (3, "h-a"), "e-A"))];
    write_listing(&mut store, ListingRoot::Shortcut(shortcut), true, &page, "folder-link-2");
    assert!(cloud_place(&mut store, "A").is_some());
    assert_eq!((cloud_place(&mut store, "B"), cloud_place(&mut store, "C")), (None, None), "what it did not see is gone");
    assert!(bound(&mut store, "F").cloud.is_some(), "the drive's file is no shortcut's to take");
    assert!(row(&mut store, shortcut).cloud.is_some());
    assert_rules_hold(&mut store);
}

#[test]
fn a_shortcut_that_points_elsewhere_has_nothing_of_the_folder_it_pointed_to() {
    let (mut store, shortcut) = store_with_listed_shortcut();
    write_listing_of_changes(&mut store, &[listed_shortcut("S", "R", "shared", "T2")]);
    for item_id in ["A", "B", "C"] {
        assert_eq!(cloud_place(&mut store, item_id), None, "{item_id}");
    }
    assert_eq!(row(&mut store, shortcut).shortcut_target, Some(other_reference("T2")));
    assert_eq!(store.change_cursor(ListingRoot::Shortcut(shortcut)).unwrap(), None, "the listing of the other folder is not gone on from");
    assert_rules_hold(&mut store);
}

/// The shortcut `S2` to `B`, a folder inside the target `T` of the first shortcut: what the
/// first's listing says is gone of what is in `B` is the second's to say.
#[test]
fn a_removal_of_an_item_another_shortcut_lists_is_not_written() {
    let (mut store, outer) = store_with_listed_shortcut();
    write_listing_of_changes(&mut store, &[listed_shortcut("S2", "R", "inner", "B")]);
    let inner = bound(&mut store, "S2").local_item_id;
    let in_inner = Some(ItemPlace { parent_local_item_id: inner, name: "c".into() });
    write_listing(&mut store, ListingRoot::Shortcut(inner), true, &[in_other_drive(listed_file("C", "B", "c", (3, "h-c"), "e-C"))], "inner-link");
    let outcomes = write_listing(&mut store, ListingRoot::Shortcut(outer), false, &[listed_gone("C")], "outer-link-2");
    assert_eq!(outcomes, [ListedChangeOutcome::Written], "of an item it has no row of");
    assert_eq!(cloud_place(&mut store, "C"), in_inner, "the second shortcut's listing says what becomes of it");
    write_listing(&mut store, ListingRoot::Shortcut(inner), false, &[listed_gone("C")], "inner-link-2");
    assert_eq!(cloud_place(&mut store, "C"), None);
}

/// The place the cloud has `B` at in the first shortcut, and whether it is shown at a shortcut of
/// its own.
fn b_in_outer(store: &mut TreeStore) -> (Option<ItemPlace>, bool) {
    let row = other_row(store, "B").expect("a row of the folder inside the shared folder");
    (row.cloud.as_ref().and_then(|cloud| cloud.place.clone()), row.is_shown_at_shortcut())
}

/// A shortcut to `B`, a folder inside the target `T` of the first shortcut: each listing that
/// names the items of `B` leaves them to the second, which shows them, and `B` itself is in the
/// first as a folder that is shown at its shortcut; and so it stays, whichever listing comes next
/// (`docs/design/shared-folders.md` §3.3).
#[test]
fn a_folder_inside_a_shared_folder_with_a_shortcut_of_its_own_is_listed_by_that_shortcut_alone() {
    let (mut store, outer) = store_with_listed_shortcut();
    write_listing_of_changes(&mut store, &[listed_shortcut("S2", "R", "inner", "B")]);
    let inner = bound(&mut store, "S2").local_item_id;
    let outer_page = || {
        [
            in_other_drive(listed_file("A", "T", "a", (3, "h-a"), "e-A")),
            in_other_drive(listed_directory("B", "T", "b", "e-B")),
            in_other_drive(listed_file("C", "B", "c", (3, "h-c"), "e-C")),
        ]
    };
    let inner_page = || [in_other_drive(listed_directory("B", "T", "b", "e-B")), in_other_drive(listed_file("C", "B", "c", (3, "h-c"), "e-C"))];
    let in_inner = Some(ItemPlace { parent_local_item_id: inner, name: "c".into() });

    write_listing(&mut store, ListingRoot::Shortcut(inner), true, &inner_page(), "inner-link");
    assert_eq!(cloud_place(&mut store, "C"), in_inner, "the second shortcut takes what is in its folder");
    for (at, cursor) in ["outer-link-2", "outer-link-3"].into_iter().enumerate() {
        let outcomes = write_listing(&mut store, ListingRoot::Shortcut(outer), at == 0, &outer_page(), cursor);
        assert!(outcomes.iter().all(|outcome| *outcome == ListedChangeOutcome::Written), "{outcomes:?}");
        assert_eq!(cloud_place(&mut store, "C"), in_inner, "the first's listing leaves it there: {cursor}");
        write_listing(&mut store, ListingRoot::Shortcut(inner), false, &inner_page(), &format!("inner-{cursor}"));
        assert_eq!(cloud_place(&mut store, "C"), in_inner);
    }
    assert_eq!(b_in_outer(&mut store), (Some(ItemPlace { parent_local_item_id: outer, name: "b".into() }), true));
    assert_eq!(cloud_place(&mut store, "A"), Some(ItemPlace { parent_local_item_id: outer, name: "a".into() }));
    assert_rules_hold(&mut store);
}

/// A shortcut to `B` that comes when the first shortcut's listings wrote `B` and what is in it
/// already: `B` is shown at that shortcut from then on and has no pin, what is in it is in the new
/// shortcut, and the first's next listings, of changes alone, bring nothing of it back; they say
/// where the owner has `B`, and that it is gone.
#[test]
fn a_folder_listed_already_is_given_to_the_shortcut_that_comes_to_it() {
    let (mut store, outer) = store_with_listed_shortcut();
    let directory = other_row(&mut store, "B").unwrap().local_item_id;
    store.item_store().set_item_pin(directory, true).unwrap();
    write_listing_of_changes(&mut store, &[listed_shortcut("S2", "R", "inner", "B")]);
    let inner = bound(&mut store, "S2").local_item_id;
    let in_inner = Some(ItemPlace { parent_local_item_id: inner, name: "c".into() });
    let in_outer = |name: &str| Some(ItemPlace { parent_local_item_id: outer, name: name.into() });
    assert_eq!(b_in_outer(&mut store), (in_outer("b"), true));
    assert_eq!(store.item_store().reader().count_pins().unwrap(), 0);
    assert_eq!(cloud_place(&mut store, "C"), in_inner, "before the new shortcut's first listing");
    assert_rules_hold(&mut store);

    let outer_page = [in_other_drive(listed_directory("B", "T", "b2", "e-B2")), in_other_drive(listed_file("C", "B", "c", (3, "h-c"), "e-C"))];
    write_listing(&mut store, ListingRoot::Shortcut(outer), false, &outer_page, "folder-link-2");
    write_listing(&mut store, ListingRoot::Shortcut(inner), true, &outer_page, "inner-link");
    write_listing(&mut store, ListingRoot::Shortcut(outer), false, &outer_page, "folder-link-3");
    assert_eq!((b_in_outer(&mut store), cloud_place(&mut store, "C")), ((in_outer("b2"), true), in_inner.clone()));
    write_listing(&mut store, ListingRoot::Shortcut(outer), false, &[listed_gone("B")], "folder-link-4");
    assert_eq!((cloud_place(&mut store, "B"), cloud_place(&mut store, "C")), (None, in_inner), "what is in it is the second shortcut's to say");
    assert_eq!(store.item_store().find_item(directory).unwrap(), None, "never shown here, its row goes");
    assert_rules_hold(&mut store);
}

/// The shortcut to `B` goes, or points elsewhere: `B` is in the first shortcut again with all that
/// is in it, though the first's change cursor is kept and no listing of changes names what is in
/// `B`. The first's next listing is a full one: until it begins, `B` stays a folder that is not
/// shown, also when a listing of changes names it.
#[test]
fn a_folder_whose_shortcut_is_gone_comes_back_in_the_shared_folder_it_is_in() {
    for (what, drives_page) in [("gone", [listed_gone("S2")]), ("pointing elsewhere", [listed_shortcut("S2", "R", "inner", "T9")])] {
        let (mut store, outer) = store_with_listed_shortcut();
        let root = ListingRoot::Shortcut(outer);
        write_listing_of_changes(&mut store, &[listed_shortcut("S2", "R", "inner", "B")]);
        let inner = bound(&mut store, "S2").local_item_id;
        let inner_page = [in_other_drive(listed_file("C", "B", "c", (3, "h-c"), "e-C"))];
        write_listing(&mut store, ListingRoot::Shortcut(inner), true, &inner_page, "inner-link");
        write_listing(&mut store, root, false, &[], "folder-link-2");
        let is_requested = |store: &mut TreeStore| store.item_store().reader().is_full_listing_requested(root).unwrap();
        assert!(!is_requested(&mut store), "{what}");

        write_listing_of_changes(&mut store, &drives_page);
        assert_eq!(cloud_place(&mut store, "C"), None, "{what}: the shortcut has nothing of it any more");
        assert!(store.change_cursor(root).unwrap().is_some(), "{what}: the first's listings are of changes");
        assert!(is_requested(&mut store), "{what}: the first lists all of its folder next");

        let renamed = [in_other_drive(listed_directory("B", "T", "b2", "e-B2")), in_other_drive(listed_file("D", "B", "d", (3, "h-d"), "e-D"))];
        write_listing(&mut store, root, false, &renamed, "folder-link-3");
        assert_eq!(b_in_outer(&mut store), (Some(ItemPlace { parent_local_item_id: outer, name: "b2".into() }), true), "{what}: a listing of changes names not all that is in it");
        assert!(is_requested(&mut store), "{what}");

        let all = [
            in_other_drive(listed_file("A", "T", "a", (3, "h-a"), "e-A")),
            in_other_drive(listed_directory("B", "T", "b2", "e-B2")),
            in_other_drive(listed_file("C", "B", "c", (3, "h-c"), "e-C")),
            in_other_drive(listed_file("D", "B", "d", (3, "h-d"), "e-D")),
        ];
        write_listing(&mut store, root, true, &all, "folder-link-4");
        let directory = other_row(&mut store, "B").unwrap().local_item_id;
        assert_eq!(b_in_outer(&mut store), (Some(ItemPlace { parent_local_item_id: outer, name: "b2".into() }), false), "{what}");
        for (item_id, name) in [("C", "c"), ("D", "d")] {
            assert_eq!(cloud_place(&mut store, item_id), Some(ItemPlace { parent_local_item_id: directory, name: name.into() }), "{what}");
        }
        assert!(!is_requested(&mut store), "{what}: it was listed");
        assert_rules_hold(&mut store);
    }
}

/// A shortcut in somebody's shared folder may point back into the account's own drive: it is not
/// shown and is no shortcut to list, and through the listings of both drives, full and of changes,
/// the account's folder stays where the account has it, with what is in it.
#[test]
fn a_shortcut_in_a_shared_folder_to_the_accounts_own_drive_is_not_shown_and_takes_nothing() {
    let (mut store, shortcut) = store_with_listed_shortcut();
    write_listing_of_changes(&mut store, &[listed_directory("P", "R", "mine", "e-P"), listed_file("G", "P", "g", (3, "h-g"), "e-G")]);
    let own = bound(&mut store, "P");
    let file = bound(&mut store, "G");
    let CloudChange::Present(state) = in_other_drive(listed_shortcut("S3", "T", "back", "unused")) else { unreachable!() };
    let back = CloudChange::Present(CloudItemState { shortcut_target: own.cloud_item.clone(), ..state });
    let shared_folder = [in_other_drive(listed_directory("T", "OWNER-ROOT", "Shared", "e-T")), in_other_drive(listed_file("A", "T", "a", (3, "h-a"), "e-A")), back.clone()];
    let drive = [listed_root(), listed_shortcut("S", "R", "shared", "T"), listed_directory("P", "R", "mine", "e-P"), listed_file("G", "P", "g", (3, "h-g"), "e-G")];

    for (what, is_full, shared_page, own_page) in [
        ("the changes of both", false, &shared_folder[2..], &drive[2..]),
        ("all of both", true, &shared_folder[..], &drive[..]),
        ("the changes of both again", false, &shared_folder[2..], &drive[2..]),
    ] {
        for (root, page) in [(ListingRoot::Shortcut(shortcut), shared_page), (ListingRoot::Drive, own_page)] {
            write_listing(&mut store, root, is_full, page, "next-link");
            let shown = other_row(&mut store, "S3").expect("the row of what the shared folder holds");
            assert_eq!((shown.shortcut_target, shown.placement), (None, Placement::Skipped(SkipReason::Shared)), "{what}");
            let listed_shortcuts: Vec<LocalItemId> = store.read_items(|reader| reader.list_shortcuts()).unwrap().into_iter().map(|listed| listed.shortcut).collect();
            assert_eq!(listed_shortcuts, [shortcut], "{what}: the one that has a listing");
            assert_eq!(bound(&mut store, "P").cloud, own.cloud, "{what}");
            assert_eq!(bound(&mut store, "G").cloud, file.cloud, "{what}");
            assert_rules_hold(&mut store);
        }
    }
}
