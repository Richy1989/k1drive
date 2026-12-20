//! What the Space page shows of the account chosen: [`data`], made on every update, small; and
//! its lists ([`SpaceLists`]: the chart's sectors and names, the path above it, the table's
//! rows), made from a [`SpaceLayout`] once for each layout.

use k1drive_text::CloudService;
use slint::Color;

use crate::account_record::AccountRecord;
use crate::item_menu::{AlwaysKeep, FreeUpOffer};
use crate::quota_parts::parts_of;
use crate::ring_chart::{SectorItem, SizeBasis};
use crate::space_page::{path_below, FolderReading, SpaceDisplay, SpaceLayout};
use crate::space_tree::{SpaceItem, SpaceItemKind, SpaceTree, SHOWN};
use crate::{data_size, SpaceCrumb, SpaceData, SpaceFacts, SpaceLabel, SpaceMenu, SpaceRow, SpaceSector};

/// The lists of one layout.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpaceLists {
    pub sectors: Vec<SpaceSector>,
    pub labels: Vec<SpaceLabel>,
    pub crumbs: Vec<SpaceCrumb>,
    pub rows: Vec<SpaceRow>,
}

/// A count with a thin space between thousands.
fn count_text(count: u64) -> String {
    let digits = count.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            text.push('\u{2009}');
        }
        text.push(digit);
    }
    text
}

fn basis_text(basis: SizeBasis) -> &'static str {
    match basis {
        SizeBasis::Cloud => "in the cloud",
        SizeBasis::Device => "on this device",
    }
}

/// The Fluent icon of an item.
fn icon_of(kind: SpaceItemKind) -> &'static str {
    match kind {
        SpaceItemKind::File => "document",
        SpaceItemKind::Directory => "folder",
        SpaceItemKind::SmallerItems { .. } => "more_horizontal",
        SpaceItemKind::RecycleBin => "delete",
        SpaceItemKind::OtherServices => "cloud",
        SpaceItemKind::VersionsAndOther => "history",
    }
}

fn kind_text(item: &SpaceItem, service: CloudService) -> &'static str {
    match (item.kind, service) {
        (SpaceItemKind::File, _) if item.is_in_owners_storage => "File in its owner's storage",
        (SpaceItemKind::Directory, _) if item.is_in_owners_storage => "Folder in its owner's storage",
        (SpaceItemKind::File, _) => "File",
        (SpaceItemKind::Directory, _) => "Folder",
        (SpaceItemKind::SmallerItems { .. }, _) => "Items too small to show one by one",
        (SpaceItemKind::RecycleBin, CloudService::OneDrive) => "Deleted files: they take quota until the recycle bin is emptied",
        (SpaceItemKind::RecycleBin, CloudService::GoogleDrive) => "Deleted files: they take quota until the trash is emptied",
        (SpaceItemKind::RecycleBin, CloudService::Nextcloud) => "Files deleted in Nextcloud, until they are removed there for good",
        (SpaceItemKind::OtherServices, _) => "Mail and photos of the account: they take the same quota",
        (SpaceItemKind::VersionsAndOther, _) => "Earlier versions of files, and what else the quota counts that the folder does not show",
    }
}

/// `path` cut from its head to at most `limit` characters, so that its end stays.
fn shortened(path: &str, limit: usize) -> String {
    let count = path.chars().count();
    if count <= limit {
        return path.to_owned();
    }
    let tail: String = path.chars().skip(count - (limit - 1)).collect();
    format!("…{tail}")
}

/// The names of `item` below the directory shown, as the window writes a path.
fn path_in_directory(tree: &SpaceTree, item: usize) -> String {
    tree.names_of(item)[tree.directory.len()..].join(" / ")
}

/// The line under the chart for `item`: what the pointer is on, in one line.
fn sector_line(tree: &SpaceTree, item: SectorItem, basis: SizeBasis) -> String {
    match item {
        SectorItem::SmallerItems { directory, items, bytes } => {
            let size = data_size::text(bytes);
            let what = if items == 1 { "1 smaller item".to_owned() } else { format!("{} smaller items", count_text(items)) };
            if directory == SHOWN {
                format!("{what}, {size} {}: the table lists them", basis_text(basis))
            } else {
                format!("{what} in {}, {size} {}: click to open it", tree.items[directory].name, basis_text(basis))
            }
        }
        SectorItem::Item(at) => {
            let it = &tree.items[at];
            let mut figures = Vec::new();
            if !it.is_in_owners_storage {
                figures.push(format!("{} in the cloud", data_size::text(it.usage.cloud_bytes)));
            }
            if !it.kind.is_quota_part() {
                figures.push(format!("{} on this device", data_size::text(it.usage.device_bytes)));
            }
            if it.kind == SpaceItemKind::Directory {
                let files = if it.is_in_owners_storage { it.usage.device_files } else { it.usage.cloud_files };
                figures.push(format!("{} files", count_text(files)));
            }
            format!("{}  —  {}", shortened(&path_in_directory(tree, at), 70), figures.join(" · "))
        }
    }
}

