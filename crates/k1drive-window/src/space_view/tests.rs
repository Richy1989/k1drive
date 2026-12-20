use k1drive_dbus::rows::{SharedFolder, SpaceBreakdown, SpaceEntry, SpaceUsage, SPACE_DIRECTORY, SPACE_FILE};
use k1drive_text::CloudService;
use zbus::zvariant::OwnedObjectPath;

use super::*;
use crate::account_connection::AccountCall;
use crate::quota_parts::QuotaReading;
use crate::space_page::SpaceAction;

const FOLDER: &str = "/home/me/OneDrive";

fn usage(cloud_bytes: u64, device_bytes: u64) -> SpaceUsage {
    SpaceUsage { cloud_bytes, device_bytes, cloud_files: 1, device_files: u64::from(device_bytes > 0) }
}

fn read_number(call: AccountCall) -> u64 {
    match call {
        AccountCall::SpaceBreakdown { read, .. } => read,
        _ => panic!("{call:?} is no reading"),
    }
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
    let quota = QuotaReading { used: 2000, total: 10_000, in_recycle_bin: 300, in_other_services: 0 };
    record.space.wanted = wanted.iter().map(|name| (*name).to_owned()).collect();
    let read = read_number(record.space.read(FOLDER));
    record.space.answered(read, Ok(breakdown), FOLDER, &record.folder.shared_folders, quota, CloudService::OneDrive);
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
fn a_deep_path_leaves_out_its_middle() {
    let names: Vec<String> = ["Archive", "Photos", "2024", "Trip", "Day1"].map(String::from).to_vec();
    let crumbs = |names: &[String]| -> Vec<(String, i32)> { crumbs_of(names, "OneDrive").into_iter().map(|crumb| (crumb.name.to_string(), crumb.depth)).collect() };
    let shown = |of: &[(&str, i32)]| -> Vec<(String, i32)> { of.iter().map(|(name, depth)| (name.to_string(), *depth)).collect() };
    assert_eq!(crumbs(&names[..4]), shown(&[("OneDrive", 0), ("Archive", 1), ("Photos", 2), ("2024", 3), ("Trip", 4)]), "as many as there is room for");
    assert_eq!(crumbs(&names), shown(&[("OneDrive", 0), ("…", -1), ("2024", 3), ("Trip", 4), ("Day1", 5)]), "each opens its own directory");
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
    let read = read_number(record.space.read(FOLDER));
    record.space.answered(read, Err("Unknown method SpaceBreakdown".to_owned()), FOLDER, &record.folder.shared_folders, QuotaReading::default(), CloudService::OneDrive);
    assert_eq!(data(&record).failure, "Could not read the space: Unknown method SpaceBreakdown");
}

/// A folder shared with the account is in its owner's storage: no figure in the cloud is said of
/// it or of what is in it, and the rings by the size in the cloud say why they have nothing of it.
#[test]
fn a_shared_folder_has_figures_on_this_device_alone_and_the_rings_by_the_cloud_say_where_it_is() {
    let mut record = record(&[]);
    assert_eq!(data(&record).shared_folders_note, "", "nothing is shared with the account");
    record.folder.shared_folders = vec![SharedFolder { path: format!("{FOLDER}/Trips"), owner: String::new(), access: "write".into(), state: "syncing".into() }];
    let trips = SpaceUsage { device_bytes: 300, device_files: 2, ..SpaceUsage::default() };
    let entry = |name: &str, usage: SpaceUsage| SpaceEntry { parent: 0, name: name.to_owned(), kind: SPACE_DIRECTORY.to_owned(), items: 0, usage };
    let breakdown = SpaceBreakdown { usage: usage(900, 300), entries: vec![entry("Photos", usage(900, 0)), entry("Trips", trips)] };
    let read = read_number(record.space.read(FOLDER));
    let quota = record.account.quota_reading();
    record.space.answered(read, Ok(breakdown), FOLDER, &record.folder.shared_folders, quota, CloudService::OneDrive);

    let by_cloud = lists(record.space.layout.as_ref().unwrap(), "OneDrive");
    assert!(by_cloud.sectors.iter().all(|sector| !sector.line.starts_with("Trips")), "{:?}", by_cloud.sectors);
    let row = by_cloud.rows.iter().find(|row| row.name == "Trips").unwrap();
    assert_eq!((row.cloud.as_str(), row.cloud_files.as_str(), row.device.as_str(), row.device_files.as_str()), ("—", "—", "300 bytes", "2"));
    assert_eq!(row.share, 0.0, "no share of what the directory takes in the cloud");
    assert_eq!(data(&record).shared_folders_note, SHARED_FOLDERS_NOTE);

    record.space.act(SpaceAction::ShowBasis(SizeBasis::Device), FOLDER);
    assert_eq!(data(&record).shared_folders_note, "");
    let layout = record.space.layout.clone().unwrap();
    let by_device = lists(&layout, "OneDrive");
    assert!(by_device.sectors.iter().any(|sector| sector.line == "Trips  —  300 bytes on this device · 2 files"), "{:?}", by_device.sectors);
    record.space.picked = layout.tree.items.iter().position(|item| item.name == "Trips");
    let facts = data(&record).facts;
    assert_eq!((facts.cloud.as_str(), facts.cloud_files.as_str(), facts.device.as_str(), facts.device_files.as_str()), ("—", "—", "300 bytes", "2"));
    assert_eq!((facts.kind.as_str(), facts.line.as_str()), ("Folder in its owner's storage", "300 bytes on this device · files: 2 here"));
    assert!(facts.can_open && facts.can_free_up);
    record.space.act(SpaceAction::ShowDisplay(SpaceDisplay::Table), FOLDER);
    assert_eq!(data(&record).shared_folders_note, "", "the table has the folder");
}

#[test]
fn counts_have_a_thin_space_between_thousands() {
    assert_eq!(count_text(31_204), "31\u{2009}204");
    assert_eq!(count_text(999), "999");
}

#[test]
fn the_quota_bar_of_an_empty_drive_says_what_is_free() {
    let mut record = record(&[]);
    record.space.folder_reading = Some(FolderReading { files: 0, quota: QuotaReading { total: 10_000, ..Default::default() } });
    let empty = data(&record);
    assert!(empty.has_quota);
    assert_eq!((empty.quota_text.as_str(), empty.free_text.as_str()), ("0 bytes of 9.77 KiB used", "9.77 KiB"));
    record.space.folder_reading = Some(FolderReading { files: 0, quota: QuotaReading::default() });
    assert!(!data(&record).has_quota, "neither the space nor what is used is known");
}

/// The quota told while a folder below is shown does not mix with the last reading of the whole.
#[test]
fn the_quota_bar_keeps_one_reading() {
    let mut record = record(&[]);
    record.account.quota_used = 8000;
    record.account.quota_total = 20_000;
    assert_eq!(data(&record).quota_text, "1.95 KiB of 9.77 KiB used");
}

#[test]
fn freeing_up_the_whole_folder_waits_for_the_one_under_way() {
    let mut record = record(&[]);
    let facts = data(&record).facts;
    assert!(facts.whole_folder && facts.can_free_up);
    record.freeing_up = true;
    assert!(!data(&record).facts.can_free_up);
}

#[test]
fn a_directory_whose_name_is_not_known_exactly_does_not_look_as_if_it_opened() {
    let directory = |name: &str| SpaceEntry { parent: 0, name: name.to_owned(), kind: SPACE_DIRECTORY.to_owned(), items: 0, usage: usage(10, 10) };
    let entries = vec![directory("Caf\u{FFFD}"), directory("Photos")];
    let tree = SpaceTree::of(Vec::new(), "OneDrive".into(), SpaceBreakdown { usage: usage(20, 20), entries }, Default::default(), CloudService::OneDrive);
    for (directory, opens_it) in [(1, false), (2, true)] {
        assert_eq!(opens(&tree, SectorItem::Item(directory)), opens_it);
        assert_eq!(opens(&tree, SectorItem::SmallerItems { directory, items: 1, bytes: 10 }), opens_it);
    }
}
