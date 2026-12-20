use super::*;
use crate::sync_plan::tests::{hashed, id, listed, moved_in_cloud, removed_here, synced_directory, synced_file, with_content_in_cloud};

fn removed_with_the_directory(number: i64) -> ItemVersions {
    ItemVersions::of(&removed_here(synced_file(number, id(2), &format!("f{number}"))))
}

use DirectoryRemovalOutcome::{IsOfFolderAlone, IsSent, WaitsFor, WaitsForListing};
use ItemBelowRemovedDirectory::{ContentChangedInCloud, InSharedFolder, IsHeldBack, LeftByUpload, NeverShownHere, RemovedHere, ShownAtShortcut, ShownHere};

/// A directory removed here with everything below it removed here too is one removal
/// (`docs/design/sync.md` §6.4): the positive condition. An empty directory is the same.
#[test]
fn a_removal_is_sent_when_all_cloud_has_below_the_directory_was_removed_here() {
    assert_eq!(decide_directory_removal(false, &[]), IsSent { removed_with_it: Vec::new() });
    let below = [RemovedHere(removed_with_the_directory(3)), RemovedHere(removed_with_the_directory(5))];
    assert_eq!(decide_directory_removal(false, &below), IsSent { removed_with_it: vec![removed_with_the_directory(3), removed_with_the_directory(5)] });
}

/// What the folder never showed is not removed with a directory. One such
/// item anywhere below makes the removal one of the folder alone.
#[test]
fn a_removal_is_of_the_folder_alone_when_cloud_has_below_the_directory_what_the_folder_never_showed() {
    for below in [vec![NeverShownHere(id(4))], vec![RemovedHere(removed_with_the_directory(3)), NeverShownHere(id(4)), RemovedHere(removed_with_the_directory(5))]] {
        assert_eq!(decide_directory_removal(false, &below), IsOfFolderAlone);
    }
}

/// A file that was removed here and whose content the cloud changed
/// since comes back by itself, and so it is not removed with a directory either. One such
/// file anywhere below makes the removal one of the folder alone, as what was never shown
/// does.
#[test]
fn a_removal_is_of_the_folder_alone_when_cloud_changed_the_content_of_a_file_that_was_removed_here_below_the_directory() {
    for below in [vec![ContentChangedInCloud(id(4))], vec![RemovedHere(removed_with_the_directory(3)), ContentChangedInCloud(id(4)), RemovedHere(removed_with_the_directory(5))]] {
        assert_eq!(decide_directory_removal(false, &below), IsOfFolderAlone);
    }
    assert_eq!(decide_directory_removal(false, &[ContentChangedInCloud(id(3)), ShownHere(id(4))]), WaitsFor(id(4)), "what holds comes first");
    assert_eq!(decide_directory_removal(true, &[ContentChangedInCloud(id(3))]), WaitsForListing);
}

/// A directory's removal waits for every unsent change of what the cloud has below it, so
/// that an item moved out of it is not removed with it; and one step per item, also when
/// the item would go with another's removal. What holds comes
/// before what makes the removal one of the folder alone.
#[test]
fn a_removal_waits_for_the_first_item_the_folder_shows_or_that_is_held_back() {
    assert_eq!(decide_directory_removal(false, &[RemovedHere(removed_with_the_directory(3)), ShownHere(id(4)), ShownHere(id(5))]), WaitsFor(id(4)));
    assert_eq!(decide_directory_removal(false, &[NeverShownHere(id(3)), IsHeldBack(id(4))]), WaitsFor(id(4)));
    assert_eq!(decide_directory_removal(false, &[IsHeldBack(id(3)), ShownHere(id(4))]), WaitsFor(id(3)));
}

/// While a listing is under way nothing is decided, whatever is below.
#[test]
fn a_removal_waits_for_a_listing_under_way_whatever_is_below_the_directory() {
    for below in [vec![], vec![RemovedHere(removed_with_the_directory(3))], vec![NeverShownHere(id(3))], vec![ShownHere(id(3))], vec![IsHeldBack(id(3))]] {
        assert_eq!(decide_directory_removal(true, &below), WaitsForListing);
    }
}

