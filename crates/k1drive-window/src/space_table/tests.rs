use k1drive_dbus::rows::SpaceUsage;

use super::*;
use crate::space_tree::{SpaceItem, SpaceItemKind};

fn tree() -> SpaceTree {
    let item = |name: &str, cloud_bytes: u64, device_bytes: u64| SpaceItem {
        name: name.to_owned(),
        kind: SpaceItemKind::File,
        parent: Some(SHOWN),
        children: Vec::new(),
        usage: SpaceUsage { cloud_bytes, device_bytes, ..SpaceUsage::default() },
        is_in_owners_storage: false,
    };
    let shown = SpaceItem { name: "OneDrive".to_owned(), kind: SpaceItemKind::Directory, parent: None, children: vec![1, 2, 3], usage: SpaceUsage::default(), is_in_owners_storage: false };
    SpaceTree { directory: Vec::new(), items: vec![shown, item("b", 10, 0), item("A", 30, 5), item("c", 20, 9)], shared_folder_depth: None }
}

#[test]
fn a_click_on_another_column_starts_from_the_largest_and_on_names_from_a_and_a_second_turns_it_round() {
    let tree = tree();
    let order = SortOrder::default();
    assert_eq!(sorted_children(&tree, order), [2, 3, 1]);
    let by_device = order.clicked(SortColumn::DeviceBytes);
    assert_eq!(sorted_children(&tree, by_device), [3, 2, 1]);
    let by_name = by_device.clicked(SortColumn::Name);
    assert_eq!(sorted_children(&tree, by_name), [2, 1, 3], "A, b, c");
    assert_eq!(sorted_children(&tree, by_name.clicked(SortColumn::Name)), [3, 1, 2]);
    assert_eq!(SortColumn::at(SortColumn::DeviceFiles.index()), SortColumn::DeviceFiles);
}

/// A folder shared with the account has a dash in the columns of the cloud: no size, less than an
/// empty item's.
#[test]
fn a_shared_folder_comes_after_an_empty_item_in_the_cloud_and_by_its_size_on_this_device() {
    let mut tree = tree();
    tree.items[1].usage.cloud_bytes = 0;
    tree.items[2] = SpaceItem { is_in_owners_storage: true, usage: SpaceUsage { device_bytes: 50, device_files: 4, ..SpaceUsage::default() }, ..tree.items[2].clone() };
    let sorted = |column: SortColumn, descending: bool| sorted_children(&tree, SortOrder { column, descending });
    for column in [SortColumn::CloudBytes, SortColumn::CloudFiles] {
        assert_eq!(sorted(column, true).last(), Some(&2), "{column:?}");
        assert_eq!(sorted(column, false).first(), Some(&2), "{column:?}");
    }
    assert_eq!(sorted(SortColumn::DeviceBytes, true), [2, 3, 1]);
    assert_eq!(sorted(SortColumn::DeviceFiles, true)[0], 2);
}
