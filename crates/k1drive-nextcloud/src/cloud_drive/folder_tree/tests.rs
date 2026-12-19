use k1drive_cloud::DriveId;

use super::*;
use crate::cloud_drive::item_state::to_item_state;
use crate::webdav::multistatus::{DavEntry, DavKind};

fn entry(id: &str, kind: DavKind) -> DavEntry {
    DavEntry { path: String::new(), id: id.into(), etag: "e".into(), mtime: 0, kind }
}

fn item(id: &str, parent: &str, is_folder: bool) -> ListedItem {
    let kind = if is_folder { DavKind::Folder { is_encrypted: false } } else { DavKind::File { size: 1, mime: None, sha1: None } };
    ListedItem { state: to_item_state(&entry(id, kind), &DriveId::new("d/me").unwrap(), Some(parent), &format!("n{id}")), etag: "e".into() }
}

/// The root 1 holds the folders 2 and 3; 2 holds the folder 4, which holds the file 5.
fn tree() -> FolderTree {
    let root = to_item_state(&entry("1", DavKind::Folder { is_encrypted: false }), &DriveId::new("d/me").unwrap(), None, "");
    let mut tree = FolderTree::new(root);
    assert_eq!(tree.take_listing("1", "e", &[item("2", "1", true), item("3", "1", true)]), ["2", "3"]);
    tree.take_listing("2", "e", &[item("4", "2", true)]);
    tree.take_listing("3", "e", &[]);
    tree.take_listing("4", "e", &[item("5", "4", false)]);
    tree
}

#[test]
fn an_item_missing_from_its_folder_is_gone_only_when_it_is_found_nowhere() {
    let mut tree = tree();
    assert_eq!(tree.path_of("5").as_deref(), Some("n2/n4/n5"));
    tree.take_listing("4", "e2", &[]);
    assert_eq!(tree.path_of("5"), None);
    assert!(tree.state("5").is_some());
    assert_eq!(tree.take_listing("3", "e2", &[item("5", "3", false)]), ["5"]);
    assert_eq!(tree.drop_detached(), Vec::<String>::new());
    assert_eq!(tree.path_of("5").as_deref(), Some("n3/n5"));
    tree.take_listing("3", "e3", &[]);
    assert_eq!(tree.drop_detached(), ["5"]);
    assert!(tree.state("5").is_none());
}

#[test]
fn a_folder_moved_keeps_what_is_in_it() {
    // Found in its new folder before it is missing from the old one, and after.
    for new_folder_first in [true, false] {
        let mut tree = tree();
        let mut listings = vec![("3", vec![item("4", "3", true)]), ("2", vec![])];
        if !new_folder_first {
            listings.reverse();
        }
        for (folder, items) in listings {
            tree.take_listing(folder, "e2", &items);
        }
        assert_eq!(tree.drop_detached(), Vec::<String>::new());
        assert_eq!(tree.path_of("5").as_deref(), Some("n3/n4/n5"));
        assert_eq!(tree.listed_at("4"), Some("e"));
    }
}

#[test]
fn a_folder_gone_takes_what_is_in_it_the_deepest_first() {
    let mut tree = tree();
    tree.take_listing("1", "e2", &[item("3", "1", true)]);
    assert_eq!(tree.drop_detached(), ["5", "4", "2"]);
    assert_eq!(tree.path_of("3").as_deref(), Some("n3"));
}

#[test]
fn a_folder_inside_itself_has_no_path() {
    let mut tree = tree();
    tree.take_listing("4", "e2", &[item("2", "4", true)]);
    assert_eq!(tree.path_of("2"), None);
    tree.list_again("2");
    assert_eq!(tree.listed_at("4"), None);
}

#[test]
fn an_item_noted_is_new_to_the_listing_that_has_it_and_missing_from_one_that_has_not() {
    for is_there in [true, false] {
        let mut tree = tree();
        let noted = item("6", "4", false);
        tree.note(&noted.state);
        // The folder is listed again, and so are those on the way to it.
        assert_eq!(["1", "2", "4"].map(|id| tree.listed_at(id)), [None; 3]);
        assert_eq!(tree.listed_at("3"), Some("e"));
        match is_there {
            true => assert_eq!(tree.take_listing("4", "e2", &[item("5", "4", false), noted]), ["6"]),
            false => assert_eq!(tree.take_listing("4", "e2", &[item("5", "4", false)]), Vec::<String>::new()),
        }
        assert_eq!(tree.drop_detached(), if is_there { vec![] } else { vec!["6"] });
    }
    // One that was listed stays where it was, and one of an unknown folder is left out.
    let mut tree = tree();
    tree.note(&item("5", "3", false).state);
    tree.note(&item("7", "unknown", false).state);
    assert_eq!(tree.path_of("5").as_deref(), Some("n2/n4/n5"));
    assert_eq!(tree.listed_at("4"), Some("e"));
    assert!(tree.state("7").is_none());
}
