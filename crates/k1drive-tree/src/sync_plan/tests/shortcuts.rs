//! A shortcut's directory and what is below it (`docs/design/shared-folders.md` §3.5, §3.6): what
//! is sent into it goes into the shared folder it points to, what is below a held shortcut
//! waits, a move across drives is a fault, and the removal of the shortcut removes it alone.

use k1drive_reason::Reason;

use super::*;

/// The item `item_id` of the owner's drive, `d2`, that the shortcut `2` points into.
fn owners(item_id: &str) -> CloudItemReference {
    CloudItemReference { drive_id: DriveId::new("d2").unwrap(), item_id: CloudItemId::new(item_id) }
}

/// The shortcut `2` in the root, both sides agreeing on it, which points to the folder `T`.
fn shortcut() -> Item {
    let mut shortcut = synced_directory(2, ROOT, "shared");
    shortcut.shortcut_target = Some(owners("T"));
    shortcut
}

/// `item`, bound to its item in the owner's drive.
fn of_owner(mut item: Item) -> Item {
    item.cloud_item = item.cloud_item.map(|binding| owners(binding.item_id.as_str()));
    item
}

/// `given`, with the shared folder of the shortcut `2` held by `hold`.
fn held(mut given: SyncPlanInput, hold: ShortcutHold) -> SyncPlanInput {
    given.shortcut_holds.insert(id(2), hold);
    given
}

#[test]
fn what_is_made_in_a_shortcut_is_sent_into_the_folder_it_points_to() {
    let given = input(vec![shortcut(), made_file(3, id(2), "new.txt"), made_directory(4, id(2), "new")]);
    assert_eq!(answer(&given, 3), cloud_step(CloudStep::SendNewFile { item: versions(&given, 3), parent: owners("T"), name: "new.txt".into() }));
    assert_eq!(answer(&given, 4), cloud_step(CloudStep::MakeDirectory { item: versions(&given, 4), parent: owners("T"), name: "new".into() }));
    // Moved within the shared folder, into it from a directory of it.
    let given = input(vec![shortcut(), of_owner(synced_directory(3, id(2), "d")), moved_here(of_owner(synced_file(4, id(3), "f")), id(2), "f")]);
    assert_eq!(answer(&given, 4), cloud_step(CloudStep::SendMove { item: versions(&given, 4), parent: owners("T"), name: "f".into() }));
}

#[test]
fn what_is_below_a_held_shortcut_waits_and_the_shortcut_itself_does_not() {
    let items = || vec![moved_here(shortcut(), ROOT, "renamed"), made_file(3, id(2), "new.txt"), removed_here(of_owner(synced_file(4, id(2), "f")))];
    let cases = [
        (ShortcutHold::ReadOnly, Answer::Wait(WaitReason::User(Reason::SharedReadOnly))),
        (ShortcutHold::NotGranted, Answer::Wait(WaitReason::User(Reason::NotGranted))),
        (ShortcutHold::Unreachable, Answer::Wait(WaitReason::User(Reason::Parent))),
        (ShortcutHold::ChangesNotListed, Answer::Wait(WaitReason::User(Reason::Parent))),
        (ShortcutHold::FirstListingNotEnded, Answer::Wait(WaitReason::User(Reason::BeingChecked))),
    ];
    for (hold, waits) in cases {
        let given = held(input(items()), hold);
        assert_eq!((answer(&given, 3), answer(&given, 4)), (waits.clone(), waits), "{hold:?}");
        assert_eq!(answer(&given, 2), cloud_step(CloudStep::SendMove { item: versions(&given, 2), parent: reference("root"), name: "renamed".into() }), "{hold:?}: the shortcut is the account's");
    }
    // The first listing under way is waited for.
    let mut given = held(input(items()), ShortcutHold::FirstListingNotEnded);
    given.listings_under_way.insert(ListingRoot::Shortcut(id(2)));
    assert_eq!((answer(&given, 3), answer(&given, 4)), (Answer::Wait(WaitReason::Listing), Answer::Wait(WaitReason::Listing)));
}

