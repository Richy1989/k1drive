//! The duplicate numbers a listing that ends gives, where the cloud holds two items under one
//! name of a directory (`NameRule::NotUnique`, `docs/design/google-drive.md` §6.2): every
//! holder of the name but one is shown under a number from then on, the first from 2 whose
//! name is free in the directory ([`crate::duplicate_number`]).
//!
//! **When.** At the end of a listing, in its last page's transaction, to the items of its file
//! system alone, and never while one of it is under way: a swap of two names split over two pages
//! reads as two holders of one name for a moment, and a number given then would stay.
//!
//! **Under a rule of one item per name** (OneDrive's) two items of one name are rows a full
//! listing mends, and neither is given a number; but a web link is shown under a name no item
//! of the cloud holds (a OneNote notebook's, `docs/design/cloud-services.md` §6.4): a file of
//! that name beside it keeps the name, and the web link is shown under a number. A web link
//! that holds a name by the number it is shown under gives it up as well to a web link whose
//! own name it is, and is given another.
//!
//! **From which name.** A number is chosen from the holder's own name
//! (`cloud_name_before_number`): under a rule of one item per name the holders'
//! names may differ by case, and a holder given a number again is numbered from its name, not
//! from the one it was shown under.
//!
//! **Which.** A second holder can only have come where what the cloud has is not what the
//! two sides agree on: the names of the rows `items_changed_in_cloud` holds are the ones
//! asked. Of the holders of one, the item the folder shows under it keeps it, else the one
//! the two sides agree is there, else the one of the lowest id: an item shown here keeps its
//! path when another of its name comes, made in Drive or by a request of this folder a
//! moment before a listing brought the other. A name an item shows here is free for that
//! item: one shown under the number it is given is agreed on at once, as after a store is
//! rebuilt over a folder that showed it so.
//!
//! **Tested** in the listing's tests (`cloud_versions/tests`):
// test: a_second_item_of_one_name_is_shown_under_a_number_once_the_listing_ends
// test: the_end_of_another_file_systems_listing_gives_no_number
// test: the_item_the_folder_shows_keeps_its_name_and_the_one_that_comes_is_numbered
// test: a_number_stays_when_the_other_item_goes_and_goes_when_the_name_changes
// test: under_onedrives_rule_no_number_is_given
// test: under_onedrives_rule_a_web_link_is_numbered_and_the_file_of_its_name_keeps_it
// test: under_onedrives_rule_a_numbered_web_link_gives_its_name_up_to_an_item_whose_own_it_is
// test: an_item_shown_here_under_a_number_is_given_that_number

use std::collections::BTreeSet;
use std::ffi::OsString;

use k1drive_cloud::NameRule;
use rusqlite::Transaction;

use crate::cloud_file_system::CloudFileSystemId;
use crate::duplicate_number::{cloud_name_before_number, find_free_number, show_with_number};
use crate::item_store::item_row::{find_item_at, list_changed_in_cloud, list_children_in_cloud_with_folded_name, write_item};
use crate::model::{Item, ItemPlace, LocalItemId};
use crate::{meta, FoldedName, TreeError};

/// How many rows of what changed in the cloud are read at once.
const ROWS_READ_AT_ONCE: usize = 1000;

fn cloud_place(item: &Item) -> Option<&ItemPlace> {
    item.cloud.as_ref().and_then(|cloud| cloud.place.as_ref())
}

/// Gives the numbers ([`self`]) of `file_system`, whose listing ends, in the store behind `tx`.
pub(super) fn give_duplicate_numbers(tx: &Transaction<'_>, file_system: CloudFileSystemId) -> Result<(), TreeError> {
    let rule = meta::name_rule(tx)?;
    let mut asked: BTreeSet<(LocalItemId, OsString)> = BTreeSet::new();
    let mut after = None;
    loop {
        let changed = list_changed_in_cloud(tx, after, ROWS_READ_AT_ONCE)?;
        let Some(last) = changed.last() else { return Ok(()) };
        after = Some(last.local_item_id);
        for place in changed.iter().filter(|item| item.cloud_file_system == file_system).filter_map(cloud_place) {
            if asked.insert((place.parent_local_item_id, place.name.clone())) {
                number_second_holders(tx, place, rule)?;
            }
        }
    }
}

