//! A shortcut's directory and what is below it (`docs/design/shared-folders.md` §3.5, §3.6): what
//! is sent into it goes into the shared folder it points to, what is below a held shortcut
//! waits, a move across drives is a fault, the removal of the shortcut removes it alone, and a
//! removal of the owner's items waits for the person's answer (§3.11).

use k1drive_reason::Reason;

use super::*;

/// The item `item_id` of the owner's drive, `d2`, that the shortcut `2` points into.
fn owners(item_id: &str) -> CloudItemReference {
    CloudItemReference { drive_id: DriveId::new("d2").unwrap(), item_id: CloudItemId::new(item_id) }
}

/// The cloud file system of the folder `T`, shared with the account.
const SHARED: CloudFileSystemId = CloudFileSystemId::new(2);

/// The shortcut `2` in the root, both sides agreeing on it.
fn shortcut() -> Item {
    synced_directory(2, ROOT, "shared")
}

/// `item`, of the shared folder `T`, and bound to its item in the owner's drive when it is bound.
fn of_owner(mut item: Item) -> Item {
    item.cloud_item = item.cloud_item.map(|binding| owners(binding.item_id.as_str()));
    item.cloud_file_system = SHARED;
    item
}

/// [`input`] of `items`, with the folder `T` shown at the row `shown_at`.
fn input_shown_at(shown_at: i64, items: Vec<Item>) -> SyncPlanInput {
    let mut given = input(items);
    let own = given.cloud_file_systems.find(CloudFileSystemId::OWN).unwrap().clone();
    given.cloud_file_systems = CloudFileSystems::new(vec![own, CloudFileSystem { id: SHARED, folder: owners("T"), shown_at: id(shown_at), inside: None }]);
    given
}

/// The same with the folder shown at the shortcut `2`.
fn shared_input(items: Vec<Item>) -> SyncPlanInput {
    input_shown_at(2, items)
}

/// `given`, with the shared folder held by `hold`.
fn held(mut given: SyncPlanInput, hold: SharedFolderHold) -> SyncPlanInput {
    given.shared_folder_holds.insert(SHARED, hold);
    given
}

/// `given`, with the removals of `items` confirmed by the person.
fn confirmed(mut given: SyncPlanInput, items: &[i64]) -> SyncPlanInput {
    given.confirmed_removals.extend(items.iter().map(|number| id(*number)));
    given
}

/// A removal of the owner's item that waits for the person's answer.
const NOT_CONFIRMED: Answer = Answer::Wait(WaitReason::User(Reason::RemovalNotConfirmed));

#[test]
fn what_is_made_in_a_shortcut_is_sent_into_the_folder_it_points_to() {
    let given = shared_input(vec![shortcut(), of_owner(made_file(3, id(2), "new.txt")), of_owner(made_directory(4, id(2), "new"))]);
    assert_eq!(answer(&given, 3), cloud_step(CloudStep::SendNewFile { item: versions(&given, 3), parent: owners("T"), name: "new.txt".into() }));
    assert_eq!(answer(&given, 4), cloud_step(CloudStep::MakeDirectory { item: versions(&given, 4), parent: owners("T"), name: "new".into() }));
    // Moved within the shared folder, into it from a directory of it.
    let given = shared_input(vec![shortcut(), of_owner(synced_directory(3, id(2), "d")), moved_here(of_owner(synced_file(4, id(3), "f")), id(2), "f")]);
    assert_eq!(answer(&given, 4), cloud_step(CloudStep::SendMove { item: versions(&given, 4), parent: owners("T"), name: "f".into() }));
}

