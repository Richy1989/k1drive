//! What a plan is made from, over a store in memory: the store's rows read through the
//! plan's own reading.

use super::*;
use crate::item_store::tests::listed_drive::{in_other_drive, listed_directory, listed_file, listed_gone, listed_root, listed_shortcut, not_placed, other_reference, store_with_listed_root, write_listing_of_changes};
use crate::item_store::tests::shown_items::{assert_rules_hold, bound, listed_content, show, show_listed_file};
use crate::item_store::tests::shared_folder::{shared_folder_id, write_full_listing, SharedFolder};
use crate::item_store::tests::{make_file, place};
use crate::model::{ChangePageEnd, LocalVersionChange};
use crate::sync_plan::make_temporary_name;
use crate::{ConfirmedItem, FactStanding, FolderStep, CloudStep, ItemVersions, ItemsNeverShown, CloudFileSystemId, PlanFault, Refusal, RefusedVersion, RowStep, StepCommitOutcome, SyncStep, TreeStore, WaitReason};

#[test]
fn each_case_of_a_reading_is_enough_or_reads_more() {
    let window = ReadWindow { unsent: 4, of_each_other_kind: 4 };
    let reading = WindowReading { unsent_read: 4, is_unsent_read_whole: false, unsent_waiting_for_user: 0, is_all_read: false, has_step: true };
    assert_eq!(decide_window(4, window, reading), WindowDecision::Enough, "a window of unsent items that can have a step");
    assert_eq!(decide_window(4, window, WindowReading { is_all_read: true, has_step: false, unsent_waiting_for_user: 4, ..reading }), WindowDecision::Enough, "everything was read");
    assert_eq!(decide_window(4, window, WindowReading { has_step: false, ..reading }), WindowDecision::ReadMore(ReadWindow { unsent: 8, of_each_other_kind: 8 }), "no step at all, and more is there");
    assert_eq!(decide_window(4, window, WindowReading { unsent_waiting_for_user: 1, ..reading }), WindowDecision::ReadMore(ReadWindow { unsent: 8, of_each_other_kind: 4 }), "one of the window waits for the user: the window moves on");
    let wider = ReadWindow { unsent: 8, of_each_other_kind: 4 };
    assert_eq!(decide_window(4, wider, WindowReading { unsent_read: 8, unsent_waiting_for_user: 4, ..reading }), WindowDecision::Enough, "four that can have a step are in it");
    assert_eq!(decide_window(4, wider, WindowReading { unsent_read: 6, is_unsent_read_whole: true, unsent_waiting_for_user: 5, ..reading }), WindowDecision::Enough, "no more unsent items are there");
}

const ROOT: LocalItemId = LocalItemId::ROOT;

/// What a caller tells the reading when it knows nothing of its own: the reader of pinned
/// files asked, 100 of each kind read at first.
fn facts() -> CallerFacts {
    CallerFacts {
        items_with_running_step: BTreeSet::new(),
        destinations_of_running_steps: BTreeSet::new(),
        is_cloud_full: false,
        now: 10_000,
        computer_name: "pc".into(),
        items_left_by_start_up_check: BTreeSet::new(),
        next_tries: BTreeMap::new(),
        items_read_at_once: 100,
        is_pinned_files_reader_asked: true,
        shared_folder_holds: Default::default(),
    }
}

fn plan(store: &mut TreeStore, facts: &CallerFacts) -> SyncPlanReading {
    store.read_items(|items| plan_next_steps(items, facts, &|_| ItemFacts::default())).unwrap()
}

fn step_of(reading: &SyncPlanReading, item: LocalItemId) -> Option<SyncStep> {
    reading.plan.steps.iter().find(|step| step.local_item_id() == item).cloned()
}

/// The cloud refuses `item` for good as it is.
fn refuse_for_good(store: &mut TreeStore, item: LocalItemId) {
    let row = store.item_store().find_item(item).unwrap().expect("a row");
    let refusal = Refusal { reason: Reason::Forbidden, version: RefusedVersion::Shown(row.local.expect("shown")) };
    assert_eq!(store.step_memory().remember_refusal(item, row.unsent_since, &refusal).unwrap(), FactStanding::StillSaid);
}

/// A window full of unsent items that cannot be sent, a step of another kind planned, and
/// a newer unsent item beyond the window.
#[test]
fn unsent_items_that_wait_for_the_user_do_not_hold_the_window_while_another_step_is_planned() {
    let mut store = store_with_listed_root();
    let refused: Vec<LocalItemId> = (0..3).map(|number| make_file(&mut store, ROOT, &format!("refused-{number}.txt"))).collect();
    for item in &refused {
        refuse_for_good(&mut store, *item);
    }
    let newer = make_file(&mut store, ROOT, "newer.txt");
    write_listing_of_changes(&mut store, &[listed_file("T", "R", "theirs.txt", (3, "h-t"), "e-T")]);
    let listed = bound(&mut store, "T").local_item_id;

    let reading = plan(&mut store, &CallerFacts { items_read_at_once: 2, ..facts() });
    assert!(matches!(step_of(&reading, listed), Some(SyncStep::Folder(_))), "the step that kept the window from being widened: {:?}", reading.plan);
    assert!(matches!(step_of(&reading, newer), Some(SyncStep::Cloud(_))), "the newer unsent item is planned past those that wait for the user: {:?}", reading.plan);
    assert_eq!(count_unsent_waiting_for_user(&refused.iter().copied().chain([newer]).collect::<Vec<_>>(), &reading.plan), 3);
}

