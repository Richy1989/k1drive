use std::ffi::OsString;

use super::BackingDirectoryContents;
use crate::folder::disk::{ASIDE_ENTRY_PREFIX, HOLDING};
use crate::mount::backing_directory::BackingDirectory;
use crate::mount::backing_directory_check::disk_finding::CopyWholeness;
use crate::mount::backing_directory_check::mark_change::EntryLinks;

/// Over the disk: the marks, the names a file has, and the names the daemon uses for itself.
#[test]
fn the_disk_is_read_with_each_entrys_marks_and_links_and_without_the_daemons_own_names() {
    use konedrive_fs::placeholder::{State, XATTR_CONTENT_TAG, XATTR_ITEM_ID, XATTR_STATE};
    let dir = tempfile::tempdir().unwrap();
    let at = |rel: &str| dir.path().join(rel);
    std::fs::create_dir(at("docs")).unwrap();
    std::fs::write(at("docs/copy.txt"), b"copy").unwrap();
    xattr::set(at("docs/copy.txt"), XATTR_ITEM_ID, b"A").unwrap();
    xattr::set(at("docs/copy.txt"), XATTR_STATE, State::Hydrated.as_str().as_bytes()).unwrap();
    xattr::set(at("docs/copy.txt"), XATTR_CONTENT_TAG, b"c-A").unwrap();
    std::fs::write(at("own.txt"), b"own").unwrap();
    std::fs::hard_link(at("own.txt"), at("docs/link.txt")).unwrap();
    std::fs::write(at("id-alone.txt"), b"x").unwrap();
    xattr::set(at("id-alone.txt"), XATTR_ITEM_ID, b"B").unwrap();
    // The daemon's own: an entry set aside, in the root; the holding directory, which a
    // folder is not opened with.
    std::fs::write(at(&format!("{ASIDE_ENTRY_PREFIX}7")), b"aside").unwrap();
    std::fs::write(at(&format!("docs/{ASIDE_ENTRY_PREFIX}7")), b"a file of the user's").unwrap();

    let backing_directory = BackingDirectory::open(dir.path()).unwrap();
    std::fs::create_dir(at(HOLDING)).unwrap();
    let contents = BackingDirectoryContents::read(&backing_directory);
    let names = |directory| contents.list_inside(directory).map(|index| contents.entry(index).name.clone()).collect::<Vec<_>>();
    assert_eq!(names(None), ["docs", "id-alone.txt", "own.txt"]);
    let docs = contents.find_inside(None, "docs".as_ref()).unwrap();
    assert_eq!(names(Some(docs)), [OsString::from(format!("{ASIDE_ENTRY_PREFIX}7")), "copy.txt".into(), "link.txt".into()], "a name set aside is the daemon's in the root alone");

    let entry = |directory, name: &str| contents.entry(contents.find_inside(directory, name.as_ref()).unwrap()).clone();
    let copy = entry(Some(docs), "copy.txt");
    assert_eq!((copy.cloud_id.as_deref(), copy.wholeness, copy.links, copy.file.size, copy.file.content_tag.as_deref()), (Some("A"), CopyWholeness::Whole, EntryLinks::One, 4, Some("c-A")));
    let id_alone = entry(None, "id-alone.txt");
    assert_eq!((id_alone.cloud_id.as_deref(), id_alone.wholeness), (Some("B"), CopyWholeness::NotWhole));
    assert_eq!((entry(None, "own.txt").links, entry(Some(docs), "link.txt").links), (EntryLinks::Several, EntryLinks::Several));
    assert_eq!((entry(None, "own.txt").cloud_id, entry(None, "docs").links), (None, EntryLinks::One));
}