/// A directory made here, with a file in it, and not sent when a shortcut of its name comes: it
/// stays the user's own, under a conflict copy's name, and is sent into the account's drive; the
/// shortcut is shown at its name after it. A directory of the account's that comes is one with it.
#[test]
fn a_directory_made_under_the_name_of_a_shortcut_that_comes_stays_the_users_own() {
    let comes = listed(3, ItemKind::Directory, ROOT, "Trips");
    let made = |name: &str| [made_directory(2, ROOT, name), made_file(4, id(2), "mine.txt")];
    let given = input(made("Trips").into_iter().chain([comes.clone()]).collect());
    assert_eq!(answer(&given, 2), row_step(RowStep::MergeItems { local: versions(&given, 2), cloud: versions(&given, 3) }), "a directory of the account's");

    let given = input_shown_at(3, made("Trips").into_iter().chain([comes.clone()]).collect());
    assert_eq!(answer(&given, 2), folder_step(FolderStep::RenameToConflictCopy { item: versions(&given, 2), name: "Trips-pc".into() }));
    assert_eq!(answer(&given, 3), Answer::Wait(WaitReason::AnotherItem(id(2))));
    assert_eq!(answer(&given, 4), Answer::Wait(WaitReason::AnotherItem(id(2))));

    let given = input_shown_at(3, made("Trips-pc").into_iter().chain([comes]).collect());
    assert_eq!(answer(&given, 2), cloud_step(CloudStep::MakeDirectory { item: versions(&given, 2), parent: reference("root"), name: "Trips-pc".into() }));
    assert_eq!(answer(&given, 3), folder_step(FolderStep::ShowItem { item: versions(&given, 3) }));
    assert_eq!(answer(&given, 4), Answer::Wait(WaitReason::AnotherItem(id(2))), "sent into the user's own directory, once the cloud has it");
}

#[test]
fn what_is_below_a_held_shortcut_waits_and_the_shortcut_itself_does_not() {
    let items = || vec![moved_here(shortcut(), ROOT, "renamed"), of_owner(made_file(3, id(2), "new.txt")), removed_here(of_owner(synced_file(4, id(2), "f")))];
    let cases = [
        (SharedFolderHold::ReadOnly, Answer::Wait(WaitReason::User(Reason::SharedReadOnly))),
        (SharedFolderHold::NotGranted, Answer::Wait(WaitReason::User(Reason::NotGranted))),
        (SharedFolderHold::Unreachable, Answer::Wait(WaitReason::User(Reason::Parent))),
        (SharedFolderHold::ChangesNotListed, Answer::Wait(WaitReason::User(Reason::Parent))),
        (SharedFolderHold::FirstListingNotEnded, Answer::Wait(WaitReason::User(Reason::BeingChecked))),
    ];
    for (hold, waits) in cases {
        let given = held(shared_input(items()), hold);
        assert_eq!((answer(&given, 3), answer(&given, 4)), (waits.clone(), NOT_CONFIRMED), "{hold:?}: until it is confirmed the removal waits for the answer");
        let given = confirmed(given, &[4]);
        assert_eq!((answer(&given, 3), answer(&given, 4)), (waits.clone(), waits), "{hold:?}");
        assert_eq!(answer(&given, 2), cloud_step(CloudStep::SendMove { item: versions(&given, 2), parent: reference("root"), name: "renamed".into() }), "{hold:?}: the shortcut is the account's");
    }
    // The first listing under way is waited for.
    let mut given = held(confirmed(shared_input(items()), &[4]), SharedFolderHold::FirstListingNotEnded);
    given.listings_under_way.insert(SHARED);
    assert_eq!((answer(&given, 3), answer(&given, 4)), (Answer::Wait(WaitReason::Listing), Answer::Wait(WaitReason::Listing)));
}

#[test]
fn a_removal_in_a_shared_folder_waits_for_the_answer_and_nothing_else_does() {
    let items = || vec![shortcut(), of_owner(made_file(3, id(2), "new.txt")), removed_here(of_owner(synced_file(4, id(2), "f"))), removed_here(synced_file(5, ROOT, "own"))];
    let given = shared_input(items());
    assert_eq!(answer(&given, 4), NOT_CONFIRMED);
    assert_eq!(answer(&given, 3), cloud_step(CloudStep::SendNewFile { item: versions(&given, 3), parent: owners("T"), name: "new.txt".into() }));
    assert_eq!(answer(&given, 5), cloud_step(CloudStep::SendFileRemoval { item: versions(&given, 5) }), "a file of the account's own");
    let given = confirmed(given, &[4]);
    assert_eq!(answer(&given, 4), cloud_step(CloudStep::SendFileRemoval { item: versions(&given, 4) }));
}

