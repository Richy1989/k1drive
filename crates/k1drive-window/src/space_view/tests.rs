use k1drive_dbus::rows::{SpaceBreakdown, SpaceEntry, SpaceUsage, SPACE_DIRECTORY, SPACE_FILE};
use k1drive_text::CloudService;
use zbus::zvariant::OwnedObjectPath;

use super::*;
use crate::quota_parts::QuotaReading;

const FOLDER: &str = "/home/me/OneDrive";

fn usage(cloud_bytes: u64, device_bytes: u64) -> SpaceUsage {
    SpaceUsage { cloud_bytes, device_bytes, cloud_files: 1, device_files: u64::from(device_bytes > 0) }
}

/// An account whose quota used is 2000, 300 of it in the recycle bin, and whose Space page read
/// `wanted`: Photos (900), notes.txt (100, downloaded).
fn record(wanted: &[&str]) -> AccountRecord {
    let mut record = AccountRecord::new(OwnedObjectPath::try_from("/io/github/kartas39/K1Drive/accounts/a1").unwrap());
    record.folder.path = FOLDER.to_owned();
    record.account.quota_used = 2000;
    record.account.quota_total = 10_000;
    record.account.quota_in_recycle_bin = 300;
    let entry = |name: &str, kind: &str, usage: SpaceUsage| SpaceEntry { parent: 0, name: name.to_owned(), kind: kind.to_owned(), items: 0, usage };
    let breakdown = SpaceBreakdown {
        usage: usage(1000, 100),
        entries: vec![entry("Photos", SPACE_DIRECTORY, usage(900, 0)), entry("notes.txt", SPACE_FILE, usage(100, 100))],
    };
    let quota = QuotaReading { used: 2000, in_recycle_bin: 300, in_other_services: 0 };
    record.space.wanted = wanted.iter().map(|name| (*name).to_owned()).collect();
    let path = path_below(FOLDER, &record.space.wanted);
    record.space.read(FOLDER);
    record.space.answered(&path, Ok(breakdown), FOLDER, quota, CloudService::OneDrive);
    record
}

#[test]
fn the_rows_of_the_folder_itself_have_the_parts_of_the_quota_with_nothing_on_this_device() {
    let record = record(&[]);
    let lists = lists(record.space.layout.as_ref().unwrap(), "OneDrive");
    let rows: Vec<(&str, &str, &str, bool)> =
        lists.rows.iter().map(|row| (row.name.as_str(), row.cloud.as_str(), row.device.as_str(), row.quota_part)).collect();
    assert_eq!(
        rows,
        [
            ("Photos", "900 bytes", "0 bytes", false),
            ("Versions and other", "700 bytes", "—", true),
            ("Recycle bin", "300 bytes", "—", true),
            ("notes.txt", "100 bytes", "100 bytes", false),
        ],
        "the largest in the cloud first"
    );
    assert_eq!(lists.crumbs.iter().map(|crumb| crumb.name.as_str()).collect::<Vec<_>>(), ["OneDrive"]);
    assert!(lists.sectors.iter().any(|sector| sector.opens && sector.line.starts_with("Photos  —  900 bytes in the cloud")));
}

#[test]
fn a_directory_below_has_its_path_above_the_chart_and_its_centre_goes_up() {
    let record = record(&["Photos"]);
    let lists = lists(record.space.layout.as_ref().unwrap(), "OneDrive");
    let crumbs: Vec<(&str, i32)> = lists.crumbs.iter().map(|crumb| (crumb.name.as_str(), crumb.depth)).collect();
    assert_eq!(crumbs, [("OneDrive", 0), ("Photos", 1)]);
    assert!(!lists.rows.iter().any(|row| row.quota_part), "the quota is the folder's alone");
    let data = data(&record);
    assert!(data.read && data.can_go_up);
    assert_eq!(data.centre_title, "Photos");
    assert_eq!(data.facts.path, "OneDrive / Photos");
}

#[test]
fn the_quota_bar_has_the_folder_s_files_the_recycle_bin_the_rest_and_what_is_free() {
    let data = data(&record(&[]));
    assert!(data.has_quota);
    assert_eq!(data.quota_text, "1.95 KiB of 9.77 KiB used");
    assert_eq!((data.files_text.as_str(), data.recycle_bin_text.as_str(), data.versions_text.as_str()), ("1000 bytes", "300 bytes", "700 bytes"));
    assert_eq!(data.other_services_text, "", "no other services");
    assert!((data.files_part + data.recycle_bin_part + data.versions_part - 0.2).abs() < 1e-6);
}

#[test]
fn a_reading_that_failed_is_said() {
    let mut record = record(&[]);
    record.space.read(FOLDER);
    record.space.answered(FOLDER, Err("Unknown method SpaceBreakdown".to_owned()), FOLDER, QuotaReading::default(), CloudService::OneDrive);
    assert_eq!(data(&record).failure, "Could not read the space: Unknown method SpaceBreakdown");
}

#[test]
fn counts_have_a_thin_space_between_thousands() {
    assert_eq!(count_text(31_204), "31\u{2009}204");
    assert_eq!(count_text(999), "999");
}

#[test]
fn the_quota_bar_of_an_empty_drive_says_what_is_free() {
    let mut record = record(&[]);
    record.space.folder_reading = Some(FolderReading { files: 0, quota: Default::default() });
    let empty = data(&record);
    assert!(empty.has_quota);
    assert_eq!((empty.quota_text.as_str(), empty.free_text.as_str()), ("0 bytes of 9.77 KiB used", "9.77 KiB"));
    record.account.quota_total = 0;
    assert!(!data(&record).has_quota, "neither the space nor what is used is known");
}
