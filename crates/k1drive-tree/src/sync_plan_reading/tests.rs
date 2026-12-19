//! What a plan is made from, over a store in memory: the store's rows read through the
//! plan's own reading.

use super::*;
use crate::item_store::tests::listed_drive::{in_other_drive, listed_directory, listed_file, listed_shortcut, other_reference, store_with_listed_root, write_listing_of_changes};
use crate::item_store::tests::shown_items::{assert_rules_hold, bound, listed_content, show, show_listed_file};
use crate::item_store::tests::shared_folder::SharedFolder;
use crate::item_store::tests::{make_file, place};
use crate::model::{ChangePageEnd, LocalVersionChange};
use crate::sync_plan::make_temporary_name;
use crate::{ConfirmedItem, FactStanding, FolderStep, CloudStep, ItemVersions, ItemsNeverShown, ListingRoot, Refusal, RefusedVersion, RowStep, StepCommitOutcome, SyncStep, TreeStore};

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
        shortcut_holds: Default::default(),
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
    assert_eq!(asked.pinned_files_reading, PinnedFilesReading::SomeMissing(PinnedDownloadTotal { count: 1, bytes: 3 }), "with all that is missing, counted");
    assert_eq!(asked.pinned_files_reading.find_total(), Some(PinnedDownloadTotal { count: 1, bytes: 3 }));
    assert_eq!(PinnedFilesReading::NoneMissing.find_total(), Some(PinnedDownloadTotal::default()));
    assert!(matches!(step_of(&asked, pinned), Some(SyncStep::Folder(FolderStep::DownloadContent { .. }))), "{:?}", asked.plan);

    let not_asked = plan(&mut store, &CallerFacts { is_pinned_files_reader_asked: false, ..facts() });
    assert_eq!(not_asked.pinned_files_reading, PinnedFilesReading::NotAsked);
    assert_eq!(not_asked.pinned_files_reading.find_total(), None, "nothing is known anew");
    assert_eq!(not_asked.plan.steps, Vec::new(), "the file agrees on everything, and nothing else gives it to a plan");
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

/// A hold the caller knows comes first, then a first listing that has not ended; a shortcut
/// listed holds nothing (`docs/design/shared-folders.md` §3.5).
#[test]
fn a_shortcut_whose_first_listing_has_not_ended_is_held_unless_the_caller_holds_it() {
    let mut store = store_with_listed_root();
    write_listing_of_changes(&mut store, &[listed_shortcut("S", "R", "listed", "T"), listed_shortcut("V", "R", "viewed", "U"), listed_shortcut("N", "R", "new", "W")]);
    let [listed, viewed, new] = ["S", "V", "N"].map(|id| bound(&mut store, id).local_item_id);
    for shortcut in [listed, viewed] {
        let listing = store.item_store().begin_full_listing(ListingRoot::Shortcut(shortcut)).unwrap();
        let outcome = store.item_store().write_listed_changes(listing.id, &[], listing.began_at_count, &ChangePageEnd::UpToDate("folder-link".into())).unwrap();
        assert!(outcome.is_cursor_written());
    }
    let holds = |store: &mut TreeStore, caller: &[LocalItemId]| {
        let facts = CallerFacts { shortcut_holds: caller.iter().map(|shortcut| (*shortcut, ShortcutHold::ReadOnly)).collect(), ..facts() };
        store.read_items(|items| describe_shortcut_holds(items, &facts)).unwrap()
    };
    assert_eq!(holds(&mut store, &[viewed]), BTreeMap::from([(viewed, ShortcutHold::ReadOnly), (new, ShortcutHold::FirstListingNotEnded)]));
    assert_eq!(holds(&mut store, &[new]), BTreeMap::from([(new, ShortcutHold::ReadOnly)]));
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
    assert_eq!(shared.store.item_store().confirm_removals(shared.shortcut).unwrap(), 1);
    assert!(matches!(step_of(&plan(&mut shared.store, &facts()), file), Some(SyncStep::Cloud(CloudStep::SendFileRemoval { .. }))));
}

/// The shared folder of the fixture with the owner's directory `B` in it, shown with the file `C`,
/// and then a shortcut to `B` itself, shown in the root, whose first listing named `C`: the rows
/// of `B`, of `C` and of the new shortcut. The first shortcut's later listing is one of changes.
fn shared_folder_with_a_shortcut_into_it() -> (SharedFolder, [LocalItemId; 3]) {
    let mut shared = SharedFolder::listed();
    let directory = shared.show_directory("B", "T", "b");
    let file = shared.show_file("C", "B", "c");
    write_listing_of_changes(&mut shared.store, &[listed_shortcut("S2", "R", "inner", "B")]);
    let inner = show(&mut shared.store, "S2");
    let in_folder = [in_other_drive(listed_file("C", "B", "c", (3, "h-C"), "e-C"))];
    let listing = shared.store.item_store().begin_full_listing(ListingRoot::Shortcut(inner)).unwrap();
    shared.store.item_store().write_listed_changes(listing.id, &in_folder, listing.began_at_count, &ChangePageEnd::UpToDate("inner-link".into())).unwrap();
    shared.list(&in_folder);
    (shared, [directory, file, inner])
}

