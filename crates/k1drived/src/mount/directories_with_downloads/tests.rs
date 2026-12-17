use std::sync::Arc;

use k1drive_tree::{ItemPlace, LocalItemId};

use super::*;

fn place(parent: i64, name: &str) -> Option<ItemPlace> {
    Some(ItemPlace { parent_local_item_id: LocalItemId::new(parent), name: name.into() })
}

/// A file in `b`, in `a`, in the root.
fn directories_above() -> Vec<DirectoryAbove> {
    vec![(LocalItemId::new(3), place(2, "b")), (LocalItemId::new(2), place(1, "a")), (LocalItemId::ROOT, None)]
}

fn announced_items(bridge: &ItemInotifyBridge) -> Vec<Vec<LocalItemId>> {
    bridge.list_queued().iter().map(|change| change.iter().map(ItemAnnouncement::item).collect()).collect()
}

#[test]
fn a_directory_has_a_download_below_while_one_of_its_downloads_is_held() {
    let directories = Arc::new(DirectoriesWithDownloads::new(Arc::new(ItemInotifyBridge::new("/nowhere".into()))));
    let first = directories.begin(directories_above());
    let second = directories.begin(vec![(LocalItemId::new(2), place(1, "a")), (LocalItemId::ROOT, None)]);
    assert!([3, 2, 1].iter().all(|id| directories.is_downloading_below(LocalItemId::new(*id))));
    assert!(!directories.is_downloading_below(LocalItemId::new(4)));

    drop(first);
    assert_eq!([3, 2, 1].map(|id| directories.is_downloading_below(LocalItemId::new(id))), [false, true, true], "the other download still runs below a and the root");
    drop(second);
    assert!(![3, 2, 1].iter().any(|id| directories.is_downloading_below(LocalItemId::new(*id))));
}

#[test]
fn only_the_directories_whose_count_turned_to_or_from_0_are_announced() {
    let bridge = Arc::new(ItemInotifyBridge::new("/nowhere".into()));
    let directories = Arc::new(DirectoriesWithDownloads::new(Arc::clone(&bridge)));
    let (b, a) = (LocalItemId::new(3), LocalItemId::new(2));

    let first = directories.begin(directories_above());
    assert_eq!(announced_items(&bridge), [vec![b], vec![a]], "each on its own; the root has no place to touch");
    let second = directories.begin(directories_above());
    drop(first);
    assert_eq!(announced_items(&bridge).len(), 2, "neither count turned");
    drop(second);
    assert_eq!(announced_items(&bridge), [vec![b], vec![a], vec![b], vec![a]]);
}
