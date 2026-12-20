use k1drive_dbus::rows::{Freed, SharedFolder, SpaceBreakdown, SpaceEntry, SpaceUsage, SPACE_DIRECTORY, SPACE_FILE};
use k1drive_text::CloudService;

use super::*;
use crate::quota_parts::QuotaReading;

const FOLDER: &str = "/home/me/OneDrive";

fn usage(cloud_bytes: u64, device_bytes: u64) -> SpaceUsage {
    SpaceUsage { cloud_bytes, device_bytes, cloud_files: 1, device_files: u64::from(device_bytes > 0) }
}

/// Photos (900, of it 2025/a.jpg 800 and b.jpg 100), notes.txt (100, downloaded).
fn breakdown() -> SpaceBreakdown {
    let entry = |parent: u32, name: &str, kind: &str, usage: SpaceUsage| SpaceEntry { parent, name: name.to_owned(), kind: kind.to_owned(), items: 0, usage };
    SpaceBreakdown {
        usage: usage(1000, 100),
        entries: vec![
            entry(0, "Photos", SPACE_DIRECTORY, usage(900, 0)),
            entry(0, "notes.txt", SPACE_FILE, usage(100, 100)),
            entry(1, "2025", SPACE_DIRECTORY, usage(800, 0)),
            entry(1, "b.jpg", SPACE_FILE, usage(100, 0)),
            entry(3, "a.jpg", SPACE_FILE, usage(800, 0)),
        ],
    }
}

fn quota() -> QuotaReading {
    QuotaReading { used: 1200, total: 5000, in_recycle_bin: 50, in_other_services: 0 }
}

/// Answers the last reading `page` asked.
fn answer(page: &mut SpacePage) {
    page.answered(page.reads, Ok(breakdown()), FOLDER, &[], quota(), CloudService::OneDrive);
}

/// The directory `call` reads.
fn directory_read(call: Option<AccountCall>) -> Option<String> {
    match call {
        Some(AccountCall::SpaceBreakdown { path, .. }) => Some(path),
        _ => None,
    }
}

/// The point of the chart in the middle of the first sector of `item`.
fn point_on(page: &SpacePage, item: usize) -> (i32, i32) {
    let layout = page.layout.as_ref().unwrap();
    let sector = layout.chart.sectors.iter().find(|sector| sector.item == SectorItem::Item(item)).unwrap();
    let middle = (sector.start + sector.end) / 2.0;
    let radius = ring_chart::CENTRE_RADIUS + 20.0 + sector.ring as f64 * (480.0 - ring_chart::CENTRE_RADIUS) / layout.chart.rings as f64;
    ((500.0 + radius * middle.sin()) as i32, (500.0 - radius * middle.cos()) as i32)
}

fn item_named(page: &SpacePage, name: &str) -> usize {
    page.layout.as_ref().unwrap().tree.items.iter().position(|item| item.name == name).unwrap()
}

#[test]
fn the_folder_itself_is_read_first_and_an_answer_older_than_the_last_reading_is_dropped() {
    let mut page = SpacePage::default();
    let Some(first) = directory_read(Some(page.read(FOLDER))) else { panic!("a reading") };
    assert_eq!(first, FOLDER);
    assert!(page.reading);
    page.read(FOLDER);
    page.answered(1, Ok(breakdown()), FOLDER, &[], quota(), CloudService::OneDrive);
    assert!(page.layout.is_none() && page.reading, "another was asked since");
    answer(&mut page);
    assert!(!page.reading);
    let tree = &page.layout.as_ref().unwrap().tree;
    assert_eq!(tree.items[SHOWN].name, "OneDrive");
    assert!(tree.items.iter().any(|item| item.kind == SpaceItemKind::RecycleBin), "the quota beside the files");
}