/// What is made in the new shortcut is sent into its target, and once confirmed it is in the new
/// shortcut, where the folder shows it: not in the directory the target had in the first one.
#[test]
fn a_file_made_in_a_shortcut_to_a_folder_shown_before_is_confirmed_in_that_shortcut() {
    let (mut shared, [_, _, inner]) = shared_folder_with_a_shortcut_into_it();
    let file = make_file(&mut shared.store, inner, "new.txt");
    let Some(SyncStep::Cloud(CloudStep::SendNewFile { item, parent, name, .. })) = step_of(&plan(&mut shared.store, &facts()), file) else { panic!("the file is not sent") };
    assert_eq!(parent, other_reference("B"));
    let made = ConfirmedItem { web_link_extension: None, item: other_reference("N"), parent: other_reference("B"), name: name.clone(), content: Some(listed_content("h-N")), item_tag: "e-N".into() };
    assert_eq!(shared.store.item_store().commit_send_new_file(&item, &parent, &name, &made, None).unwrap(), StepCommitOutcome::Written);
    let row = shared.row(file);
    let in_inner = Some(place(inner, "new.txt"));
    assert_eq!((row.cloud.and_then(|cloud| cloud.place), row.synced_place), (in_inner.clone(), in_inner));
}

/// The directory the target had in the first shortcut is taken off the folder, and what was in
/// it goes to the new shortcut. Removed here before the plan did it, it is no removal of the
/// owner's folder: nothing is asked, and no answer sends one.
#[test]
fn the_directory_a_new_shortcuts_target_had_is_no_removal_of_the_owners_folder() {
    let (mut shared, [directory, file, inner]) = shared_folder_with_a_shortcut_into_it();
    let Some(SyncStep::Folder(FolderStep::MoveItem { item, .. })) = step_of(&plan(&mut shared.store, &facts()), file) else { panic!("{:?}", plan(&mut shared.store, &facts()).plan) };
    assert_eq!(shared.store.item_store().commit_move_item(&item, false, None).unwrap(), StepCommitOutcome::Written);
    assert_eq!(shared.row(file).local.and_then(|local| local.place), Some(place(inner, "c")));
    assert!(matches!(step_of(&plan(&mut shared.store, &facts()), directory), Some(SyncStep::Folder(_))), "taken off the folder: {:?}", plan(&mut shared.store, &facts()).plan);

    shared.remove(directory);
    assert_eq!(shared.store.item_store().reader().list_removals_to_confirm().unwrap(), []);
    assert_eq!(shared.store.item_store().confirm_removals(shared.shortcut).unwrap(), 0);
    let steps = plan(&mut shared.store, &facts()).plan.steps;
    assert!(!steps.iter().any(|step| matches!(step, SyncStep::Cloud(_))), "{steps:?}");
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
            assert_eq!(shared.store.item_store().confirm_removals(shared.shortcut).unwrap(), 2);
        }
        let planned_before = step_of(&plan(&mut shared.store, &facts()), above);
        assert_eq!(matches!(planned_before, Some(SyncStep::Cloud(CloudStep::SendDirectoryRemoval { .. }))), is_confirmed, "{planned_before:?}");

        write_listing_of_changes(&mut shared.store, &[listed_shortcut("S2", "R", "inner", "B")]);
        assert_eq!(shared.store.item_store().reader().list_removals_to_confirm().unwrap(), []);
        assert_eq!(shared.store.item_store().confirm_removals(shared.shortcut).unwrap(), 0);
        for item in [directory, above] {
            let Some(SyncStep::Row(RowStep::ForgetSyncedVersion { item })) = step_of(&plan(&mut shared.store, &facts()), item) else { panic!("{:?}", plan(&mut shared.store, &facts()).plan) };
            assert!(!shared.store.item_store().can_directory_removal_be_sent(&item, &[], &BTreeSet::new(), &BTreeSet::new()).unwrap());
        }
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
        assert_eq!(never_shown(&mut shared, above), ItemsNeverShown::CannotBeShown, "shown before: {was_shown}");
        let shortcut = shared.shortcut;
        assert_eq!(never_shown(&mut shared, shortcut), ItemsNeverShown::Nothing, "a shortcut's removal takes the shortcut alone");
    }
}

/// What a program makes in the old directory of a folder that a shortcut came to goes into the
/// owner's folder, and from there to the shortcut, where the folder shows it.
#[test]
fn a_file_made_in_the_old_directory_of_a_shortcuts_target_goes_to_the_shortcut() {
    let (mut shared, [directory, _, inner]) = shared_folder_with_a_shortcut_into_it();
    let file = make_file(&mut shared.store, directory, "new.txt");
    let Some(SyncStep::Cloud(CloudStep::SendNewFile { item, parent, name, .. })) = step_of(&plan(&mut shared.store, &facts()), file) else { panic!("{:?}", plan(&mut shared.store, &facts()).plan) };
    assert_eq!(parent, other_reference("B"));
    let made = ConfirmedItem { web_link_extension: None, item: other_reference("N"), parent: other_reference("B"), name: name.clone(), content: Some(listed_content("h-N")), item_tag: "e-N".into() };
    assert_eq!(shared.store.item_store().commit_send_new_file(&item, &parent, &name, &made, None).unwrap(), StepCommitOutcome::Written);
    let Some(SyncStep::Folder(FolderStep::MoveItem { item, .. })) = step_of(&plan(&mut shared.store, &facts()), file) else { panic!("{:?}", plan(&mut shared.store, &facts()).plan) };
    assert_eq!(shared.store.item_store().commit_move_item(&item, true, None).unwrap(), StepCommitOutcome::Written);
    let row = shared.row(file);
    let in_inner = Some(place(inner, "new.txt"));
    assert_eq!((row.local.and_then(|local| local.place), row.synced_place), (in_inner.clone(), in_inner));
    assert_rules_hold(&mut shared.store);
}
