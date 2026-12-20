use std::time::{Duration, UNIX_EPOCH};

use k1drive_tree::{ContentPresence, ContentVersion, ItemPlace, ItemVersion, Placement};

use super::*;

const MOUNT_STARTED_AT: i64 = 1_700_000_000;

fn content(size: u64, mtime: i64, mtime_nsec: u32) -> ContentVersion {
    ContentVersion::Hashed { size, mtime, mtime_nsec, hash: None, content_tag: Some("c1".into()) }
}

/// A row the folder shows as `kind`, with `content`.
pub(in crate::mount) fn shown_item(number: i64, kind: ItemKind, content: Option<ContentVersion>) -> Item {
    Item {
        local_item_id: LocalItemId::new(number),
        cloud_item: None,
        kind,
        local: Some(ItemVersion { place: Some(ItemPlace { parent_local_item_id: LocalItemId::ROOT, name: format!("item-{number}").into() }), content }),
        cloud: None,
        cloud_item_tag: None,
        cloud_mime: None,
        synced_place: None,
        synced_content: None,
        content_presence: ContentPresence::OnDisk,
        content_before_write: None,
        placement: Placement::Placed,
        is_name_ignored: false,
        confirmed_at_count: 0,
        unsent_since: None,
        is_executable: false,
        duplicate_number: None,
        cloud_web_link_extension: None,
        cloud_file_system: k1drive_tree::CloudFileSystemId::OWN,
    }
}

fn facts(size_and_times: SizeAndTimes, blocks: u64, directory_mtime: Option<(i64, u32)>) -> BackingFileFacts {
    BackingFileFacts { size_and_times, blocks, directory_mtime }
}

#[test]
fn a_read_only_folder_shows_no_write_bit() {
    let no_facts = facts(SizeAndTimes::OfLocalContent, 0, None);
    let perm = |kind, access_mode| to_item_attributes(&shown_item(7, kind, None), access_mode, &no_facts, MOUNT_STARTED_AT).unwrap().perm;
    assert_eq!((perm(ItemKind::File, AccessMode::ReadOnly), perm(ItemKind::Directory, AccessMode::ReadOnly)), (0o444, 0o555));
    assert_eq!((perm(ItemKind::File, AccessMode::ReadWrite), perm(ItemKind::Directory, AccessMode::ReadWrite)), (0o644, 0o755));
}

#[test]
fn a_web_link_shows_no_write_bit_in_a_folder_that_writes() {
    let no_facts = facts(SizeAndTimes::OfLocalContent, 0, None);
    let web_link = Item { cloud_web_link_extension: Some(".gdoc.html".into()), ..shown_item(7, ItemKind::File, None) };
    for access_mode in [AccessMode::ReadWrite, AccessMode::ReadOnly] {
        assert_eq!(to_item_attributes(&web_link, access_mode, &no_facts, MOUNT_STARTED_AT).unwrap().perm, 0o444, "{access_mode:?}");
    }
}

#[test]
fn a_file_with_its_executable_bit_is_shown_executable_and_a_directory_as_ever() {
    let no_facts = facts(SizeAndTimes::OfLocalContent, 0, None);
    let perm = |kind, access_mode| to_item_attributes(&Item { is_executable: true, ..shown_item(7, kind, None) }, access_mode, &no_facts, MOUNT_STARTED_AT).unwrap().perm;
    assert_eq!((perm(ItemKind::File, AccessMode::ReadWrite), perm(ItemKind::File, AccessMode::ReadOnly)), (0o755, 0o555));
    assert_eq!((perm(ItemKind::Directory, AccessMode::ReadWrite), perm(ItemKind::Directory, AccessMode::ReadOnly)), (0o755, 0o555));
}

#[test]
fn the_owners_executable_bit_is_all_of_a_mode_that_is_kept() {
    for (mode, is_executable) in [(0o755, true), (0o700, true), (0o100, true), (0o100755, true), (0o644, false), (0o600, false), (0o011, false), (0, false)] {
        assert_eq!(has_executable_bit(mode), is_executable, "{mode:o}");
    }
}

#[test]
fn a_time_before_1970_is_shown_as_it_is() {
    let file = shown_item(7, ItemKind::File, Some(content(1, -10, 250_000_000)));
    let attributes = to_item_attributes(&file, AccessMode::ReadWrite, &facts(SizeAndTimes::OfLocalContent, 0, None), MOUNT_STARTED_AT).unwrap();
    assert_eq!(attributes.mtime, UNIX_EPOCH - Duration::from_millis(9750));
}