#[test]
fn a_directory_clicked_opens_and_the_centre_goes_up_but_not_above_the_folder() {
    let mut page = SpacePage::default();
    page.read(FOLDER);
    answer(&mut page);
    let (x, y) = point_on(&page, item_named(&page, "Photos"));
    let call = page.act(SpaceAction::ClickChart { x, y }, FOLDER);
    assert_eq!(directory_read(call).as_deref(), Some("/home/me/OneDrive/Photos"));
    assert_eq!(page.wanted, ["Photos"]);

    assert_eq!(directory_read(page.act(SpaceAction::ClickChart { x: 500, y: 500 }, FOLDER)).as_deref(), Some(FOLDER));
    assert!(page.wanted.is_empty());
    assert_eq!(page.act(SpaceAction::GoUp, FOLDER), None, "the folder is the top");
    assert_eq!(page.sector_at(500, 500), AT_CENTRE);
    assert_eq!(page.sector_at(0, 0), AT_NOTHING);
}

#[test]
fn a_file_clicked_is_picked_and_stays_picked_when_its_directory_is_read_again() {
    let mut page = SpacePage::default();
    page.read(FOLDER);
    answer(&mut page);
    let notes = item_named(&page, "notes.txt");
    let (x, y) = point_on(&page, notes);
    assert_eq!(page.act(SpaceAction::ClickChart { x, y }, FOLDER), None);
    assert_eq!(page.picked, Some(notes));
    assert_eq!(page.acted_on_path(FOLDER), Some(("/home/me/OneDrive/notes.txt".to_owned(), false)));

    let call = page.act(SpaceAction::FreeUp, FOLDER);
    assert_eq!(call, Some(AccountCall::FreeUp("/home/me/OneDrive/notes.txt".to_owned())));
    let read = page.freed_up("/home/me/OneDrive/notes.txt", Ok(Freed { files: 1, bytes: 100, pinned: 0 }), FOLDER);
    assert_eq!(directory_read(read).as_deref(), Some(FOLDER));
    assert_eq!(page.note, "notes.txt: freed 1 file (100 bytes).");
    answer(&mut page);
    assert_eq!(page.picked.map(|item| page.layout.as_ref().unwrap().tree.items[item].name.clone()), Some("notes.txt".to_owned()));
}

#[test]
fn a_part_of_the_quota_is_picked_but_has_no_path_to_open_or_free_up() {
    let mut page = SpacePage::default();
    page.read(FOLDER);
    answer(&mut page);
    let bin = item_named(&page, "Recycle bin");
    page.act(SpaceAction::Pick(bin), FOLDER);
    assert_eq!(page.picked, Some(bin));
    assert_eq!(page.acted_on_path(FOLDER), None);
    assert_eq!(page.act(SpaceAction::FreeUp, FOLDER), None);
    assert_eq!(page.act(SpaceAction::OpenItem(bin), FOLDER), None);
}

#[test]
fn another_basis_or_order_lays_the_tree_out_anew() {
    let mut page = SpacePage::default();
    page.read(FOLDER);
    answer(&mut page);
    let first = page.layout.as_ref().unwrap().generation;
    page.act(SpaceAction::ShowBasis(SizeBasis::Device), FOLDER);
    let layout = page.layout.as_ref().unwrap();
    assert!(layout.generation > first);
    assert_eq!(layout.chart.sectors.len(), 1, "only notes.txt is on this device");
    page.act(SpaceAction::SortBy(SortColumn::Name), FOLDER);
    assert_eq!(page.layout.as_ref().unwrap().order.column, SortColumn::Name);
    page.act(SpaceAction::ShowDisplay(SpaceDisplay::Table), FOLDER);
    assert_eq!(page.display, SpaceDisplay::Table);
}

#[test]
fn a_reading_that_failed_says_why_and_keeps_what_was_shown() {
    let mut page = SpacePage::default();
    page.read(FOLDER);
    answer(&mut page);
    page.read(FOLDER);
    page.answered(page.reads, Err("No such method".to_owned()), FOLDER, &[], quota(), CloudService::OneDrive);
    assert_eq!(page.failure, "No such method");
    assert!(page.layout.is_some());
}

