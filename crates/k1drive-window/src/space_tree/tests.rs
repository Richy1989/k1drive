use k1drive_dbus::rows::{SpaceBreakdown, SpaceEntry, SpaceUsage, SPACE_DIRECTORY, SPACE_FILE, SPACE_SMALLER_ITEMS};
use k1drive_text::CloudService;

use super::*;

fn cloud(bytes: u64) -> SpaceUsage {
    SpaceUsage { cloud_bytes: bytes, cloud_files: 1, ..SpaceUsage::default() }
}

fn entry(parent: u32, name: &str, kind: &str, usage: SpaceUsage) -> SpaceEntry {
    SpaceEntry { parent, name: name.to_owned(), kind: kind.to_owned(), items: 0, usage }
}

/// Photos (900: 2025 (800: a.jpg), b.jpg), notes.txt (100).
fn breakdown() -> SpaceBreakdown {
    SpaceBreakdown {
        usage: cloud(1000),
        entries: vec![
            entry(0, "Photos", SPACE_DIRECTORY, cloud(900)),
            entry(0, "notes.txt", SPACE_FILE, cloud(100)),
            entry(1, "2025", SPACE_DIRECTORY, cloud(800)),
            entry(1, "b.jpg", SPACE_FILE, cloud(100)),
            entry(3, "a.jpg", SPACE_FILE, cloud(800)),
        ],
    }
}

#[test]
fn each_entry_is_an_item_of_the_one_it_is_in_and_has_its_names_below_the_folder() {
    let tree = SpaceTree::of(vec!["Archive".to_owned()], "Archive".to_owned(), breakdown(), QuotaParts::default(), CloudService::OneDrive);
    let names: Vec<&str> = tree.items[SHOWN].children.iter().map(|&child| tree.items[child].name.as_str()).collect();
    assert_eq!(names, ["Photos", "notes.txt"]);
    let photo = tree.items.iter().position(|item| item.name == "a.jpg").unwrap();
    assert_eq!(tree.names_of(photo), ["Archive", "Photos", "2025", "a.jpg"]);
    assert_eq!(tree.names_of(SHOWN), ["Archive"]);
    assert_eq!(tree.find(&tree.names_of(photo), SpaceItemKind::File), Some(photo));
    assert_eq!(tree.find(&tree.names_of(photo), SpaceItemKind::Directory), None);
}

#[test]
fn a_shared_folder_and_everything_in_it_is_told_apart_also_when_the_directory_is_in_one() {
    let places = [vec!["Photos".to_owned()], vec!["Archive".to_owned(), "Trips".to_owned()]];
    let shared = |directory: &[&str]| {
        let directory: Vec<String> = directory.iter().map(|name| (*name).to_owned()).collect();
        let name = directory.last().cloned().unwrap_or_default();
        let mut tree = SpaceTree::of(directory, name, breakdown(), QuotaParts::default(), CloudService::OneDrive);
        tree.mark_shared_folders(&places);
        let names: Vec<String> = tree.items.iter().filter(|item| item.is_in_owners_storage).map(|item| item.name.clone()).collect();
        (tree.shared_folder_depth, names.join(" "))
    };
    assert_eq!(shared(&[]), (None, "Photos 2025 b.jpg a.jpg".to_owned()));
    assert_eq!(shared(&["Archive"]), (None, String::new()), "another Photos, the account's own");
    assert_eq!(shared(&["Archive", "Trips"]), (Some(2), "Trips Photos notes.txt 2025 b.jpg a.jpg".to_owned()));
    assert_eq!(shared(&["Photos", "2025"]), (Some(1), "2025 Photos notes.txt 2025 b.jpg a.jpg".to_owned()));
}

#[test]
fn smaller_items_keep_how_many_they_are() {
    let mut answer = breakdown();
    answer.entries.push(SpaceEntry { parent: 1, name: String::new(), kind: SPACE_SMALLER_ITEMS.to_owned(), items: 40, usage: cloud(5) });
    let tree = SpaceTree::of(Vec::new(), "OneDrive".to_owned(), answer, QuotaParts::default(), CloudService::OneDrive);
    let photos = tree.items[SHOWN].children[0];
    let smaller = *tree.items[photos].children.last().unwrap();
    assert_eq!(tree.items[smaller].kind, SpaceItemKind::SmallerItems { items: 40 });
}

#[test]
fn the_folder_itself_has_the_parts_of_the_quota_that_are_not_nothing_and_counts_them_in_the_cloud() {
    let parts = QuotaParts { recycle_bin: 30, other_services: 0, versions_and_other: 70 };
    let tree = SpaceTree::of(Vec::new(), "OneDrive".to_owned(), breakdown(), parts, CloudService::OneDrive);
    let added: Vec<(&str, SpaceItemKind)> =
        tree.items[SHOWN].children[2..].iter().map(|&child| (tree.items[child].name.as_str(), tree.items[child].kind)).collect();
    assert_eq!(added, [("Recycle bin", SpaceItemKind::RecycleBin), ("Versions and other", SpaceItemKind::VersionsAndOther)]);
    assert_eq!(tree.items[SHOWN].usage.cloud_bytes, 1100);
    assert_eq!(tree.items[SHOWN].usage.cloud_files, 1, "the parts are no files of the folder");

    let google = SpaceTree::of(Vec::new(), "Google Drive".to_owned(), breakdown(), parts, CloudService::GoogleDrive);
    assert!(google.items.iter().any(|item| item.name == "Trash"));

    let below = SpaceTree::of(vec!["Photos".to_owned()], "Photos".to_owned(), breakdown(), parts, CloudService::OneDrive);
    assert!(!below.items.iter().any(|item| item.kind.is_quota_part()), "only the folder itself has them");
}
