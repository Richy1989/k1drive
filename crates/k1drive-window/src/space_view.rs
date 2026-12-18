//! What the Space page shows of the account chosen: [`data`], made on every update, small; and
//! its lists ([`SpaceLists`]: the chart's sectors and names, the path above it, the table's
//! rows), made from a [`SpaceLayout`] once for each layout.

use k1drive_text::CloudService;
use slint::Color;

use crate::account_record::AccountRecord;
use crate::quota_parts::{parts_of, QuotaReading};
use crate::ring_chart::{SectorItem, SizeBasis};
use crate::space_page::{path_below, SpaceDisplay, SpaceLayout, SpacePage};
use crate::space_table::sorted_children;
use crate::space_tree::{SpaceItemKind, SpaceTree, SHOWN};
use crate::{data_size, SpaceCrumb, SpaceData, SpaceFacts, SpaceLabel, SpaceRow, SpaceSector};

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

fn kind_text(kind: SpaceItemKind, service: CloudService) -> &'static str {
    match (kind, service) {
        (SpaceItemKind::File, _) => "File",
        (SpaceItemKind::Directory, _) => "Folder",
        (SpaceItemKind::SmallerItems { .. }, _) => "Items too small to show one by one",
        (SpaceItemKind::RecycleBin, CloudService::OneDrive) => "Deleted files: they take quota until the recycle bin is emptied",
        (SpaceItemKind::RecycleBin, CloudService::GoogleDrive) => "Deleted files: they take quota until the trash is emptied",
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
            let mut line = format!("{}  —  {} in the cloud", shortened(&path_in_directory(tree, at), 70), data_size::text(it.usage.cloud_bytes));
            if !it.kind.is_quota_part() {
                line += &format!(" · {} on this device", data_size::text(it.usage.device_bytes));
            }
            if it.kind == SpaceItemKind::Directory {
                line += &format!(" · {} files", count_text(it.usage.cloud_files));
            }
            line
        }
    }
}

fn opens(tree: &SpaceTree, item: SectorItem) -> bool {
    match item {
        SectorItem::Item(at) => tree.items[at].kind == SpaceItemKind::Directory,
        SectorItem::SmallerItems { directory, .. } => directory != SHOWN,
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
    let mut crumbs = vec![SpaceCrumb { name: folder_name.into(), depth: 0 }];
    crumbs.extend(tree.directory.iter().enumerate().map(|(at, name)| SpaceCrumb { name: name.clone().into(), depth: at as i32 + 1 }));
    let whole = tree.items[SHOWN].usage.cloud_bytes.max(1);
    let rows = sorted_children(tree, layout.order)
        .into_iter()
        .map(|at| {
            let it = &tree.items[at];
            let quota_part = it.kind.is_quota_part();
            let dash = || "—".into();
            SpaceRow {
                item: at as i32,
                icon: icon_of(it.kind).into(),
                name: it.name.clone().into(),
                cloud: data_size::text(it.usage.cloud_bytes).into(),
                device: if quota_part { dash() } else { data_size::text(it.usage.device_bytes).into() },
                cloud_files: if quota_part { dash() } else { count_text(it.usage.cloud_files).into() },
                device_files: if quota_part { dash() } else { count_text(it.usage.device_files).into() },
                share: it.usage.cloud_bytes as f32 / whole as f32,
                quota_part,
                opens: it.kind == SpaceItemKind::Directory,
            }
        })
        .collect();
    SpaceLists { sectors, labels, crumbs, rows }
}

fn facts(page: &SpacePage, folder_name: &str, service: CloudService) -> SpaceFacts {
    let Some((item, tree)) = page.acted_on() else { return SpaceFacts::default() };
    let it = &tree.items[item];
    let quota_part = it.kind.is_quota_part();
    let dash = || "—".into();
    SpaceFacts {
        icon: icon_of(it.kind).into(),
        title: it.name.clone().into(),
        path: [folder_name.to_owned()].into_iter().chain(tree.names_of(item)).collect::<Vec<_>>().join(" / ").into(),
        kind: kind_text(it.kind, service).into(),
        cloud: data_size::text(it.usage.cloud_bytes).into(),
        device: if quota_part { dash() } else { data_size::text(it.usage.device_bytes).into() },
        cloud_files: if quota_part { dash() } else { count_text(it.usage.cloud_files).into() },
        device_files: if quota_part { dash() } else { count_text(it.usage.device_files).into() },
        can_open: !quota_part,
        can_free_up: !quota_part && it.usage.device_bytes > 0,
    }
}

/// The name of `record`'s folder: the first name of the path above the chart.
pub fn folder_name(record: &AccountRecord) -> String {
    path_below(&record.folder.path, &[]).rsplit('/').next().unwrap_or_default().to_owned()
}

/// What the Space page shows of `record`.
pub fn data(record: &AccountRecord) -> SpaceData {
    let page = &record.space;
    let folder_name = folder_name(record);
    let service = record.account.service;
    let mut data = SpaceData {
        table: page.display == SpaceDisplay::Table,
        device: page.basis == SizeBasis::Device,
        reading: page.reading,
        failure: if page.failure.is_empty() { Default::default() } else { format!("Could not read the space: {}", page.failure).into() },
        sort_column: page.order.column.index(),
        sort_descending: page.order.descending,
        picked: page.picked.map_or(-1, |item| item as i32),
        facts: facts(page, &folder_name, service),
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

/// The quota bar over the page: the folder's files, the parts of the quota beside them, and
/// what is free.
fn quota_bar(record: &AccountRecord, data: &mut SpaceData) {
    let account = &record.account;
    let (Some(files), true) = (record.space.folder_files, account.quota_used > 0) else { return };
    let reading = QuotaReading { used: account.quota_used, in_recycle_bin: account.quota_in_recycle_bin, in_other_services: account.quota_in_other_services };
    let parts = parts_of(reading, files);
    let whole = account.quota_total.max(account.quota_used) as f32;
    let share = |bytes: u64| bytes as f32 / whole;
    data.has_quota = true;
    data.quota_text = if account.quota_total > 0 {
        format!("{} of {} used", data_size::text(account.quota_used), data_size::text(account.quota_total)).into()
    } else {
        format!("{} used", data_size::text(account.quota_used)).into()
    };
    // The files take what the quota used leaves them: at most all of it.
    let files = files.min(account.quota_used.saturating_sub(parts.recycle_bin + parts.other_services));
    data.files_part = share(files);
    data.recycle_bin_part = share(parts.recycle_bin);
    data.other_services_part = share(parts.other_services);
    data.versions_part = share(parts.versions_and_other);
    data.files_text = data_size::text(files).into();
    data.recycle_bin_text = if parts.recycle_bin > 0 { data_size::text(parts.recycle_bin).into() } else { Default::default() };
    data.recycle_bin_name = match account.service {
        CloudService::OneDrive => "Recycle bin".into(),
        CloudService::GoogleDrive => "Trash".into(),
    };
    data.other_services_text = if parts.other_services > 0 { data_size::text(parts.other_services).into() } else { Default::default() };
    data.versions_text = if parts.versions_and_other > 0 { data_size::text(parts.versions_and_other).into() } else { Default::default() };
    data.free_text = if account.quota_total > 0 { data_size::text(account.quota_total.saturating_sub(account.quota_used)).into() } else { Default::default() };
}

#[cfg(test)]
mod tests;