#[test]
fn what_free_up_space_left_on_this_device_is_said() {
    assert_eq!(freed_text(Ok(Freed { files: 0, bytes: 0, pinned: 2 })), "nothing was freed up. 2 files stay: they are being downloaded, open for writing or not uploaded yet.");
    assert_eq!(freed_text(Err("no mount".to_owned())), "could not free up space: no mount");
}

#[test]
fn a_directory_that_could_not_be_read_leaves_the_one_shown_wanted() {
    let mut page = SpacePage::default();
    page.read(FOLDER);
    answer(&mut page);
    page.act(SpaceAction::OpenItem(item_named(&page, "Photos")), FOLDER);
    let first = page.reads;
    page.read(FOLDER);
    let timed_out = || Err("Timed out".to_owned());
    page.answered(first, timed_out(), FOLDER, &[], quota(), CloudService::OneDrive);
    assert_eq!(page.wanted, ["Photos"], "it was asked again since");
    page.answered(page.reads, timed_out(), FOLDER, &[], quota(), CloudService::OneDrive);
    assert!(page.wanted.is_empty(), "the folder itself is still shown");
    assert_eq!(page.act(SpaceAction::GoUp, FOLDER), None);
}

#[test]
fn another_folder_of_the_account_forgets_what_was_read_and_keeps_how_it_is_shown() {
    let mut page = SpacePage::default();
    page.act(SpaceAction::ShowDisplay(SpaceDisplay::Table), FOLDER);
    page.read(FOLDER);
    answer(&mut page);
    page.act(SpaceAction::Pick(item_named(&page, "notes.txt")), FOLDER);
    page.read(FOLDER);
    let late = page.reads;
    page.forget_folder();
    page.answered(late, Ok(breakdown()), FOLDER, &[], quota(), CloudService::OneDrive);
    assert_eq!(page.act(SpaceAction::FreeUp, "/home/me/Other"), None, "nothing picked in the folder before is freed in this one");
    assert!(page.layout.is_none() && page.folder_reading.is_none());
    assert_eq!(page.display, SpaceDisplay::Table);
    assert_eq!(page.freed_up("/home/me/OneDrive/notes.txt", Err("gone".to_owned()), "/home/me/Other"), None);
    assert_eq!(page.note, "");
}

#[test]
fn the_arrows_go_through_the_rows_in_the_table_s_order_and_stop_at_its_ends() {
    let mut page = SpacePage::default();
    page.act(SpaceAction::SortBy(SortColumn::Name), FOLDER);
    page.read(FOLDER);
    answer(&mut page);
    let names = |page: &SpacePage| page.picked.map(|item| page.layout.as_ref().unwrap().tree.items[item].name.clone()).unwrap_or_default();
    let mut seen = Vec::new();
    for _ in 0..5 {
        page.act(SpaceAction::PickNextRow, FOLDER);
        seen.push(names(&page));
    }
    assert_eq!(seen, ["notes.txt", "Photos", "Recycle bin", "Versions and other", "Versions and other"]);
    page.act(SpaceAction::PickPreviousRow, FOLDER);
    page.act(SpaceAction::PickPreviousRow, FOLDER);
    assert_eq!((names(&page), page.picked_row()), ("Photos".to_owned(), Some(1)));
    assert_eq!(directory_read(page.act(SpaceAction::OpenPicked, FOLDER)).as_deref(), Some("/home/me/OneDrive/Photos"));
}

#[test]
fn the_whole_folder_is_never_freed_up_as_an_item() {
    let mut page = SpacePage::default();
    page.read(FOLDER);
    answer(&mut page);
    assert!(page.acts_on_whole_folder());
    assert_eq!(page.act(SpaceAction::FreeUp, FOLDER), None, "it would take every pin off");
    page.act(SpaceAction::Pick(item_named(&page, "Photos")), FOLDER);
    assert!(!page.acts_on_whole_folder());
    assert_eq!(page.act(SpaceAction::FreeUp, FOLDER), Some(AccountCall::FreeUp("/home/me/OneDrive/Photos".to_owned())));
}