fn opens(tree: &SpaceTree, item: SectorItem) -> bool {
    match item {
        SectorItem::Item(at) => tree.items[at].kind == SpaceItemKind::Directory && tree.find_path_names(at).is_some(),
        SectorItem::SmallerItems { directory, .. } => directory != SHOWN && tree.find_path_names(directory).is_some(),
    }
}

/// The lists of `layout`, on the account whose folder is named `folder_name`.
pub fn lists(layout: &SpaceLayout, folder_name: &str) -> SpaceLists {
    let tree = &layout.tree;
    let sectors = layout
        .chart
        .sectors
        .iter()
        .map(|sector| SpaceSector {
            commands: sector.path.clone().into(),
            tint: Color::from_rgb_u8(sector.fill.0, sector.fill.1, sector.fill.2),
            line: sector_line(tree, sector.item, layout.basis).into(),
            opens: opens(tree, sector.item),
        })
        .collect();
    let labels = layout
        .chart
        .labels
        .iter()
        .map(|label| SpaceLabel {
            x: (label.x / 1000.0) as f32,
            y: (label.y / 1000.0) as f32,
            width: (label.width / 1000.0) as f32,
            name: tree.items[label.item].name.clone().into(),
            size: data_size::text(layout.basis.bytes(&tree.items[label.item].usage)).into(),
        })
        .collect();
    let whole = tree.items[SHOWN].usage.cloud_bytes.max(1);
    let rows = layout
        .rows
        .iter()
        .map(|&at| {
            let it = &tree.items[at];
            let quota_part = it.kind.is_quota_part();
            let dash = || "—".into();
            SpaceRow {
                item: at as i32,
                icon: icon_of(it.kind).into(),
                name: it.name.clone().into(),
                cloud: if it.is_in_owners_storage { dash() } else { data_size::text(it.usage.cloud_bytes).into() },
                device: if quota_part { dash() } else { data_size::text(it.usage.device_bytes).into() },
                cloud_files: if quota_part || it.is_in_owners_storage { dash() } else { count_text(it.usage.cloud_files).into() },
                device_files: if quota_part { dash() } else { count_text(it.usage.device_files).into() },
                share: it.usage.cloud_bytes as f32 / whole as f32,
                quota_part,
                opens: opens(tree, SectorItem::Item(at)),
            }
        })
        .collect();
    SpaceLists { sectors, labels, crumbs: crumbs_of(&tree.directory, folder_name), rows }
}

/// The crumbs a path has at most.
const MOST_CRUMBS: usize = 5;

/// The path above the chart: the folder and the directories `names` below it. Of a path with more
/// than [`MOST_CRUMBS`], the folder and the last ones, and in place of those between a crumb that
/// opens nothing.
fn crumbs_of(names: &[String], folder_name: &str) -> Vec<SpaceCrumb> {
    let mut crumbs = vec![SpaceCrumb { name: folder_name.into(), depth: 0 }];
    crumbs.extend(names.iter().enumerate().map(|(at, name)| SpaceCrumb { name: name.into(), depth: at as i32 + 1 }));
    if crumbs.len() > MOST_CRUMBS {
        let last = crumbs.len() - (MOST_CRUMBS - 2);
        crumbs.splice(1..last, [SpaceCrumb { name: "…".into(), depth: -1 }]);
    }
    crumbs
}

/// The figures of an item in one line.
fn figures_line(item: &SpaceItem) -> String {
    let usage = &item.usage;
    let cloud = format!("{} in the cloud", data_size::text(usage.cloud_bytes));
    if item.kind.is_quota_part() {
        return cloud;
    }
    let device = data_size::text(usage.device_bytes);
    if item.is_in_owners_storage {
        return format!("{device} on this device · files: {} here", count_text(usage.device_files));
    }
    format!("{cloud} · {device} on this device · files: {} in the cloud, {} here", count_text(usage.cloud_files), count_text(usage.device_files))
}

fn facts(record: &AccountRecord, folder_name: &str) -> SpaceFacts {
    let (page, service) = (&record.space, record.account.service);
    let Some((item, tree)) = page.acted_on() else { return SpaceFacts::default() };
    let it = &tree.items[item];
    let quota_part = it.kind.is_quota_part();
    let has_path = tree.find_path_names(item).is_some();
    let whole_folder = page.acts_on_whole_folder();
    let dash = || "—".into();
    SpaceFacts {
        icon: icon_of(it.kind).into(),
        title: it.name.clone().into(),
        path: [folder_name.to_owned()].into_iter().chain(tree.names_of(item)).collect::<Vec<_>>().join(" / ").into(),
        kind: kind_text(it, service).into(),
        cloud: if it.is_in_owners_storage { dash() } else { data_size::text(it.usage.cloud_bytes).into() },
        device: if quota_part { dash() } else { data_size::text(it.usage.device_bytes).into() },
        cloud_files: if quota_part || it.is_in_owners_storage { dash() } else { count_text(it.usage.cloud_files).into() },
        device_files: if quota_part { dash() } else { count_text(it.usage.device_files).into() },
        line: figures_line(it).into(),
        can_open: has_path,
        can_free_up: has_path && it.usage.device_bytes > 0 && !(whole_folder && record.freeing_up),
        whole_folder,
    }
}