#[test]
fn everything_removed_with_a_directory_of_a_shared_folder_waits_by_itself() {
    let items = vec![shortcut(), removed_here(of_owner(synced_directory(3, id(2), "d"))), removed_here(of_owner(synced_file(4, id(3), "f"))), removed_here(of_owner(synced_file(5, id(3), "g")))];
    let given = shared_input(items);
    for number in [3, 4, 5] {
        assert_eq!(answer(&given, number), NOT_CONFIRMED, "item {number}");
    }
    // What is confirmed goes; the directory waits for what is not, though it is confirmed itself:
    // its removal would take the file.
    let given = confirmed(given, &[3, 4]);
    assert_eq!(answer(&given, 3), Answer::Wait(WaitReason::AnotherItem(id(5))));
    assert_eq!(answer(&given, 4), cloud_step(CloudStep::SendFileRemoval { item: versions(&given, 4) }));
    assert_eq!(answer(&given, 5), NOT_CONFIRMED);
    // All confirmed, the directory's removal takes everything, as in the account's own files.
    let given = confirmed(given, &[5]);
    assert_eq!(answer(&given, 3), cloud_step(CloudStep::SendDirectoryRemoval { item: versions(&given, 3), below: vec![versions(&given, 4), versions(&given, 5)] }));
    assert_eq!(answer(&given, 4), Answer::Wait(WaitReason::AnotherItem(id(3))));
}

#[test]
fn a_file_moved_over_the_owners_file_removes_it_without_asking() {
    let items = vec![shortcut(), moved_here(of_owner(synced_file(3, id(2), "a.txt")), id(2), "B.txt"), removed_here(of_owner(synced_file(4, id(2), "b.txt")))];
    let given = shared_input(items);
    assert_eq!(answer(&given, 4), cloud_step(CloudStep::SendFileRemoval { item: versions(&given, 4) }));
    assert_eq!(answer(&given, 3), Answer::Wait(WaitReason::AnotherItem(id(4))), "the name is free once the other is gone");
}

#[test]
fn a_file_the_owner_changed_after_it_was_removed_here_comes_back_unasked() {
    let given = shared_input(vec![shortcut(), with_content_in_cloud(removed_here(of_owner(synced_file(3, id(2), "f"))), hashed("theirs"))]);
    assert_eq!(answer(&given, 3), folder_step(FolderStep::ShowItem { item: versions(&given, 3) }));
}

#[test]
fn a_directory_removed_with_a_shortcut_in_it_takes_the_shortcut_alone() {
    let inner = removed_here(synced_directory(4, id(3), "shared"));
    let items = vec![
        removed_here(synced_directory(3, ROOT, "own")),
        inner,
        removed_here(of_owner(synced_file(5, id(4), "f"))),
        with_content_in_cloud(removed_here(of_owner(synced_file(6, id(4), "changed"))), hashed("theirs")),
        of_owner(listed(7, ItemKind::File, id(4), "never-shown")),
    ];
    let given = input_shown_at(4, items);
    let below = [4, 5, 6].map(|number| versions(&given, number)).to_vec();
    assert_eq!(answer(&given, 3), cloud_step(CloudStep::SendDirectoryRemoval { item: versions(&given, 3), below }), "what the owner has that was never shown here keeps nothing back");
    for number in [4, 5, 6, 7] {
        assert_eq!(answer(&given, number), Answer::Wait(WaitReason::AnotherItem(id(3))), "item {number}");
    }
}

#[test]
fn a_listing_under_way_holds_what_is_of_its_own_file_system() {
    // The account's listing under way: the shared folder's items do not wait for it.
    let mut given = shared_input(vec![shortcut(), removed_in_cloud(synced_directory(3, ROOT, "d")), removed_in_cloud(of_owner(synced_directory(4, id(2), "e")))]);
    given.listings_under_way.insert(CloudFileSystemId::OWN);
    assert_eq!(answer(&given, 3), Answer::Wait(WaitReason::Listing));
    assert_eq!(answer(&given, 4), folder_step(FolderStep::RemoveItem { item: versions(&given, 4) }));
    // The shared folder's: its items wait, and the account's do not.
    given.listings_under_way = BTreeSet::from([SHARED]);
    assert_eq!(answer(&given, 3), folder_step(FolderStep::RemoveItem { item: versions(&given, 3) }));
    assert_eq!(answer(&given, 4), Answer::Wait(WaitReason::Listing));
}

#[test]
fn a_move_across_drives_is_a_fault() {
    let into_shared = shared_input(vec![shortcut(), moved_here(synced_file(3, ROOT, "f"), id(2), "f")]);
    assert_eq!(answer(&into_shared, 3), Answer::OtherFault(PlanFault::MoveAcrossDrives(id(3))));
    let out_of_shared = shared_input(vec![shortcut(), moved_here(of_owner(synced_file(3, id(2), "f")), ROOT, "f")]);
    assert_eq!(answer(&out_of_shared, 3), Answer::OtherFault(PlanFault::MoveAcrossDrives(id(3))));
}

