//! The Space page's table of a directory: its items in the order of the column the person sorts
//! by ([`SortOrder`], [`sorted_children`]).

use std::cmp::Ordering;

use crate::space_tree::{SpaceItem, SpaceTree, SHOWN};

/// A column of the table, in its place from the left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Name,
    CloudBytes,
    DeviceBytes,
    CloudFiles,
    DeviceFiles,
}

impl SortColumn {
    /// The column at `index` from the left; the size in the cloud for one there is not.
    pub fn at(index: i32) -> Self {
        match index {
            0 => Self::Name,
            2 => Self::DeviceBytes,
            3 => Self::CloudFiles,
            4 => Self::DeviceFiles,
            _ => Self::CloudBytes,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            Self::Name => 0,
            Self::CloudBytes => 1,
            Self::DeviceBytes => 2,
            Self::CloudFiles => 3,
            Self::DeviceFiles => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortOrder {
    pub column: SortColumn,
    pub descending: bool,
}

impl Default for SortOrder {
    /// The largest in the cloud first.
    fn default() -> Self {
        Self { column: SortColumn::CloudBytes, descending: true }
    }
}

impl SortOrder {
    /// The order after a click on `column`'s head: the same column turns round; another one
    /// starts with names from A and numbers from the largest.
    pub fn clicked(self, column: SortColumn) -> Self {
        if column == self.column {
            Self { column, descending: !self.descending }
        } else {
            Self { column, descending: column != SortColumn::Name }
        }
    }
}

/// `figure` of `item` in the cloud; none, less than 0, for what is in its owner's storage.
fn find_cloud_figure(item: &SpaceItem, figure: u64) -> Option<u64> {
    (!item.is_in_owners_storage).then_some(figure)
}

/// The items of the directory shown, in `order`; the same ones by name.
pub fn sorted_children(tree: &SpaceTree, order: SortOrder) -> Vec<usize> {
    let mut children = tree.items[SHOWN].children.clone();
    children.sort_by(|&a, &b| {
        let (a, b) = (&tree.items[a], &tree.items[b]);
        let by = match order.column {
            SortColumn::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortColumn::CloudBytes => find_cloud_figure(a, a.usage.cloud_bytes).cmp(&find_cloud_figure(b, b.usage.cloud_bytes)),
            SortColumn::DeviceBytes => a.usage.device_bytes.cmp(&b.usage.device_bytes),
            SortColumn::CloudFiles => find_cloud_figure(a, a.usage.cloud_files).cmp(&find_cloud_figure(b, b.usage.cloud_files)),
            SortColumn::DeviceFiles => a.usage.device_files.cmp(&b.usage.device_files),
        };
        let by = if order.descending { by.reverse() } else { by };
        if by == Ordering::Equal { a.name.cmp(&b.name) } else { by }
    });
    children
}

#[cfg(test)]
mod tests;