#[test]
fn the_pinned_to_download_are_read_while_the_reader_is_asked_and_not_otherwise() {
    let mut store = store_with_listed_root();
    assert_eq!(plan(&mut store, &facts()).pinned_files_reading, PinnedFilesReading::NoneMissing, "no pin");
    let pinned = show_listed_file(&mut store, "P", "R", "pinned.txt", "h-p");
    store.set_pin(&crate::item_store::tests::listed_drive::reference("P"), true).unwrap();

    let asked = plan(&mut store, &facts());
    let missing = PinnedFilesToDownload { items: std::sync::Arc::new([pinned].into()), bytes: 3 };
    assert_eq!(asked.pinned_files_reading, PinnedFilesReading::SomeMissing(missing.clone()), "with all that is missing, found");
    assert_eq!(asked.pinned_files_reading.find_files_to_download(), Some(missing));
    assert_eq!(PinnedFilesReading::NoneMissing.find_files_to_download(), Some(PinnedFilesToDownload::default()));
    assert!(matches!(step_of(&asked, pinned), Some(SyncStep::Folder(FolderStep::DownloadContent { .. }))), "{:?}", asked.plan);

    let not_asked = plan(&mut store, &CallerFacts { is_pinned_files_reader_asked: false, ..facts() });
    assert_eq!(not_asked.pinned_files_reading, PinnedFilesReading::NotAsked);
    assert_eq!(not_asked.pinned_files_reading.find_files_to_download(), None, "nothing is known anew");
    assert_eq!(not_asked.plan.steps, Vec::new(), "the file agrees on everything, and nothing else gives it to a plan");
}

/// OneDrive gives a file's size below 0 in one listing and not in another (#412). While its content
/// tag is the same the file stays, downloaded or not, pinned or not, and nothing is planned of it but
/// the download a pin still waits for; with another content it goes.
#[test]
fn a_file_whose_size_is_lost_with_its_content_unchanged_stays_as_it_is_and_with_another_goes() {
    let sizeless = |item_id: &str, hash: &str| match listed_file(item_id, "R", &format!("{item_id}.txt"), (3, hash), "e-later") {
        k1drive_cloud::CloudChange::Present(state) => k1drive_cloud::CloudChange::Present(k1drive_cloud::CloudItemState { content: state.content.clone().map(|content| k1drive_cloud::CloudContent { size: None, ..content }), ..state }),
        other => panic!("{other:?}"),
    };
    for (is_on_disk, is_pinned) in [(false, false), (false, true), (true, false), (true, true)] {
        let what = format!("on disk {is_on_disk}, pinned {is_pinned}");
        let mut store = store_with_listed_root();
        let file = show_listed_file(&mut store, "A", "R", "A.txt", "h");
        if is_on_disk {
            store.item_store().set_content_presence(file, crate::ContentPresence::OnDisk).unwrap();
        }
        store.set_pin(&crate::item_store::tests::listed_drive::reference("A"), is_pinned).unwrap();
        let (row, steps) = (bound(&mut store, "A"), plan(&mut store, &facts()).plan.steps);
        assert_eq!(steps.len(), usize::from(is_pinned && !is_on_disk), "{what}");

        write_listing_of_changes(&mut store, &[sizeless("A", "h")]);
        assert_eq!(bound(&mut store, "A"), crate::Item { cloud_item_tag: Some("e-later".into()), ..row }, "{what}");
        let planned = |steps: &[SyncStep]| steps.iter().map(|step| matches!(step, SyncStep::Folder(FolderStep::DownloadContent { .. }))).collect::<Vec<_>>();
        assert_eq!(planned(&plan(&mut store, &facts()).plan.steps), planned(&steps), "{what}");

        write_listing_of_changes(&mut store, &[sizeless("A", "h-other")]);
        assert!(matches!(step_of(&plan(&mut store, &facts()), file), Some(SyncStep::Folder(FolderStep::RemoveItem { .. }))), "{what}");
    }
}

/// A file made here under the name of one the folder shows, as the cloud compares names,
/// steps aside; the first two names of its conflict copy are held by files the folder
/// shows, which agree on everything and so are read for nothing else. The plan takes the
/// third.
#[test]
fn the_holders_of_every_conflict_copy_name_the_plan_tries_until_a_free_one_are_given() {
    let mut store = store_with_listed_root();
    show_listed_file(&mut store, "N", "R", "Report.txt", "h-n");
    let first = show_listed_file(&mut store, "C1", "R", "Report-pc.txt", "h-c1");
    let second = show_listed_file(&mut store, "C2", "R", "Report-pc-2.txt", "h-c2");
    let file = make_file(&mut store, ROOT, "report.txt");

    let reading = plan(&mut store, &facts());
    let given: BTreeSet<LocalItemId> = reading.input.items.iter().map(|row| row.local_item_id).collect();
    assert!(given.contains(&first) && given.contains(&second), "{given:?}");
    match step_of(&reading, file) {
        Some(SyncStep::Folder(FolderStep::RenameToConflictCopy { name, .. })) => assert_eq!(name, "report-pc-3.txt"),
        other => panic!("the file steps aside: {other:?}\n{:?}", reading.plan),
    }
}