/// The folder was read before the account told its quota, and a directory of it was opened
/// meanwhile: the bar has the quota there too, and keeps it through a later one.
#[test]
fn a_quota_told_in_a_directory_below_is_the_folders() {
    let mut page = SpacePage::default();
    page.read(FOLDER);
    page.answered(1, Ok(breakdown()), FOLDER, &[], QuotaReading::default(), CloudService::OneDrive);
    let files = page.folder_reading.expect("the folder is read").files;
    page.open(vec!["Photos".into()], FOLDER);
    page.answered(2, Ok(breakdown()), FOLDER, &[], quota(), CloudService::OneDrive);
    assert_eq!(page.folder_reading, Some(FolderReading { files, quota: quota() }));
    page.read(FOLDER);
    page.answered(3, Ok(breakdown()), FOLDER, &[], QuotaReading { used: 1, ..quota() }, CloudService::OneDrive);
    assert_eq!(page.folder_reading, Some(FolderReading { files, quota: quota() }), "of one moment after that");
}

/// The number and the path of the menu `call` asks about.
fn menu_asked(call: Option<AccountCall>) -> Option<(u64, String)> {
    match call {
        Some(AccountCall::ItemMenu { number, path }) => Some((number, path)),
        _ => None,
    }
}

const OFFERS: MenuOffers = MenuOffers { always_keep: AlwaysKeep::Off, free_up: crate::item_menu::FreeUpOffer::Enabled };

fn page_read() -> SpacePage {
    let mut page = SpacePage::default();
    page.read(FOLDER);
    answer(&mut page);
    page
}

/// A right click picks the item and opens nothing; its menu keeps, lets go and frees that item.
#[test]
fn the_menu_of_a_sector_acts_on_its_item() {
    let mut page = page_read();
    let photos = item_named(&page, "Photos");
    let (x, y) = point_on(&page, photos);
    let path = format!("{FOLDER}/Photos");
    let ask = |page: &mut SpacePage, offers: MenuOffers| {
        let (number, asked) = menu_asked(page.act(SpaceAction::AskMenuAt { x, y }, FOLDER)).expect("the service is asked");
        assert_eq!((asked, page.picked, page.wanted.len()), (path.clone(), Some(photos), 0));
        assert_eq!(page.menu.as_ref().unwrap().offers, None, "nothing is shown before the answer");
        page.menu_answered(number, Ok(offers));
        assert_eq!(page.menu.as_ref().unwrap().offers, Some(offers));
    };
    ask(&mut page, OFFERS);
    assert_eq!(page.act(SpaceAction::Choose(ItemMenuEntry::AlwaysKeep), FOLDER), Some(AccountCall::SetAlwaysKeep { path: path.clone(), keep: true }));
    assert_eq!(page.menu, None);
    ask(&mut page, MenuOffers { always_keep: AlwaysKeep::On, ..OFFERS });
    assert_eq!(page.act(SpaceAction::Choose(ItemMenuEntry::AlwaysKeep), FOLDER), Some(AccountCall::SetAlwaysKeep { path: path.clone(), keep: false }));
    ask(&mut page, OFFERS);
    assert_eq!(page.act(SpaceAction::Choose(ItemMenuEntry::FreeUp), FOLDER), Some(AccountCall::FreeUp(path.clone())));
}

/// A page whose folder has the folder Trips shared with the account in Photos, downloaded.
fn page_with_a_shared_folder() -> (SpacePage, Vec<SharedFolder>) {
    let shared_folders = vec![SharedFolder { path: format!("{FOLDER}/Photos/Trips"), owner: "Ada".into(), access: "write".into(), state: "syncing".into() }];
    let mut page = SpacePage::default();
    page.read(FOLDER);
    let entry = |parent: u32, name: &str, usage: SpaceUsage| SpaceEntry { parent, name: name.to_owned(), kind: SPACE_DIRECTORY.to_owned(), items: 0, usage };
    let downloaded = SpaceUsage { device_bytes: 500, device_files: 3, ..SpaceUsage::default() };
    let breakdown = SpaceBreakdown { usage: usage(900, 500), entries: vec![entry(0, "Photos", usage(900, 500)), entry(1, "Trips", downloaded), entry(1, "2025", usage(900, 0))] };
    page.answered(page.reads, Ok(breakdown), FOLDER, &shared_folders, quota(), CloudService::OneDrive);
    (page, shared_folders)
}