/// Every holder of the cloud's name `place` that does not keep it, under the drive's `rule`
/// ([`decide_numbered`]), is shown under a number, put into its own name
/// ([`cloud_name_before_number`]).
fn number_second_holders(tx: &Transaction<'_>, place: &ItemPlace, rule: NameRule) -> Result<(), TreeError> {
    let directory = place.parent_local_item_id;
    let holders = list_children_in_cloud_with_folded_name(tx, directory, &FoldedName::of(&place.name, rule))?;
    let numbered = decide_numbered(&holders, place, rule);
    for holder in holders.into_iter().enumerate().filter(|(at, _)| numbered.contains(at)).map(|(_, holder)| holder) {
        let id = holder.local_item_id;
        let name = cloud_name_before_number(&holder).unwrap_or_else(|| place.name.clone());
        let is_taken = |candidate: &std::ffi::OsStr| -> bool {
            let is_shown = find_item_at(tx, directory, candidate).map(|item| item.is_some_and(|item| item.local_item_id != id));
            let is_in_cloud = list_children_in_cloud_with_folded_name(tx, directory, &FoldedName::of(candidate, rule)).map(|items| !items.is_empty());
            // A name whose rows cannot be read is taken: the next number is tried.
            is_shown.unwrap_or(true) || is_in_cloud.unwrap_or(true)
        };
        let Some(number) = find_free_number(&name, holder.cloud_web_link_extension.as_deref(), is_taken) else {
            tracing::warn!("no duplicate number is free in directory {directory} for item {} of the name {:?}", holder.local_item_id, name);
            continue;
        };
        let mut row = holder;
        if let Some(cloud) = row.cloud.as_mut() {
            cloud.place = Some(ItemPlace { parent_local_item_id: directory, name: show_with_number(&name, row.cloud_web_link_extension.as_deref(), number) });
        }
        row.duplicate_number = Some(number);
        write_item(tx, &row)?;
    }
    Ok(())
}

/// Which of `holders`, the rows the cloud has under the name of `place`, are shown under a
/// number, by where they stand in it. Under `NameRule::NotUnique` all but the one that keeps
/// the name: the one the folder shows there, else the one the two sides agree is there, else
/// the first. Under a rule of one item per name, the web links while another holder is no web
/// link, and a web link shown under a number while another holds the name as its own; none
/// else, for two items of one name are rows a full listing mends.
fn decide_numbered(holders: &[Item], place: &ItemPlace, rule: NameRule) -> Vec<usize> {
    if holders.len() < 2 {
        return Vec::new();
    }
    match rule {
        NameRule::NotUnique => {
            let is_shown_there = |holder: &Item| holder.local.as_ref().and_then(|local| local.place.as_ref()) == Some(place);
            let is_agreed_there = |holder: &Item| holder.synced_place.as_ref() == Some(place);
            let keeper = holders.iter().position(is_shown_there).or_else(|| holders.iter().position(is_agreed_there)).unwrap_or(0);
            (0..holders.len()).filter(|at| *at != keeper).collect()
        }
        NameRule::Unique(_) => {
            let is_given_up = |at: usize| {
                let holder = &holders[at];
                let is_held_before = |other: &Item| !other.is_web_link() || (holder.duplicate_number.is_some() && other.duplicate_number.is_none());
                holder.is_web_link() && holders.iter().enumerate().any(|(other_at, other)| other_at != at && is_held_before(other))
            };
            (0..holders.len()).filter(|at| is_given_up(*at)).collect()
        }
    }
}