/// Two files exchange their names here: one goes through a temporary name in the cloud.
/// The first two temporary names of each are held by files the folder shows, which agree
/// on everything and so are read for nothing else. The plan takes the third.
#[test]
fn the_holders_of_every_temporary_name_the_plan_tries_until_a_free_one_are_given() {
    let mut store = store_with_listed_root();
    let a = show_listed_file(&mut store, "A", "R", "a", "h-a");
    let b = show_listed_file(&mut store, "B", "R", "b", "h-b");
    let mut holders = Vec::new();
    for item in [a, b] {
        for attempt in 1..=2 {
            let name = make_temporary_name(item, attempt);
            holders.push(show_listed_file(&mut store, &format!("T{item}-{attempt}"), "R", name.to_str().unwrap(), &format!("h-t{item}-{attempt}")));
        }
    }
    let mut move_here = |item, name: &str| store.item_store().apply(&LocalVersionChange::Moved { item, place: place(ROOT, name), is_name_ignored: false }).unwrap();
    move_here(a, "c");
    move_here(b, "a");
    move_here(a, "b");

    let reading = plan(&mut store, &facts());
    let given: BTreeSet<LocalItemId> = reading.input.items.iter().map(|row| row.local_item_id).collect();
    assert!(holders.iter().all(|holder| given.contains(holder)), "{given:?}");
    let through_temporary_name: Vec<(LocalItemId, OsString)> = reading
        .plan
        .steps
        .iter()
        .filter_map(|step| match step {
            SyncStep::Cloud(CloudStep::SendMove { item, name, .. }) if name.as_encoded_bytes().starts_with(b".k1drive-swap-") => Some((item.local_item_id, name.clone())),
            _ => None,
        })
        .collect();
    match through_temporary_name.as_slice() {
        [(item, name)] => assert_eq!(*name, make_temporary_name(*item, 3)),
        other => panic!("one of the two goes through a temporary name: {other:?}\n{:?}", reading.plan),
    }
}

/// A hold the caller knows comes first, then a first listing that has not ended; a folder
/// listed holds nothing (`docs/design/shared-folders.md` §3.5).
#[test]
fn a_shared_folder_whose_first_listing_has_not_ended_is_held_by_it_unless_it_cannot_be_read() {
    let mut store = store_with_listed_root();
    write_listing_of_changes(&mut store, &[listed_shortcut("S", "R", "listed", "T"), listed_shortcut("V", "R", "viewed", "U"), listed_shortcut("N", "R", "new", "W")]);
    let [listed, viewed, new] = ["T", "U", "W"].map(|folder| shared_folder_id(&mut store, folder));
    for folder in [listed, viewed] {
        write_full_listing(&mut store, folder, &[], "folder-link");
    }
    let holds = |store: &mut TreeStore, folder: CloudFileSystemId, hold: SharedFolderHold| {
        let facts = CallerFacts { shared_folder_holds: BTreeMap::from([(folder, hold)]), ..facts() };
        store.read_items(|items| describe_shared_folder_holds(items, &facts)).unwrap()
    };
    assert_eq!(holds(&mut store, viewed, SharedFolderHold::ReadOnly), BTreeMap::from([(viewed, SharedFolderHold::ReadOnly), (new, SharedFolderHold::FirstListingNotEnded)]));
    assert_eq!(holds(&mut store, new, SharedFolderHold::ReadOnly), BTreeMap::from([(new, SharedFolderHold::FirstListingNotEnded)]));
    assert_eq!(holds(&mut store, new, SharedFolderHold::Unreachable), BTreeMap::from([(new, SharedFolderHold::Unreachable)]));
}

/// The person's answer reaches the plan from what the steps remember: the removal of the
/// owner's item waits, and is sent once it is confirmed.
#[test]
fn the_removals_the_person_confirmed_are_given_to_the_plan() {
    let mut shared = SharedFolder::listed();
    let file = shared.show_file("F", "T", "f");
    shared.remove(file);
    assert_eq!(step_of(&plan(&mut shared.store, &facts()), file), None);
    let wait = plan(&mut shared.store, &facts()).plan.waits.into_iter().find(|wait| wait.item == file).map(|wait| wait.reason);
    assert_eq!(wait, Some(WaitReason::User(Reason::RemovalNotConfirmed)));
    assert_eq!(shared.store.item_store().confirm_removals(shared.id).unwrap(), 1);
    assert!(matches!(step_of(&plan(&mut shared.store, &facts()), file), Some(SyncStep::Cloud(CloudStep::SendFileRemoval { .. }))));
}