/// What a row the cloud has below a removed directory is, a case each, the first that
/// holds: shown, held back, a file removed here whose content the cloud changed, removed
/// here (something is agreed on of it), never shown.
#[test]
fn an_item_below_a_removed_directory_is_told_by_its_row_and_by_whether_it_is_held_back() {
    let (shown, removed, never_shown) = (synced_file(3, id(2), "a"), removed_here(synced_file(3, id(2), "a")), listed(3, ItemKind::File, id(2), "a"));
    let content_alone = Item { synced_place: None, ..removed.clone() };
    let changed = with_content_in_cloud(removed.clone(), hashed("theirs"));
    let retimed = with_content_in_cloud(removed.clone(), crate::model::ContentVersion::Hashed { size: 3, mtime: 900, mtime_nsec: 0, hash: Some("h3".into()), content_tag: Some("c-h3".into()) });
    let moved_into_it = moved_in_cloud(removed_here(synced_file(3, id(1), "a")), id(2), "a");
    let removed_directory = removed_here(synced_directory(3, id(2), "e"));
    for (what, row, is_held_back, is) in [
        ("removed here, its content changed in OneDrive", &changed, false, ContentChangedInCloud(id(3))),
        ("removed here, its content changed in OneDrive, and held back", &changed, true, IsHeldBack(id(3))),
        ("shown, its content changed in OneDrive", &with_content_in_cloud(shown.clone(), hashed("theirs")), false, ShownHere(id(3))),
        ("removed here, the time of its content changed in OneDrive", &retimed, false, RemovedHere(ItemVersions::of(&retimed))),
        ("removed here elsewhere, moved into the directory in OneDrive", &moved_into_it, false, RemovedHere(ItemVersions::of(&moved_into_it))),
        ("a directory removed here", &removed_directory, false, RemovedHere(ItemVersions::of(&removed_directory))),
        ("shown", &shown, false, ShownHere(id(3))),
        ("shown, and held back", &shown, true, ShownHere(id(3))),
        ("removed here", &removed, false, RemovedHere(ItemVersions::of(&removed))),
        ("removed here, and held back", &removed, true, IsHeldBack(id(3))),
        ("a content agreed on alone", &content_alone, false, RemovedHere(ItemVersions::of(&content_alone))),
        ("never shown", &never_shown, false, NeverShownHere(id(3))),
        ("never shown, and held back", &never_shown, true, IsHeldBack(id(3))),
    ] {
        assert_eq!(ItemBelowRemovedDirectory::of(row, BelowRemovedDirectoryFacts { is_held_back, ..Default::default() }), is, "{what}");
    }
}

/// What an upload of this folder left below the directory is the folder's own: it goes with
/// the directory, keeps no removal from being sent, and is not among what was removed here
/// with it. What holds, and what the folder never showed, decide as without it.
#[test]
fn a_removal_is_sent_with_what_an_upload_left_below_the_directory() {
    assert_eq!(decide_directory_removal(false, &[LeftByUpload(id(4))]), IsSent { removed_with_it: Vec::new() });
    assert_eq!(decide_directory_removal(false, &[RemovedHere(removed_with_the_directory(3)), LeftByUpload(id(4))]), IsSent { removed_with_it: vec![removed_with_the_directory(3)] });
    assert_eq!(decide_directory_removal(false, &[LeftByUpload(id(4)), NeverShownHere(id(5))]), IsOfFolderAlone);
    assert_eq!(decide_directory_removal(false, &[LeftByUpload(id(4)), ShownHere(id(5))]), WaitsFor(id(5)));
    assert_eq!(decide_directory_removal(true, &[LeftByUpload(id(4))]), WaitsForListing);
}

/// What the caller says of a row below a removed directory beside whether it is held back:
/// that an upload left it, which is asked of a row the folder never showed and of no
/// other; and that the content the cloud has of it is the folder's own upload, which makes
/// a file removed here one that is removed with the directory.
#[test]
fn an_item_below_a_removed_directory_is_told_by_what_an_upload_left() {
    let (shown, removed, never_shown) = (synced_file(3, id(2), "a"), removed_here(synced_file(3, id(2), "a")), listed(3, ItemKind::File, id(2), "a"));
    let changed = with_content_in_cloud(removed.clone(), hashed("left"));
    // (what, the row, held back, left by an upload, its content the own upload, what it is)
    for (what, row, is_held_back, is_left_by_upload, is_content_own_upload, is) in [
        ("never shown, left by an upload", &never_shown, false, true, false, LeftByUpload(id(3))),
        ("never shown, left by an upload, and held back", &never_shown, true, true, false, IsHeldBack(id(3))),
        ("removed here: an upload left no item the folder had", &removed, false, true, false, RemovedHere(ItemVersions::of(&removed))),
        ("shown", &shown, false, true, true, ShownHere(id(3))),
        ("removed here, its content in OneDrive the own upload", &changed, false, false, true, RemovedHere(ItemVersions::of(&changed))),
        ("removed here, its content changed by OneDrive", &changed, false, false, false, ContentChangedInCloud(id(3))),
        ("removed here, its content the own upload, and held back", &changed, true, false, true, IsHeldBack(id(3))),
        ("never shown: the own upload is of a file the folder had", &never_shown, false, false, true, NeverShownHere(id(3))),
    ] {
        let facts = BelowRemovedDirectoryFacts { is_held_back, is_left_by_upload, is_content_own_upload, is_in_shared_folder: false };
        assert_eq!(ItemBelowRemovedDirectory::of(row, facts), is, "{what}");
    }
}

