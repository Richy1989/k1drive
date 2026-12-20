//! The rule of the file system a row is of, asked of rows read whole: what a test of shared
//! folders checks after every change (`crate::cloud_file_system`).

use std::collections::BTreeMap;

use crate::cloud_file_system::{CloudFileSystemId, CloudFileSystems};
use crate::model::{Item, ItemVersion, LocalItemId};

/// The first of `items`, every row of a store, that is not of the file system inside its
/// directory: the cloud's where the cloud has the item, and the folder's where it does not. And
/// the first of `file_systems` that is shown at no directory of the account's own. `None` when
/// all keep the rule, which they do also while a listing is under way.
pub(crate) fn find_row_of_another_file_system(items: &[Item], file_systems: &CloudFileSystems) -> Option<String> {
    let by_id: BTreeMap<LocalItemId, &Item> = items.iter().map(|item| (item.local_item_id, item)).collect();
    let directory_of = |version: &Option<ItemVersion>| version.as_ref().and_then(|version| version.place.as_ref()).map(|place| place.parent_local_item_id);
    for item in items {
        let (id, of) = (item.local_item_id, item.cloud_file_system);
        if file_systems.find(of).is_none() && of != CloudFileSystemId::OWN {
            return Some(format!("item {id} is of the cloud file system {of}, which there is not"));
        }
        let Some(directory) = directory_of(&item.cloud).or_else(|| directory_of(&item.local)).and_then(|directory| by_id.get(&directory)) else { continue };
        let inside = file_systems.find_inside(directory);
        if inside != of {
            return Some(format!("item {id} is of the cloud file system {of}, and in item {}, inside which is {inside}", directory.local_item_id));
        }
    }
    for shared in file_systems.list_shared_folders() {
        if !by_id.get(&shared.shown_at).is_some_and(|row| row.cloud_file_system == CloudFileSystemId::OWN) {
            return Some(format!("the cloud file system {} is shown at item {}, which is no item of the account's own", shared.id, shared.shown_at));
        }
    }
    None
}