/// The shared folder of the fixture with the owner's directory `B` in it, shown with the file `C`,
/// and then a shortcut to `B` itself, whose first listing named `C`: the rows of `B`, at which the
/// folder is shown by itself now, and of `C`, and its file system.
fn shared_folder_with_one_inside() -> (SharedFolder, [LocalItemId; 2], CloudFileSystemId) {
    let mut shared = SharedFolder::listed();
    let directory = shared.show_directory("B", "T", "b");
    let file = shared.show_file("C", "B", "c");
    write_listing_of_changes(&mut shared.store, &[listed_shortcut("S2", "R", "inner", "B")]);
    let inner = shared_folder_id(&mut shared.store, "B");
    let in_folder = [in_other_drive(listed_file("C", "B", "c", (3, "h-C"), "e-C"))];
    write_full_listing(&mut shared.store, inner, &in_folder, "inner-link");
    shared.list(&in_folder);
    (shared, [directory, file], inner)
}

/// A directory the folder shows in a shared folder gets a shortcut of its own: the same directory
/// moves to the shortcut's place, with what is in it, and nothing is downloaded or removed. What was
/// made in it before that goes into the owner's folder all the same.
#[test]
fn a_directory_whose_folder_gets_a_shortcut_moves_there_with_what_is_in_it() {
    let (mut shared, [directory, file], inner) = shared_folder_with_one_inside();
    let made = make_file(&mut shared.store, directory, "new.txt");
    let reading = plan(&mut shared.store, &facts());
    let Some(SyncStep::Folder(FolderStep::MoveItem { item, .. })) = step_of(&reading, directory) else { panic!("{:?}", reading.plan) };
    let Some(SyncStep::Cloud(CloudStep::SendNewFile { item: new, parent, name, .. })) = step_of(&reading, made) else { panic!("{:?}", reading.plan) };
    assert_eq!((reading.plan.steps.len(), parent.clone()), (2, other_reference("B")), "{:?}", reading.plan.steps);

    assert_eq!(shared.store.item_store().commit_move_item(&item, false, None).unwrap(), StepCommitOutcome::Written);
    let confirmed = ConfirmedItem { web_link_extension: None, item: other_reference("N"), parent: other_reference("B"), name: name.clone(), content: Some(listed_content("h-N")), item_tag: "e-N".into() };
    assert_eq!(shared.store.item_store().commit_send_new_file(&new, &parent, &name, &confirmed, None).unwrap(), StepCommitOutcome::Written);
    assert_eq!(shared.row(directory).local.unwrap().place, Some(place(ROOT, "inner")));
    let row = shared.row(made);
    assert_eq!((row.cloud.unwrap().place, row.synced_place, row.cloud_file_system), (Some(place(directory, "new.txt")), Some(place(directory, "new.txt")), inner));
    assert_eq!(shared.row(file).local.unwrap().place, Some(place(directory, "c")));
    let settled = plan(&mut shared.store, &facts()).plan;
    assert_eq!((settled.steps, settled.faults), (vec![], vec![]));
    assert_rules_hold(&mut shared.store);

    // The shortcut goes: the directory moves back, and nothing is lost.
    write_listing_of_changes(&mut shared.store, &[listed_gone("S2")]);
    let reading = plan(&mut shared.store, &facts());
    assert!(matches!(step_of(&reading, directory), Some(SyncStep::Folder(FolderStep::MoveItem { .. }))), "{:?}", reading.plan);
    assert_eq!((reading.plan.steps.len(), reading.plan.faults), (1, vec![]));
}

/// Removed here once its folder has a shortcut of its own, the directory is the shortcut's: the
/// removal takes the shortcut alone, asks nothing, and the owner keeps the folder.
#[test]
fn a_directory_removed_after_its_folder_got_a_shortcut_takes_the_shortcut_alone() {
    let (mut shared, [directory, file], _) = shared_folder_with_one_inside();
    shared.remove(file);
    shared.remove(directory);
    assert_eq!(shared.store.item_store().reader().list_removals_to_confirm().unwrap(), []);
    let steps = plan(&mut shared.store, &facts()).plan.steps;
    let [SyncStep::Cloud(CloudStep::SendShortcutRemoval { item })] = steps.as_slice() else { panic!("{steps:?}") };
    assert_eq!(item.local_item_id, directory);
    assert_eq!(shared.store.item_store().commit_send_shortcut_removal(item).unwrap(), StepCommitOutcome::Written);
    // The folder is in the outer one again, as the cloud has it, and is shown there.
    let steps = plan(&mut shared.store, &facts()).plan.steps;
    assert!(matches!(steps.as_slice(), [SyncStep::Folder(FolderStep::ShowItem { item })] if item.local_item_id == shared.find("B").unwrap().local_item_id), "{steps:?}");
    assert_rules_hold(&mut shared.store);
}