#[test]
fn the_removal_of_a_shortcut_removes_it_alone_and_what_was_removed_below_waits_for_it() {
    let below = || vec![removed_here(of_owner(synced_directory(3, id(2), "d"))), removed_here(of_owner(synced_file(4, id(3), "f"))), of_owner(listed(5, ItemKind::File, id(2), "never-shown"))];
    let given = shared_input([vec![removed_here(shortcut())], below()].concat());
    assert_eq!(answer(&given, 2), cloud_step(CloudStep::SendShortcutRemoval { item: versions(&given, 2) }), "whatever the shared folder holds");
    for number in [3, 4, 5] {
        assert_eq!(answer(&given, number), Answer::Wait(WaitReason::AnotherItem(id(2))), "item {number}");
    }
    // A request about an item below is not settled: the shortcut waits for it.
    let mut busy = given.clone();
    busy.items_with_running_step.insert(id(4));
    assert_eq!(answer(&busy, 2), Answer::Wait(WaitReason::AnotherItem(id(4))));
    // Held, the shared folder holds nothing of its shortcut's removal.
    let held = held(given, SharedFolderHold::ReadOnly);
    assert_eq!(answer(&held, 2), cloud_step(CloudStep::SendShortcutRemoval { item: versions(&held, 2) }));
}

/// The account's listing under way says the shortcut is gone: whether what is in the folder can be
/// shown is not known until it ends, and waits for it.
#[test]
fn what_is_in_a_shared_folder_waits_for_the_listing_that_took_its_shortcut() {
    let new = || of_owner(listed(3, ItemKind::File, id(2), "new.txt"));
    let mut given = shared_input(vec![removed_in_cloud(shortcut()), new()]);
    given.folder_visibility.insert(id(3), FolderVisibility::NotKnownYet);
    given.listings_under_way.insert(CloudFileSystemId::OWN);
    assert_eq!(answer(&given, 3), Answer::Wait(WaitReason::Listing));
    // The shortcut there, the account's listing is nothing to it.
    let mut given = shared_input(vec![shortcut(), new()]);
    given.listings_under_way.insert(CloudFileSystemId::OWN);
    assert_eq!(answer(&given, 3), folder_step(FolderStep::ShowItem { item: versions(&given, 3) }));
}

/// `given`, with the folder `U` shared with the account too: shown at the row `20`, its drive that
/// of `T` or another's, and a full listing of it asked for or under way.
fn with_a_second_folder(mut given: SyncPlanInput, drive: &str) -> SyncPlanInput {
    let second = CloudFileSystemId::new(3);
    let folder = CloudItemReference { drive_id: DriveId::new(drive).unwrap(), item_id: CloudItemId::new("U") };
    let shared = given.cloud_file_systems.find(SHARED).unwrap().clone();
    let own = given.cloud_file_systems.find(CloudFileSystemId::OWN).unwrap().clone();
    given.cloud_file_systems = CloudFileSystems::new(vec![own, shared, CloudFileSystem { id: second, folder, shown_at: id(20), inside: None }]);
    given.full_listings_to_end.insert(second);
    given
}