#[test]
fn a_removal_in_a_shortcut_waits_for_its_quiet_time_and_nothing_else_does() {
    let given = held(input(vec![shortcut(), made_file(3, id(2), "new.txt"), removed_here(of_owner(synced_file(4, id(2), "f")))]), ShortcutHold::RemovalsQuiet { until: 502 });
    assert_eq!(answer(&given, 4), Answer::Wait(WaitReason::Time { until: 502, reason: Reason::QuietTime }));
    assert_eq!(answer(&given, 3), cloud_step(CloudStep::SendNewFile { item: versions(&given, 3), parent: owners("T"), name: "new.txt".into() }));
    let given = SyncPlanInput { now: 502, ..given };
    assert_eq!(answer(&given, 4), cloud_step(CloudStep::SendFileRemoval { item: versions(&given, 4) }));
}

#[test]
fn a_listing_under_way_holds_what_its_own_root_lists() {
    // The account's listing under way: the shared folder's items do not wait for it.
    let mut given = input(vec![shortcut(), removed_in_cloud(synced_directory(3, ROOT, "d")), removed_in_cloud(of_owner(synced_directory(4, id(2), "e")))]);
    given.listings_under_way.insert(ListingRoot::Drive);
    assert_eq!(answer(&given, 3), Answer::Wait(WaitReason::Listing));
    assert_eq!(answer(&given, 4), folder_step(FolderStep::RemoveItem { item: versions(&given, 4) }));
    // The shared folder's: its items wait, and the account's do not.
    given.listings_under_way = BTreeSet::from([ListingRoot::Shortcut(id(2))]);
    assert_eq!(answer(&given, 3), folder_step(FolderStep::RemoveItem { item: versions(&given, 3) }));
    assert_eq!(answer(&given, 4), Answer::Wait(WaitReason::Listing));
}

#[test]
fn a_move_across_drives_is_a_fault() {
    let into_shared = input(vec![shortcut(), moved_here(synced_file(3, ROOT, "f"), id(2), "f")]);
    assert_eq!(answer(&into_shared, 3), Answer::OtherFault(PlanFault::MoveAcrossDrives(id(3))));
    let out_of_shared = input(vec![shortcut(), moved_here(of_owner(synced_file(3, id(2), "f")), ROOT, "f")]);
    assert_eq!(answer(&out_of_shared, 3), Answer::OtherFault(PlanFault::MoveAcrossDrives(id(3))));
}

#[test]
fn the_removal_of_a_shortcut_removes_it_alone_and_what_was_removed_below_waits_for_it() {
    let below = || vec![removed_here(of_owner(synced_directory(3, id(2), "d"))), removed_here(of_owner(synced_file(4, id(3), "f"))), of_owner(listed(5, ItemKind::File, id(2), "never-shown"))];
    let given = input([vec![removed_here(shortcut())], below()].concat());
    assert_eq!(answer(&given, 2), cloud_step(CloudStep::SendShortcutRemoval { item: versions(&given, 2) }), "whatever the shared folder holds");
    for number in [3, 4, 5] {
        assert_eq!(answer(&given, number), Answer::Wait(WaitReason::AnotherItem(id(2))), "item {number}");
    }
    // A request about an item below is not settled: the shortcut waits for it.
    let mut busy = given.clone();
    busy.items_with_running_step.insert(id(4));
    assert_eq!(answer(&busy, 2), Answer::Wait(WaitReason::AnotherItem(id(4))));
    // Held, the shared folder holds nothing of its shortcut's removal.
    let held = held(given, ShortcutHold::ReadOnly);
    assert_eq!(answer(&held, 2), cloud_step(CloudStep::SendShortcutRemoval { item: versions(&held, 2) }));
}