/// The removals that were asked about before the shortcut came, of the same directory and of the one
/// above it: the questions go with it. An answer given before it came sends none of them either,
/// whether the plan made the step after it or before, and what is above comes back.
#[test]
fn no_removal_takes_a_folder_that_is_shown_at_a_shortcut_of_its_own_from_its_owner() {
    for is_confirmed in [false, true] {
        let mut shared = SharedFolder::listed();
        let above = shared.show_directory("D", "T", "d");
        let directory = shared.show_directory("B", "D", "b");
        shared.remove(directory);
        shared.remove(above);
        assert_eq!(shared.store.item_store().reader().list_removals_to_confirm().unwrap().len(), 2);
        if is_confirmed {
            assert_eq!(shared.store.item_store().confirm_removals(shared.id).unwrap(), 2);
        }
        let planned_before = step_of(&plan(&mut shared.store, &facts()), above);
        assert_eq!(matches!(planned_before, Some(SyncStep::Cloud(CloudStep::SendDirectoryRemoval { .. }))), is_confirmed, "{planned_before:?}");

        write_listing_of_changes(&mut shared.store, &[listed_shortcut("S2", "R", "inner", "B")]);
        assert_eq!(shared.store.item_store().reader().list_removals_to_confirm().unwrap(), []);
        assert_eq!(shared.store.item_store().confirm_removals(shared.id).unwrap(), 0);
        let reading = plan(&mut shared.store, &facts());
        assert!(matches!(step_of(&reading, directory), Some(SyncStep::Folder(FolderStep::ShowItem { .. }))), "shown at the shortcut, as new: {:?}", reading.plan);
        let Some(SyncStep::Row(RowStep::ForgetSyncedVersion { item })) = step_of(&reading, above) else { panic!("{:?}", reading.plan) };
        assert!(!shared.store.item_store().can_directory_removal_be_sent(&item, &[], &BTreeSet::new(), &BTreeSet::new()).unwrap());
        if let Some(SyncStep::Cloud(CloudStep::SendDirectoryRemoval { item, below })) = planned_before {
            assert!(!shared.store.item_store().can_directory_removal_be_sent(&item, &below, &BTreeSet::new(), &BTreeSet::new()).unwrap(), "the step before its request leaves");
        }
        let versions = ItemVersions::of(&shared.row(above));
        shared.store.item_store().commit_forget_synced_version(&versions).unwrap();
        assert!(matches!(step_of(&plan(&mut shared.store, &facts()), above), Some(SyncStep::Folder(FolderStep::ShowItem { .. }))), "the directory above comes back");
    }
}

/// A directory of a shared folder that holds a folder the account has a shortcut to, whether that
/// folder was never shown in it or was before the shortcut came: the folder shows nothing in it,
/// and it is not the folder's to remove (F299). The shortcut's own directory is.
#[test]
fn a_directory_holding_a_folder_that_is_shown_at_its_own_shortcut_is_not_empty() {
    for was_shown in [false, true] {
        let mut shared = SharedFolder::listed();
        let above = shared.show_directory("D", "T", "d");
        if was_shown {
            let directory = shared.show_directory("B", "D", "b");
            shared.remove(directory);
        }
        write_listing_of_changes(&mut shared.store, &[listed_shortcut("S2", "R", "inner", "B")]);
        if !was_shown {
            shared.list(&[in_other_drive(listed_directory("B", "D", "b", "e-B"))]);
        }
        let never_shown = |shared: &mut SharedFolder, directory| shared.store.item_store().reader().find_cloud_items_never_shown_below(directory).unwrap();
        let inner = bound(&mut shared.store, "S2").local_item_id;
        assert_eq!(never_shown(&mut shared, above), ItemsNeverShown::ShownAtShortcut(inner), "shown before: {was_shown}");
        shared.list(&[in_other_drive(not_placed(listed_file("N", "D", "a.one", (3, "h-N"), "e-N")))]);
        assert_eq!(never_shown(&mut shared, above), ItemsNeverShown::ShownAtShortcut(inner), "also beside an item that cannot be shown");
        let shortcut = shared.shortcut;
        assert_eq!(never_shown(&mut shared, shortcut), ItemsNeverShown::Nothing, "a shortcut's removal takes the shortcut alone");
        shared.list(&[listed_gone("N")]);
        write_listing_of_changes(&mut shared.store, &[listed_gone("S2")]);
        assert_eq!(never_shown(&mut shared, above), ItemsNeverShown::NotShownYet, "its shortcut gone, it comes back by itself");
    }
}

/// The items the plan asks a full listing for.
fn list_items_needing_a_full_listing(store: &mut TreeStore) -> Vec<LocalItemId> {
    plan(store, &facts()).plan.faults.iter().filter_map(|fault| if let PlanFault::FullListingNeeded(item) = fault { Some(*item) } else { None }).collect()
}

/// A shared folder that shows the file `X`, moved by its owner into a directory `D` whose place no
/// page has said yet: the listing that said so stopped before its next page. The row of `X`.
fn shared_folder_listed_in_part() -> (SharedFolder, LocalItemId) {
    let mut shared = SharedFolder::listed();
    let file = shared.show_file("X", "T", "x.txt");
    let listing = shared.store.item_store().begin_full_listing(shared.id).unwrap();
    let page = [in_other_drive(listed_file("X", "D", "x.txt", (3, "h-X"), "e-X2"))];
    shared.store.item_store().write_listed_changes(listing.id, &page, listing.began_at_count, &ChangePageEnd::NextPage("page-2".into())).unwrap();
    (shared, file)
}