/// What one shared folder does not have any more may have been moved to another of the same owner's,
/// which a full listing is to say (`docs/design/shared-folders.md` §3.4): its removal here waits,
/// changed or not, removed here too or not; and what was made in the folder here is sent all the
/// same.
#[test]
fn a_removal_waits_for_the_full_listing_of_another_folder_in_the_drive_and_an_upload_does_not() {
    let gone_from_both = {
        let mut item = removed_in_cloud(of_owner(synced_file(6, id(2), "both")));
        item.local = None;
        item
    };
    let items = || {
        vec![
            shortcut(),
            removed_in_cloud(of_owner(synced_directory(3, id(2), "d"))),
            removed_in_cloud(of_owner(synced_file(4, id(3), "f"))),
            with_content_here(removed_in_cloud(of_owner(synced_file(5, id(2), "changed"))), written_here()),
            gone_from_both.clone(),
            of_owner(made_file(7, id(2), "new.txt")),
            with_content_here(of_owner(synced_file(8, id(2), "edited")), hashed_here("mine")),
            removed_in_cloud(synced_file(9, ROOT, "own")),
        ]
    };
    let given = with_a_second_folder(shared_input(items()), "d2");
    for number in [3, 4, 5, 6] {
        assert_eq!(answer(&given, number), Answer::Wait(WaitReason::Listing), "item {number}");
    }
    assert_eq!(answer(&given, 7), cloud_step(CloudStep::SendNewFile { item: versions(&given, 7), parent: owners("T"), name: "new.txt".into() }));
    assert!(matches!(answer(&given, 8), Answer::Step(SyncStep::Cloud(CloudStep::SendContent { .. }))), "{:?}", answer(&given, 8));
    assert_eq!(answer(&given, 9), folder_step(FolderStep::RemoveItem { item: versions(&given, 9) }), "the account's own");

    // Nothing is waited for: a folder in another drive, and one that cannot be read, whose listing
    // may never end.
    let unreadable = |hold| {
        let mut given = with_a_second_folder(shared_input(items()), "d2");
        given.shared_folder_holds.insert(CloudFileSystemId::new(3), hold);
        given
    };
    for given in [with_a_second_folder(shared_input(items()), "d3"), unreadable(SharedFolderHold::Unreachable), unreadable(SharedFolderHold::NotGranted), unreadable(SharedFolderHold::ChangesNotListed)] {
        assert_eq!(answer(&given, 4), folder_step(FolderStep::RemoveItem { item: versions(&given, 4) }));
        assert_eq!(answer(&given, 5), row_step(RowStep::GiveUpBinding { item: versions(&given, 5) }));
    }
    assert_eq!(answer(&unreadable(SharedFolderHold::ReadOnly), 4), Answer::Wait(WaitReason::Listing), "it can be listed");
}

/// What the rows say a shared folder does not have is not known of one that was not listed to its
/// end: its first listing has not ended, a full one was asked for, or the owner does not let it be
/// read. Nothing is taken away here for it, nothing bound is sent as new, and no full listing is
/// asked for time and again. An item of the account's is decided as ever.
#[test]
fn nothing_is_taken_for_gone_from_a_shared_folder_that_was_not_listed_to_its_end() {
    let mut bound_by_mark = of_owner(synced_file(5, id(2), "marked"));
    (bound_by_mark.cloud, bound_by_mark.synced_place, bound_by_mark.synced_content) = (None, None, None);
    let in_a_directory_not_listed = moved_in_cloud(of_owner(synced_file(6, id(2), "moved")), id(3), "moved");
    let items = vec![shortcut(), removed_in_cloud(of_owner(synced_directory(3, id(2), "d"))), removed_in_cloud(of_owner(synced_file(4, id(2), "f"))), bound_by_mark, in_a_directory_not_listed, removed_in_cloud(synced_file(9, ROOT, "own"))];
    let held = |hold: Option<SharedFolderHold>| {
        let mut given = shared_input(items.clone());
        given.shared_folder_holds = hold.map(|hold| (SHARED, hold)).into_iter().collect();
        given.folder_visibility.insert(id(6), FolderVisibility::NotKnownYet);
        given
    };
    let mut asked = held(None);
    asked.full_listings_to_end.insert(SHARED);
    for given in [held(Some(SharedFolderHold::FirstListingNotEnded)), held(Some(SharedFolderHold::Unreachable)), held(Some(SharedFolderHold::NotGranted)), held(Some(SharedFolderHold::ChangesNotListed)), asked] {
        for number in [3, 4, 5, 6] {
            assert_eq!(answer(&given, number), Answer::Wait(WaitReason::Listing), "item {number}, {:?}", given.shared_folder_holds);
        }
        assert_eq!(answer(&given, 9), folder_step(FolderStep::RemoveItem { item: versions(&given, 9) }), "the account's own");
    }
    for given in [held(None), held(Some(SharedFolderHold::ReadOnly))] {
        assert_eq!(answer(&given, 4), folder_step(FolderStep::RemoveItem { item: versions(&given, 4) }));
        assert_eq!(answer(&given, 5), row_step(RowStep::GiveUpBinding { item: versions(&given, 5) }));
        assert_eq!(answer(&given, 6), Answer::OtherFault(PlanFault::FullListingNeeded(id(6))));
    }
}