/// What is in a shared folder whose shortcut is below the directory: the owner's, of which the
/// removal takes nothing. What is never shown of it, or changed by the owner, keeps no removal
/// from being sent; what the folder shows or holds back does, as everywhere.
#[test]
fn what_is_in_a_shared_folder_below_the_directory_is_not_taken_and_keeps_nothing_back() {
    let (shown, removed, never_shown) = (synced_file(3, id(2), "a"), removed_here(synced_file(3, id(2), "a")), listed(3, ItemKind::File, id(2), "a"));
    let changed = with_content_in_cloud(removed.clone(), hashed("theirs"));
    for (what, row, is_held_back, is) in [
        ("never shown", &never_shown, false, InSharedFolder(id(3))),
        ("never shown, and held back", &never_shown, true, IsHeldBack(id(3))),
        ("removed here, its content changed by the owner", &changed, false, RemovedHere(ItemVersions::of(&changed))),
        ("shown", &shown, false, ShownHere(id(3))),
    ] {
        assert_eq!(ItemBelowRemovedDirectory::of(row, BelowRemovedDirectoryFacts { is_held_back, is_in_shared_folder: true, ..Default::default() }), is, "{what}");
    }
    assert_eq!(decide_directory_removal(false, &[RemovedHere(removed_with_the_directory(3)), InSharedFolder(id(4))]), IsSent { removed_with_it: vec![removed_with_the_directory(3)] });
    assert_eq!(decide_directory_removal(false, &[InSharedFolder(id(4)), NeverShownHere(id(5))]), IsOfFolderAlone);
}

/// A folder below the directory that is shown at a shortcut of its own is the owner's still: the
/// removal is of the folder alone, also where the folder showed it below the directory before. But
/// what is in a shared folder whose own shortcut is below the directory is not taken at all.
#[test]
fn a_removal_is_of_the_folder_alone_when_a_folder_below_the_directory_is_shown_at_its_own_shortcut() {
    let at_shortcut = |row: Item| Item { placement: crate::model::Placement::Skipped(crate::model::SkipReason::ShownAtShortcut), ..row };
    let (shown, removed, never_shown) = (at_shortcut(synced_directory(3, id(2), "b")), at_shortcut(removed_here(synced_directory(3, id(2), "b"))), at_shortcut(listed(3, ItemKind::Directory, id(2), "b")));
    for (what, row, is_held_back, is_in_shared_folder, is) in [
        ("never shown here", &never_shown, false, false, ShownAtShortcut(id(3))),
        ("shown here before and removed", &removed, false, false, ShownAtShortcut(id(3))),
        ("held back", &removed, true, false, IsHeldBack(id(3))),
        ("shown here still", &shown, false, false, ShownHere(id(3))),
        ("in a shared folder below the directory", &never_shown, false, true, InSharedFolder(id(3))),
    ] {
        assert_eq!(ItemBelowRemovedDirectory::of(row, BelowRemovedDirectoryFacts { is_held_back, is_in_shared_folder, ..Default::default() }), is, "{what}");
    }
    assert_eq!(decide_directory_removal(false, &[RemovedHere(removed_with_the_directory(4)), ShownAtShortcut(id(3))]), IsOfFolderAlone);
    assert_eq!(decide_directory_removal(false, &[ShownAtShortcut(id(3)), ShownHere(id(4))]), WaitsFor(id(4)));
}

/// Of what is below a removed directory, what is inside its files is left out at any depth but
/// for what the folder showed, and every other row is kept, in their order.
#[test]
fn what_is_inside_a_file_is_left_out_but_for_what_the_folder_showed() {
    let vault = Item { placement: crate::model::Placement::Skipped(crate::model::SkipReason::PersonalVault), ..listed(8, ItemKind::Directory, id(2), "Vault") };
    let rows = [
        listed(6, ItemKind::File, id(5), "Inside.one"),
        removed_here(synced_file(3, id(2), "Notes.onenote.html")),
        listed(5, ItemKind::Directory, id(3), "Group"),
        listed(4, ItemKind::File, id(3), "Untitled Section.one"),
        vault,
        listed(9, ItemKind::File, id(8), "inside"),
        moved_in_cloud(synced_file(10, id(2), "a.txt"), id(5), "a.txt"),
        moved_in_cloud(removed_here(synced_file(11, id(2), "b.txt")), id(3), "b.txt"),
    ];
    let kept: Vec<LocalItemId> = leave_out_inside_of_files(&rows).into_iter().map(|row| row.local_item_id).collect();
    assert_eq!(kept, [id(3), id(8), id(9), id(10), id(11)], "what another reason keeps out, and what was shown before the cloud moved it there, are asked of as before");
    assert_eq!(leave_out_inside_of_files::<Item>(&[]).len(), 0);
}