/// The account's full listing, as after a change cursor that expired, does not name a shortcut any
/// more: what was in its folder goes with it, and no other full listing is asked for.
#[test]
fn a_shortcut_a_full_listing_does_not_name_goes_with_what_was_in_it() {
    let mut shared = SharedFolder::listed();
    let directory = shared.show_directory("D", "T", "d");
    let file = shared.show_file("X", "D", "x.txt");
    write_full_listing(&mut shared.store, CloudFileSystemId::OWN, &[listed_root()], "full-link");
    for item in [shared.shortcut, directory, file] {
        assert_eq!(shared.row(item).cloud, None);
    }
    assert_eq!(list_items_needing_a_full_listing(&mut shared.store), []);
    assert!(matches!(step_of(&plan(&mut shared.store, &facts()), file), Some(SyncStep::Folder(FolderStep::RemoveItem { .. }))));
}

/// While the listing of a shared folder stopped between two pages, what it wrote waits for it, also
/// once it is asked again and no page of it came: no plan asks for a full listing, and one of the
/// account's drive that ends meanwhile takes nothing of it.
#[test]
fn what_a_listing_of_a_shared_folder_wrote_in_part_waits_for_it() {
    let (mut shared, file) = shared_folder_listed_in_part();
    let waits = |shared: &mut SharedFolder| {
        let reading = plan(&mut shared.store, &facts());
        assert_eq!(reading.plan.faults, []);
        assert!(reading.plan.waits.iter().any(|wait| wait.item == file && wait.reason == WaitReason::Listing), "{:?}", reading.plan.waits);
    };
    waits(&mut shared);
    write_full_listing(&mut shared.store, CloudFileSystemId::OWN, &[listed_root(), listed_shortcut("S", "R", "shared", "T")], "full-link");
    assert!(shared.row(file).cloud.is_some());
    waits(&mut shared);
    let listing = shared.store.item_store().begin_full_listing(shared.id).unwrap();
    waits(&mut shared);
    let page = [in_other_drive(listed_file("X", "D", "x.txt", (3, "h-X"), "e-X2")), in_other_drive(listed_directory("D", "T", "d", "e-D"))];
    shared.store.item_store().write_listed_changes(listing.id, &page, listing.began_at_count, &ChangePageEnd::UpToDate("folder-link-2".into())).unwrap();
    assert_eq!(list_items_needing_a_full_listing(&mut shared.store), []);
    assert!(shared.row(file).cloud.is_some());
}

/// The shortcut goes while the listing of its folder stopped between two pages: what that wrote goes
/// with it, and no full listing is asked for, whether another folder of the owner's is shared or not.
#[test]
fn what_a_listing_wrote_in_part_goes_with_its_shortcut_and_no_full_listing() {
    for is_another_shared in [false, true] {
        let (mut shared, file) = shared_folder_listed_in_part();
        if is_another_shared {
            write_listing_of_changes(&mut shared.store, &[listed_shortcut("S2", "R", "other", "T2")]);
            let other = shared_folder_id(&mut shared.store, "T2");
            shared.store.item_store().begin_full_listing(other).unwrap();
        }
        write_listing_of_changes(&mut shared.store, &[listed_gone("S")]);
        assert_eq!(shared.row(file).cloud, None);
        assert_eq!(list_items_needing_a_full_listing(&mut shared.store), []);
        assert!(matches!(step_of(&plan(&mut shared.store, &facts()), file), Some(SyncStep::Folder(FolderStep::RemoveItem { .. }))));
        assert_eq!(shared.store.item_store().reader().list_full_listings_requested().unwrap(), []);
        assert_rules_hold(&mut shared.store);
    }
}

/// The cursor of a shared folder is refused, its full listing stops between two pages, and its
/// shortcut goes: no row is left that no listing names, and nothing asks for a full listing.
#[test]
fn a_refused_cursor_leaves_no_row_that_no_listing_names() {
    let mut shared = SharedFolder::listed();
    let directory = shared.show_directory("D", "T", "d");
    let file = shared.show_file("X", "D", "x.txt");
    let listing = shared.store.item_store().begin_full_listing_after_refused_cursor(shared.id).unwrap();
    let page = [in_other_drive(listed_file("Y", "E", "y.txt", (3, "h-Y"), "e-Y"))];
    shared.store.item_store().write_listed_changes(listing.id, &page, listing.began_at_count, &ChangePageEnd::NextPage("page-2".into())).unwrap();
    assert_eq!(list_items_needing_a_full_listing(&mut shared.store), [], "all of it waits for the listing under way");

    write_listing_of_changes(&mut shared.store, &[listed_gone("S")]);
    assert_eq!((shared.find("Y"), shared.find("E")), (None, None));
    assert_eq!([directory, file].map(|item| shared.row(item).cloud), [None, None]);
    let reading = plan(&mut shared.store, &facts());
    assert_eq!(reading.plan.faults, []);
    assert!(matches!(step_of(&reading, file), Some(SyncStep::Folder(FolderStep::RemoveItem { .. }))), "{:?}", reading.plan);
    assert_rules_hold(&mut shared.store);
}