/// The name of `record`'s folder: the first name of the path above the chart.
pub fn folder_name(record: &AccountRecord) -> String {
    path_below(&record.folder.path, &[]).rsplit('/').next().unwrap_or_default().to_owned()
}

/// Why the rings by the size in the cloud have no folder shared with the account.
const SHARED_FOLDERS_NOTE: &str = "Folders shared with you are in their owners' storage, not in yours. On This Device shows them.";

/// What the Space page shows of `record`.
pub fn data(record: &AccountRecord) -> SpaceData {
    let page = &record.space;
    let folder_name = folder_name(record);
    let mut data = SpaceData {
        table: page.display == SpaceDisplay::Table,
        device: page.basis == SizeBasis::Device,
        reading: page.reading,
        failure: if page.failure.is_empty() { Default::default() } else { format!("Could not read the space: {}", page.failure).into() },
        sort_column: page.order.column.index(),
        sort_descending: page.order.descending,
        picked: page.picked.map_or(-1, |item| item as i32),
        picked_row: page.picked_row().map_or(-1, |row| row as i32),
        facts: facts(record, &folder_name),
        shared_folders_note: if page.shows_quota_alone() && !record.folder.shared_folders.is_empty() { SHARED_FOLDERS_NOTE.into() } else { Default::default() },
        menu: menu(record),
        note: page.note.clone().into(),
        ..SpaceData::default()
    };
    if let Some(layout) = &page.layout {
        let shown = &layout.tree.items[SHOWN];
        let bytes = page.basis.bytes(&shown.usage);
        data.read = true;
        data.layout = layout.generation as i32;
        data.centre_title = shown.name.clone().into();
        data.centre_size = match page.basis {
            SizeBasis::Device if bytes == 0 => "nothing here".into(),
            _ => data_size::text(bytes).into(),
        };
        data.can_go_up = !page.wanted.is_empty();
    }
    quota_bar(record, &mut data);
    data
}

/// The context menu, once the service said what it offers; its number is 0 until then.
fn menu(record: &AccountRecord) -> SpaceMenu {
    let Some((menu, offers)) = record.space.menu.as_ref().and_then(|menu| Some((menu, menu.offers?))) else { return SpaceMenu::default() };
    SpaceMenu {
        number: menu.number as i32,
        keep_offered: offers.always_keep != AlwaysKeep::Hidden,
        kept: offers.always_keep == AlwaysKeep::On,
        free_up_offered: offers.free_up != FreeUpOffer::Hidden,
        can_free_up: offers.free_up == FreeUpOffer::Enabled && !(menu.is_whole_folder && record.freeing_up),
        whole_folder: menu.is_whole_folder,
    }
}

/// The quota bar over the page: the folder's files, the parts of the quota beside them, and
/// what is free, all of the last reading of the folder itself. None before it, nor while the
/// quota is not known.
fn quota_bar(record: &AccountRecord, data: &mut SpaceData) {
    let Some(FolderReading { files, quota }) = record.space.folder_reading else { return };
    if !quota.is_told() {
        return;
    }
    let parts = parts_of(quota, files);
    let whole = quota.total.max(quota.used) as f32;
    let share = |bytes: u64| bytes as f32 / whole;
    data.has_quota = true;
    data.quota_text = if quota.total > 0 {
        format!("{} of {} used", data_size::text(quota.used), data_size::text(quota.total)).into()
    } else {
        format!("{} used", data_size::text(quota.used)).into()
    };
    // The files take what the quota used leaves them: at most all of it.
    let files = files.min(quota.used.saturating_sub(parts.recycle_bin + parts.other_services));
    data.files_part = share(files);
    data.recycle_bin_part = share(parts.recycle_bin);
    data.other_services_part = share(parts.other_services);
    data.versions_part = share(parts.versions_and_other);
    data.files_text = data_size::text(files).into();
    data.recycle_bin_text = if parts.recycle_bin > 0 { data_size::text(parts.recycle_bin).into() } else { Default::default() };
    data.recycle_bin_name = match record.account.service {
        CloudService::OneDrive => "Recycle bin".into(),
        CloudService::GoogleDrive => "Trash".into(),
        CloudService::Nextcloud => "Deleted files".into(),
    };
    data.other_services_text = if parts.other_services > 0 { data_size::text(parts.other_services).into() } else { Default::default() };
    data.versions_text = if parts.versions_and_other > 0 { data_size::text(parts.versions_and_other).into() } else { Default::default() };
    data.free_text = if quota.total > 0 { data_size::text(quota.total.saturating_sub(quota.used)).into() } else { Default::default() };
}

#[cfg(test)]
mod tests;
