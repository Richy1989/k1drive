use konedrive_tree::{DriveId, OneDriveItemId};

use super::*;
use crate::mount::item_attributes::tests::shown_item;

fn content(ctag: &str, size: u64) -> ContentVersion {
    ContentVersion::Hashed { size, mtime: 1_600_000_000, mtime_nsec: 0, hash: None, ctag: Some(ctag.into()) }
}

fn binding() -> OneDriveItemReference {
    OneDriveItemReference { drive_id: DriveId::new("d1").unwrap(), item_id: OneDriveItemId::new("A1") }
}

/// A file of OneDrive the folder shows with `content`, on disk or not.
fn file(content: ContentVersion, content_presence: ContentPresence) -> Item {
    Item { onedrive_item: Some(binding()), content_presence, ..shown_item(7, ItemKind::File, Some(content)) }
}

#[test]
fn a_file_with_no_binding_and_nothing_on_disk_cannot_be_read() {
    let nowhere = Item { onedrive_item: None, ..file(content("c1", 10), ContentPresence::NotOnDisk) };
    assert_eq!(decide_open_to_read(&nowhere), Err(Errno::EIO));
    assert_eq!(decide_not_on_disk_read_origin(&NodeRow::Shown(nowhere), &content("c1", 10)), NotOnDiskReadOrigin::Refused(Errno::EIO));
    // Nor a file of OneDrive whose row has no content.
    let without_content = Item { content_presence: ContentPresence::NotOnDisk, onedrive_item: Some(binding()), ..shown_item(7, ItemKind::File, None) };
    assert_eq!(decide_open_to_read(&without_content), Err(Errno::EIO));
}

/// The content landed, and then a writer opened the file. The row's
/// content is the writer's by now, and the content the reader opened is the one the row
/// keeps from before the write: it is on disk, in the backing file.
#[test]
fn a_reader_whose_content_landed_and_which_a_writer_opened_since_reads_the_backing_file() {
    let opened_as = content("c1", 10);
    let writers = ContentVersion::ChangedHere { size: 10, mtime: 1_600_000_000, mtime_nsec: 0, change_count: 1 };
    let written = NodeRow::Shown(Item { content_before_write: Some(opened_as.clone()), ..file(writers.clone(), ContentPresence::OnDisk) });
    assert_eq!(decide_not_on_disk_read_origin(&written, &opened_as), NotOnDiskReadOrigin::LandedSince);
    // A writer of another content than the one opened: stale, as before.
    let of_another = NodeRow::Shown(Item { content_before_write: Some(content("c2", 10)), ..file(writers.clone(), ContentPresence::OnDisk) });
    assert_eq!(decide_not_on_disk_read_origin(&of_another, &opened_as), NotOnDiskReadOrigin::Refused(Errno::ESTALE));
    // After a close that changed the file the row keeps nothing of the content opened.
    let closed = NodeRow::Shown(file(writers, ContentPresence::OnDisk));
    assert_eq!(decide_not_on_disk_read_origin(&closed, &opened_as), NotOnDiskReadOrigin::Refused(Errno::ESTALE));
}

#[test]
fn a_reader_whose_item_shows_another_content_by_now_is_stale() {
    let stale = NotOnDiskReadOrigin::Refused(Errno::ESTALE);
    // A step took OneDrive's new content: not on disk still, and another content.
    let taken = NodeRow::Shown(file(content("c2", 12), ContentPresence::NotOnDisk));
    assert_eq!(decide_not_on_disk_read_origin(&taken, &content("c1", 10)), stale);
    // Another content of the same size is another content.
    let same_size = NodeRow::Shown(file(content("c2", 10), ContentPresence::NotOnDisk));
    assert_eq!(decide_not_on_disk_read_origin(&same_size, &content("c1", 10)), stale);
    // And one that is on disk by now is not the one that was opened either: no byte of
    // one content at the size of another.
    let landed_other = NodeRow::Shown(file(content("c2", 12), ContentPresence::OnDisk));
    assert_eq!(decide_not_on_disk_read_origin(&landed_other, &content("c1", 10)), stale);
    let changed_here = NodeRow::Shown(file(ContentVersion::ChangedHere { size: 10, mtime: 1_600_000_000, mtime_nsec: 0, change_count: 1 }, ContentPresence::OnDisk));
    assert_eq!(decide_not_on_disk_read_origin(&changed_here, &content("c1", 10)), stale);
    // Between a listing and its step the row's local content is still the one opened,
    // whatever OneDrive has by then: the old content is read by its version.
    let listed = Item { onedrive: Some(konedrive_tree::ItemVersion { place: None, content: Some(content("c2", 12)) }), ..file(content("c1", 10), ContentPresence::NotOnDisk) };
    assert!(matches!(decide_not_on_disk_read_origin(&NodeRow::Shown(listed), &content("c1", 10)), NotOnDiskReadOrigin::OneDriveRange(_)));
}