/// The owner moves a directory from one shared folder to another: the cursors of both are refused,
/// and no removal is named. The first folder's full listing does not have the directory; nothing is
/// removed here, nor is what was changed here sent as new, until the second's full listing has ended,
/// which the first's asked for. Then the directory is moved, with what is in it.
#[test]
fn a_folder_moved_to_another_shared_folder_is_moved_here_once_that_is_listed() {
    let mut shared = SharedFolder::listed();
    let directory = shared.show_directory("D", "T", "d");
    let file = shared.show_file("X", "D", "x.txt");
    write_listing_of_changes(&mut shared.store, &[listed_shortcut("S2", "R", "second", "U")]);
    let second_directory = show(&mut shared.store, "S2");
    let second = shared_folder_id(&mut shared.store, "U");
    write_full_listing(&mut shared.store, second, &[], "second-link");
    let made = make_file(&mut shared.store, shared.shortcut, "new.txt");

    let listing = shared.store.item_store().begin_full_listing_after_refused_cursor(shared.id).unwrap();
    assert!(shared.store.item_store().write_listed_changes(listing.id, &[], listing.began_at_count, &ChangePageEnd::UpToDate("folder-link-2".into())).unwrap().is_cursor_written());
    let is_waiting = |shared: &mut SharedFolder, when: &str| {
        let reading = plan(&mut shared.store, &facts());
        for item in [directory, file] {
            assert!(reading.plan.waits.iter().any(|wait| wait.item == item && wait.reason == WaitReason::Listing), "{when}: {:?}", reading.plan);
        }
        assert!(matches!(step_of(&reading, made), Some(SyncStep::Cloud(CloudStep::SendNewFile { .. }))), "{when}: an upload does not wait: {:?}", reading.plan);
        assert_eq!((reading.plan.steps.len(), reading.plan.faults), (1, vec![]), "{when}");
    };
    is_waiting(&mut shared, "asked for");
    let listing = shared.store.item_store().begin_full_listing(second).unwrap();
    is_waiting(&mut shared, "begun");
    let arrived = [in_other_drive(listed_file("X", "D", "x.txt", (3, "h-X"), "e-X")), in_other_drive(listed_directory("D", "U", "d", "e-D2"))];
    shared.store.item_store().write_listed_changes(listing.id, &arrived, listing.began_at_count, &ChangePageEnd::UpToDate("second-link-2".into())).unwrap();

    let reading = plan(&mut shared.store, &facts());
    assert!(matches!(step_of(&reading, directory), Some(SyncStep::Folder(FolderStep::MoveItem { .. }))), "{:?}", reading.plan);
    assert_eq!((step_of(&reading, file), reading.plan.faults), (None, vec![]), "the file goes with its directory");
    assert_eq!(shared.row(directory).cloud.unwrap().place, Some(place(second_directory, "d")));
    assert_eq!(shared.store.item_store().reader().list_full_listings_requested().unwrap(), [], "each was listed once");
    assert_rules_hold(&mut shared.store);
}

/// The owner moves a folder that has a shortcut of its own out of the shared folder it was in, and the
/// person removes the shortcut here between two pages of that one's full listing, whose row still says
/// that the folder is in it. It is shown there, online-only, until the next full listing, which was
/// asked for; nothing is sent meanwhile, and what is gone from here is the owner's still.
#[test]
fn a_folder_moved_out_of_the_outer_one_whose_shortcut_goes_before_that_is_listed_is_shown_there_for_a_while() {
    let (mut shared, [directory, file], _) = shared_folder_with_one_inside();
    let run_the_folders_steps = |shared: &mut SharedFolder, when: &str| {
        while let Some(step) = plan(&mut shared.store, &facts()).plan.steps.first().cloned() {
            let mut items = shared.store.item_store();
            let outcome = match &step {
                SyncStep::Folder(FolderStep::ShowItem { item, .. }) => items.commit_show_item(item, false),
                SyncStep::Folder(FolderStep::MoveItem { item, .. }) => items.commit_move_item(item, false, None),
                SyncStep::Folder(FolderStep::RemoveItem { item, .. }) => items.commit_remove_item(item, None),
                sent => panic!("{when}: {sent:?}"),
            };
            assert_eq!(outcome.unwrap(), StepCommitOutcome::Written, "{when}: {step:?}");
        }
        [directory, file].map(|item| shared.row(item).local.and_then(|local| local.place))
    };
    run_the_folders_steps(&mut shared, "shown at its shortcut");
    let listing = shared.store.item_store().begin_full_listing_after_refused_cursor(shared.id).unwrap();
    shared.store.item_store().write_listed_changes(listing.id, &[], listing.began_at_count, &ChangePageEnd::NextPage("page-2".into())).unwrap();
    shared.remove(file);
    shared.remove(directory);
    let removed = ItemVersions::of(&shared.row(directory));
    assert!(matches!(step_of(&plan(&mut shared.store, &facts()), directory), Some(SyncStep::Cloud(CloudStep::SendShortcutRemoval { .. }))));
    assert_eq!(shared.store.item_store().commit_send_shortcut_removal(&removed).unwrap(), StepCommitOutcome::Written);

    let in_outer = [Some(place(shared.shortcut, "b")), Some(place(directory, "c"))];
    assert_eq!(run_the_folders_steps(&mut shared, "the shortcut is gone"), in_outer);
    shared.store.item_store().write_listed_changes(listing.id, &[], listing.began_at_count, &ChangePageEnd::UpToDate("folder-link-2".into())).unwrap();
    assert_eq!(run_the_folders_steps(&mut shared, "the listing under way ended"), in_outer);
    assert_eq!(shared.store.item_store().reader().list_full_listings_requested().unwrap(), [shared.id]);
    write_full_listing(&mut shared.store, shared.id, &[], "folder-link-3");
    assert_eq!(run_the_folders_steps(&mut shared, "the next full listing ended"), [None, None]);
    assert_rules_hold(&mut shared.store);
}

