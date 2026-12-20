use k1drive_dbus::rows::SpaceUsage;

use super::*;
use crate::space_tree::SpaceItem;

/// A tree of `(parent, name, kind, cloud bytes)` below a directory, each directory's bytes the
/// sum of what is in it.
fn tree_of(rows: &[(usize, &str, SpaceItemKind, u64)]) -> SpaceTree {
    let shown = SpaceItem { name: "OneDrive".to_owned(), kind: SpaceItemKind::Directory, parent: None, children: Vec::new(), usage: SpaceUsage::default(), is_in_owners_storage: false };
    let mut items = vec![shown];
    for &(parent, name, kind, bytes) in rows {
        let usage = SpaceUsage { cloud_bytes: bytes, ..SpaceUsage::default() };
        items.push(SpaceItem { name: name.to_owned(), kind, parent: Some(parent), children: Vec::new(), usage, is_in_owners_storage: false });
        let at = items.len() - 1;
        items[parent].children.push(at);
    }
    for at in (1..items.len()).rev() {
        if items[at].children.is_empty() {
            let mut next = items[at].parent;
            while let Some(up) = next {
                items[up].usage.cloud_bytes += items[at].usage.cloud_bytes;
                next = items[up].parent;
            }
        }
    }
    SpaceTree { directory: Vec::new(), items, shared_folder_depth: None }
}

use SpaceItemKind::{Directory, File};

/// Five levels deep: A / B / C / D / e.bin, and a file beside A.
fn deep() -> SpaceTree {
    tree_of(&[
        (0, "A", Directory, 0),
        (0, "f.bin", File, 400),
        (1, "B", Directory, 0),
        (3, "C", Directory, 0),
        (4, "D", Directory, 0),
        (5, "e.bin", File, 600),
    ])
}

#[test]
fn a_point_on_the_first_ring_finds_its_sector_and_the_centre_is_the_centre() {
    let chart = lay_out(&deep(), SizeBasis::Cloud);
    assert_eq!(find_target(&chart, 500.0, 500.0), PointTarget::Centre);
    let first = &chart.sectors[0];
    let (x, y) = point(chart.inner_radius(0) + 10.0, (first.start + first.end) / 2.0);
    assert_eq!(find_target(&chart, x, y), PointTarget::Sector(0));
    assert_eq!(find_target(&chart, 999.0, 999.0), PointTarget::Nothing);
}

#[test]
fn a_directory_of_files_alone_is_one_ring_and_a_deep_one_has_no_more_than_the_rings() {
    let flat = tree_of(&[(0, "a.bin", File, 10), (0, "b.bin", File, 20)]);
    assert_eq!(lay_out(&flat, SizeBasis::Cloud).rings, 1);
    assert_eq!(lay_out(&deep(), SizeBasis::Cloud).rings, RINGS as usize);
    assert_eq!(lay_out(&flat, SizeBasis::Device).sectors, Vec::new(), "nothing is on this device");
}

#[test]
fn every_sector_has_the_colour_of_the_first_ring_item_it_is_below() {
    let chart = lay_out(&deep(), SizeBasis::Cloud);
    assert!(chart.sectors.iter().any(|sector| sector.ring > 0));
    for outer in chart.sectors.iter().filter(|sector| sector.ring > 0) {
        let below = chart.sectors.iter().find(|s| s.ring == 0 && s.start <= outer.start + 1e-9 && outer.end <= s.end + 1e-9).unwrap();
        assert_eq!(outer.fill, below.fill);
    }
}

#[test]
fn what_the_service_folded_joins_what_is_too_narrow_to_draw_in_one_sector_of_its_directory() {
    // In A: a big file, a file too narrow for the second ring, and 30 items the service folded.
    let tree = tree_of(&[
        (0, "A", Directory, 0),
        (1, "big.bin", File, 10_000),
        (1, "tiny.bin", File, 5),
        (1, "", SpaceItemKind::SmallerItems { items: 30 }, 300),
    ]);
    let chart = lay_out(&tree, SizeBasis::Cloud);
    let smaller: Vec<SectorItem> =
        chart.sectors.iter().map(|sector| sector.item).filter(|item| matches!(item, SectorItem::SmallerItems { .. })).collect();
    assert_eq!(smaller, [SectorItem::SmallerItems { directory: 1, items: 31, bytes: 305 }]);
    assert!(!chart.sectors.iter().any(|sector| sector.item == SectorItem::Item(4)), "never a sector of its own");
}

#[test]
fn the_share_the_service_folds_below_is_narrower_than_any_ring_draws() {
    let share = smallest_share();
    assert!(share > 0.0 && share * TAU <= smallest_sweep(RINGS as usize, RINGS as usize - 1) + 1e-12);
    assert!(share * TAU < smallest_sweep(RINGS as usize, 0));
}