/// The rings by the size on this device have the folder shared with the account, and its menu and
/// Free Up Space act on it; those by the size in the cloud have the account's own alone.
#[test]
fn a_shared_folder_is_in_the_rings_by_this_device_alone() {
    let (mut page, _) = page_with_a_shared_folder();
    let trips = item_named(&page, "Trips");
    let is_in_rings = |page: &SpacePage| page.layout.as_ref().unwrap().chart.sectors.iter().any(|sector| sector.item == SectorItem::Item(trips));
    assert!(!is_in_rings(&page));
    page.act(SpaceAction::ShowBasis(SizeBasis::Device), FOLDER);
    assert!(is_in_rings(&page));

    let path = format!("{FOLDER}/Photos/Trips");
    let (x, y) = point_on(&page, trips);
    let (number, asked) = menu_asked(page.act(SpaceAction::AskMenuAt { x, y }, FOLDER)).unwrap();
    assert_eq!(asked, path);
    page.menu_answered(number, Ok(OFFERS));
    assert_eq!(page.act(SpaceAction::Choose(ItemMenuEntry::AlwaysKeep), FOLDER), Some(AccountCall::SetAlwaysKeep { path: path.clone(), keep: true }));
    assert_eq!(page.act(SpaceAction::FreeUp, FOLDER), Some(AccountCall::FreeUp(path)));
    assert_eq!(page.act(SpaceAction::ShowBasis(SizeBasis::Cloud), FOLDER), None, "the directory shown is the account's own");
    assert_eq!(page.picked, None, "what the rings do not have is not picked");
}

/// The rings by the size in the cloud have nothing of a folder shared with the account: with it
/// open, or a directory in it, the directory it is in opens, however the rings come to be shown.
#[test]
fn the_rings_by_the_cloud_open_the_directory_a_shared_folder_is_in() {
    let parent = format!("{FOLDER}/Photos");
    for (first, then) in [
        (SpaceAction::ShowBasis(SizeBasis::Device), SpaceAction::ShowBasis(SizeBasis::Cloud)),
        (SpaceAction::ShowDisplay(SpaceDisplay::Table), SpaceAction::ShowDisplay(SpaceDisplay::Chart)),
    ] {
        let (mut page, shared_folders) = page_with_a_shared_folder();
        page.act(first, FOLDER);
        for name in ["Trips", "2025"] {
            assert!(page.act(SpaceAction::OpenItem(item_named(&page, name)), FOLDER).is_some());
            assert_eq!(page.answered(page.reads, Ok(breakdown()), FOLDER, &shared_folders, quota(), CloudService::OneDrive), None, "{first:?} shows it");
        }
        assert_eq!(page.wanted, ["Photos", "Trips", "Photos", "2025"]);
        assert_eq!(directory_read(page.act(then, FOLDER)), Some(parent.clone()), "{then:?}");

        // The answer of a shared folder that comes after the rings by the cloud were asked for.
        let (mut page, shared_folders) = page_with_a_shared_folder();
        page.act(first, FOLDER);
        page.act(SpaceAction::OpenItem(item_named(&page, "Trips")), FOLDER);
        assert_eq!(page.act(then, FOLDER), None, "the directory shown is the account's own");
        assert_eq!(directory_read(page.answered(page.reads, Ok(breakdown()), FOLDER, &shared_folders, quota(), CloudService::OneDrive)), Some(parent.clone()));
    }
}