/// The cursor of one shared folder is refused, and a full listing of the other in the drive is asked
/// for: what is made and changed in that one goes while its full listing is asked for and under way,
/// as in the account's own files. What its first listing holds is another case: nothing of it is
/// known yet, and what is made in it waits.
#[test]
fn what_is_sent_into_a_shared_folder_waits_for_its_first_listing_alone() {
    let mut shared = SharedFolder::listed();
    write_listing_of_changes(&mut shared.store, &[listed_shortcut("S2", "R", "second", "U")]);
    let second_directory = show(&mut shared.store, "S2");
    let second = shared_folder_id(&mut shared.store, "U");
    let made = make_file(&mut shared.store, second_directory, "new.txt");
    let step_of_made = |shared: &mut SharedFolder| step_of(&plan(&mut shared.store, &facts()), made);
    assert_eq!(step_of_made(&mut shared), None, "not listed yet");
    let first = shared.store.item_store().begin_full_listing(second).unwrap();
    shared.store.item_store().write_listed_changes(first.id, &[], first.began_at_count, &ChangePageEnd::NextPage("page-2".into())).unwrap();
    assert_eq!(step_of_made(&mut shared), None, "its first listing is under way");
    shared.store.item_store().write_listed_changes(first.id, &[], first.began_at_count, &ChangePageEnd::UpToDate("second-link".into())).unwrap();
    let is_sent = |step: Option<SyncStep>| matches!(step, Some(SyncStep::Cloud(CloudStep::SendNewFile { .. })));
    assert!(is_sent(step_of_made(&mut shared)));

    shared.store.item_store().begin_full_listing_after_refused_cursor(shared.id).unwrap();
    assert_eq!(shared.store.item_store().reader().list_full_listings_requested().unwrap(), [second]);
    assert!(is_sent(step_of_made(&mut shared)), "asked for");
    let listing = shared.store.item_store().begin_full_listing(second).unwrap();
    assert!(is_sent(step_of_made(&mut shared)), "begun");
    shared.store.item_store().write_listed_changes(listing.id, &[], listing.began_at_count, &ChangePageEnd::NextPage("page-2".into())).unwrap();
    assert!(is_sent(step_of_made(&mut shared)), "between two pages");
}

/// The owner removes the directory while the listing is stopped, and the listing begins anew: its
/// end takes what the first one wrote in that directory, whether the folder showed the directory
/// before or not, and no full listing is asked for.
#[test]
fn what_a_listing_wrote_in_part_goes_at_the_end_of_the_one_begun_anew() {
    for was_directory_shown in [false, true] {
        let (mut shared, file) = if was_directory_shown {
            let mut shared = SharedFolder::listed();
            shared.show_directory("D", "T", "d");
            let file = shared.show_file("X", "T", "x.txt");
            shared.list(&[listed_gone("D")]);
            let listing = shared.store.item_store().begin_full_listing(shared.id).unwrap();
            let page = [in_other_drive(listed_file("X", "D", "x.txt", (3, "h-X"), "e-X2"))];
            shared.store.item_store().write_listed_changes(listing.id, &page, listing.began_at_count, &ChangePageEnd::NextPage("page-2".into())).unwrap();
            (shared, file)
        } else {
            shared_folder_listed_in_part()
        };
        write_full_listing(&mut shared.store, shared.id, &[], "folder-link-2");
        assert_eq!(shared.row(file).cloud, None, "the directory shown before: {was_directory_shown}");
        assert_eq!(list_items_needing_a_full_listing(&mut shared.store), [], "the directory shown before: {was_directory_shown}");
    }
}

/// What a listing wrote in part is the owner's also before a page says where its directory is: a
/// program removes the file here, and nothing is sent to the owner's drive, nobody having been
/// asked. Once its shortcut is gone, nothing of it is left to agree on.
#[test]
fn a_removal_of_what_a_listing_wrote_in_part_is_not_sent() {
    let (mut shared, file) = shared_folder_listed_in_part();
    shared.remove(file);
    let reading = plan(&mut shared.store, &facts());
    assert_eq!((reading.plan.steps, reading.plan.faults), (vec![], vec![]));

    write_listing_of_changes(&mut shared.store, &[listed_gone("S")]);
    assert_eq!(shared.store.item_store().find_item(file).unwrap(), None, "gone from both sides");
    let reading = plan(&mut shared.store, &facts());
    assert_eq!((step_of(&reading, file), reading.plan.faults), (None, vec![]));
}