/// The path above the rings was clicked, and the rings by the cloud asked for before its answer:
/// the directory clicked stays the one wanted.
#[test]
fn the_rings_by_the_cloud_wait_for_the_directory_asked_for() {
    let (mut page, shared_folders) = page_with_a_shared_folder();
    page.act(SpaceAction::ShowBasis(SizeBasis::Device), FOLDER);
    page.act(SpaceAction::OpenItem(item_named(&page, "Trips")), FOLDER);
    page.answered(page.reads, Ok(breakdown()), FOLDER, &shared_folders, quota(), CloudService::OneDrive);
    assert_eq!(directory_read(page.act(SpaceAction::OpenCrumb(0), FOLDER)).as_deref(), Some(FOLDER));
    assert_eq!(page.act(SpaceAction::ShowBasis(SizeBasis::Cloud), FOLDER), None);
    assert!(page.wanted.is_empty());
}

/// The page follows the folder while a menu is open: an item that goes meanwhile does not make
/// its menu that of the directory shown.
#[test]
fn the_menu_acts_on_the_item_it_was_asked_for_also_when_that_is_gone() {
    let mut page = page_read();
    let notes = item_named(&page, "notes.txt");
    let (number, _) = menu_asked(page.act(SpaceAction::AskMenu(notes), FOLDER)).unwrap();
    page.menu_answered(number, Ok(OFFERS));
    page.follow_changes(FOLDER).expect("read again");
    let mut without = breakdown();
    without.entries.remove(1);
    for entry in &mut without.entries {
        entry.parent = entry.parent.min(2);
    }
    page.answered(page.reads, Ok(without), FOLDER, &[], quota(), CloudService::OneDrive);
    assert_eq!(page.picked, None);
    assert_eq!(page.act(SpaceAction::Choose(ItemMenuEntry::FreeUp), FOLDER), Some(AccountCall::FreeUp(format!("{FOLDER}/notes.txt"))));
}

#[test]
fn an_answer_for_a_menu_no_longer_wanted_is_dropped() {
    let mut page = page_read();
    let (photos, notes) = (item_named(&page, "Photos"), item_named(&page, "notes.txt"));
    let (first, _) = menu_asked(page.act(SpaceAction::AskMenu(photos), FOLDER)).unwrap();
    let (second, _) = menu_asked(page.act(SpaceAction::AskMenu(notes), FOLDER)).unwrap();
    page.menu_answered(first, Ok(OFFERS));
    assert_eq!(page.menu.as_ref().unwrap().offers, None, "it is the menu of another item");
    page.act(SpaceAction::OpenItem(photos), FOLDER);
    page.menu_answered(second, Ok(OFFERS));
    assert_eq!(page.menu, None, "another directory was opened meanwhile");
}

/// What the service could not say is not offered; the file manager needs no service.
#[test]
fn a_menu_the_service_did_not_answer_has_what_the_window_does() {
    let mut page = page_read();
    let photos = item_named(&page, "Photos");
    let (number, _) = menu_asked(page.act(SpaceAction::AskMenu(photos), FOLDER)).unwrap();
    page.menu_answered(number, Err("no answer".into()));
    assert_eq!(page.menu.as_ref().unwrap().offers, Some(MenuOffers::default()));
    assert_eq!(page.act(SpaceAction::Choose(ItemMenuEntry::AlwaysKeep), FOLDER), None);
}

#[test]
fn the_centre_has_the_menu_of_the_directory_shown_and_a_part_of_the_quota_has_none() {
    let mut page = page_read();
    let centre = SpaceAction::AskMenuAt { x: 500, y: 500 };
    assert_eq!(page.act(centre, FOLDER), None, "the service says nothing of the folder itself");
    let menu = page.menu.clone().unwrap();
    assert_eq!((menu.path.as_str(), menu.is_whole_folder, menu.offers), (FOLDER, true, Some(MenuOffers::of_whole_folder(100))));
    assert_eq!(page.act(SpaceAction::Choose(ItemMenuEntry::FreeUp), FOLDER), None, "asked about first");

    let recycle_bin = page.layout.as_ref().unwrap().tree.items.iter().position(|item| item.kind.is_quota_part()).unwrap();
    assert_eq!(page.act(SpaceAction::AskMenu(recycle_bin), FOLDER), None);
    assert_eq!((page.menu.clone(), page.picked), (None, Some(recycle_bin)));

    page.open(vec!["Photos".into()], FOLDER);
    answer(&mut page);
    let (_, path) = menu_asked(page.act(centre, FOLDER)).expect("a directory below can be kept");
    assert_eq!(path, format!("{FOLDER}/Photos"));
}

#[test]
fn what_always_keep_did_is_said_unless_the_folder_is_another_one() {
    let mut page = page_read();
    let path = format!("{FOLDER}/Photos");
    page.always_keep_set(&path, true, Ok(()), FOLDER);
    assert_eq!(page.note, "Photos: always kept on this device. What is not here yet will be downloaded.");
    page.always_keep_set(&path, false, Err("no such file".into()), FOLDER);
    assert_eq!(page.note, "Photos: is still always kept on this device: no such file");
    page.note.clear();
    page.always_keep_set(&path, true, Ok(()), "/home/me/Other");
    assert_eq!(page.note, "");
}

/// Changes that come during a reading are read once, after it.
#[test]
fn the_changes_of_the_folder_are_followed_one_reading_at_a_time() {
    let mut page = page_read();
    assert!(directory_read(page.follow_changes(FOLDER)).is_some());
    assert_eq!(page.follow_changes(FOLDER), None);
    assert_eq!(page.follow_changes(FOLDER), None);
    let next = page.answered(page.reads, Ok(breakdown()), FOLDER, &[], quota(), CloudService::OneDrive);
    assert_eq!(directory_read(next).as_deref(), Some(FOLDER));
    assert_eq!(page.answered(page.reads, Ok(breakdown()), FOLDER, &[], quota(), CloudService::OneDrive), None, "nothing changed since");
}

#[test]
fn a_reading_with_nothing_new_leaves_what_is_drawn() {
    let mut page = page_read();
    let drawn = page.layout.clone().unwrap();
    page.follow_changes(FOLDER);
    answer(&mut page);
    assert!(Rc::ptr_eq(&drawn, page.layout.as_ref().unwrap()));
    page.follow_changes(FOLDER);
    let mut grown = breakdown();
    grown.entries[0].usage.device_bytes = 50;
    page.answered(page.reads, Ok(grown), FOLDER, &[], quota(), CloudService::OneDrive);
    assert_ne!(drawn.generation, page.layout.as_ref().unwrap().generation);
}

/// The service puts U+FFFD for what of a name is not UTF-8: the text may be the name of another
/// item, which nothing done here may reach. The item is shown and picked.
#[test]
fn an_item_whose_name_is_not_known_exactly_is_shown_and_acted_on_by_nothing() {
    let mut page = SpacePage::default();
    page.read(FOLDER);
    let mut replaced = breakdown();
    replaced.entries[0].name = "Caf\u{FFFD}".into();
    page.answered(1, Ok(replaced), FOLDER, &[], quota(), CloudService::OneDrive);
    for name in ["Caf\u{FFFD}", "b.jpg"] {
        let item = item_named(&page, name);
        assert_eq!(page.act(SpaceAction::OpenItem(item), FOLDER), None);
        assert_eq!(page.act(SpaceAction::AskMenu(item), FOLDER), None);
        assert_eq!((page.menu.clone(), page.picked), (None, Some(item)));
        assert_eq!(page.acted_on_path(FOLDER), None);
        assert_eq!(page.act(SpaceAction::FreeUp, FOLDER), None);
    }
    let notes = item_named(&page, "notes.txt");
    assert!(menu_asked(page.act(SpaceAction::AskMenu(notes), FOLDER)).is_some(), "the item beside it is not touched");
}
