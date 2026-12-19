//! The duplicate number: the number the folder shows a second item of one name in a
//! directory of the cloud under, where the cloud holds any number of items under one name
//! (`NameRule::NotUnique`, `docs/design/google-drive.md` §6.2).
//!
//! **State owned:** none; the number of a row is `items.duplicate_number`, beside the cloud
//! name it is shown in (`items.cloud_name` holds the name as the folder shows it, number and
//! all), and is written by the writers of a cloud name alone
//! ([`item_store`](crate::item_store)'s `item_row` and `cloud_versions`).
//!
//! **Answers for:** how a name is shown with a number ([`show_with_number`]); the name a row is
//! shown under a number from ([`cloud_name_before_number`]), and the one the cloud itself has
//! it under ([`name_in_cloud`]); whether a row keeps its number when the cloud names it again
//! ([`keep_number`]): while the cloud's name stays, so a path does not change under the person
//! when the other item goes, and not once it changed; and which number an item is given: the
//! first from 2 whose shown name is free in the directory ([`find_free_number`]). And where a
//! mark stands in a name, a number's and a conflict copy's alike ([`add_mark`]).
//!
//! **Tested without the rest:**
// test: a_number_stands_before_the_last_dot_and_before_a_web_links_extension
// test: the_name_before_a_number_is_the_name_it_was_shown_from
// test: the_name_in_the_cloud_has_neither_the_number_nor_a_web_links_extension
// test: a_name_too_long_for_its_number_is_cut_between_two_letters
// test: a_row_keeps_its_number_while_the_clouds_name_stays_and_loses_it_when_it_changes
// test: the_number_given_is_the_first_whose_name_is_free

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};

use k1drive_cloud::web_link::strip_extension;
use k1drive_fs::directory_entry_name::NAME_MAX;

use crate::model::Item;

/// The first number an item is shown under: the first holder of a name is shown as it is.
pub(crate) const FIRST_NUMBER: u32 = 2;

/// How many numbers are tried for one item before it is left as it is, the plan then waiting
/// for a listing that names one of them otherwise.
const NUMBER_TRIES: u32 = 1000;

/// `name` as the folder shows it under `number`: with the mark ` (number)` ([`add_mark`]:
/// `Report (2).docx`, `.bashrc (2)`, `Budget (2).gsheet.html`). Pure.
pub(crate) fn show_with_number(name: &OsStr, extension: Option<&str>, number: u32) -> OsString {
    add_mark(name, extension, &format!(" ({number})"))
}

/// `name` with `mark` before the web link extension `extension` the name ends with, and before
/// the last dot of what stands before it. What stands before the mark is cut, between two
/// letters, so that the name is that of a directory entry; a part after the last dot so long
/// that nothing would be left before the mark is cut with it, the mark then after it. Pure.
pub(crate) fn add_mark(name: &OsStr, extension: Option<&str>, mark: &str) -> OsString {
    let (stem, last_part, extension) = split_at_mark(name, extension);
    let room = NAME_MAX.saturating_sub(mark.len() + extension.len());
    let (stem, last_part) = match last_part.len() < room {
        true => (stem, last_part),
        false => (&name.as_bytes()[..stem.len() + last_part.len()], &[][..]),
    };
    let mut kept = stem.len().min(room - last_part.len());
    // Not inside a letter of UTF-8: its later bytes begin with the bits 10.
    while kept > 0 && kept < stem.len() && stem[kept] & 0b1100_0000 == 0b1000_0000 {
        kept -= 1;
    }
    OsString::from_vec([&stem[..kept], mark.as_bytes(), last_part, extension].concat())
}

/// `name` in three, where [`add_mark`] puts a mark: what stands before it, the last
/// part from the last dot, and the web link extension `extension` the name ends with. Pure.
fn split_at_mark<'a>(name: &'a OsStr, extension: Option<&str>) -> (&'a [u8], &'a [u8], &'a [u8]) {
    let name = name.as_bytes();
    let extension = extension.map(str::as_bytes).filter(|extension| name.len() > extension.len() && name.ends_with(extension)).unwrap_or_default();
    let (before_extension, extension) = name.split_at(name.len() - extension.len());
    let (stem, last_part) = match before_extension.iter().rposition(|byte| *byte == b'.') {
        Some(dot) if dot > 0 => before_extension.split_at(dot),
        _ => (before_extension, &[][..]),
    };
    (stem, last_part, extension)
}

/// The name `shown` is shown under `number` from: `shown` without the mark ` (number)`
/// [`show_with_number`] put in it, and `shown` itself where the mark is not there. Of a name
/// cut for its mark, what was kept of it, the mark being after its last part where that was
/// cut. Pure.
fn name_before_number(shown: &OsStr, extension: Option<&str>, number: u32) -> OsString {
    let (stem, last_part, extension) = split_at_mark(shown, extension);
    let mark = format!(" ({number})");
    match (stem.strip_suffix(mark.as_bytes()), last_part.strip_suffix(mark.as_bytes())) {
        (Some(kept), _) => OsString::from_vec([kept, last_part, extension].concat()),
        (None, Some(kept)) => OsString::from_vec([stem, kept, extension].concat()),
        (None, None) => shown.to_owned(),
    }
}

/// The name the cloud has `row`'s item under in its directory, as the folder shows it but under
/// no number: the cloud's version's name without the mark of the row's number, with the web
/// link extension of a web link. What a number is chosen from. `None` for a row the cloud has no
/// place of. Pure.
pub(crate) fn cloud_name_before_number(row: &Item) -> Option<OsString> {
    let shown = &row.cloud.as_ref()?.place.as_ref()?.name;
    Some(match row.duplicate_number {
        Some(number) => name_before_number(shown, row.cloud_web_link_extension.as_deref(), number),
        None => shown.clone(),
    })
}

/// The name the cloud itself has `row`'s item under: without the number the folder shows it
/// under, and a web link's without its extension. What a move that sends no name leaves, and
/// what another item cannot be named where names are unique. `None` for a row the cloud has no
/// place of. Pure.
pub fn name_in_cloud(row: &Item) -> Option<OsString> {
    let name = cloud_name_before_number(row)?;
    let extension = row.cloud_web_link_extension.as_deref().unwrap_or_default();
    Some(name.to_str().map_or_else(|| name.clone(), |name| strip_extension(name, extension).into()))
}

/// The number a row keeps when the cloud names its item `name` from now on: the one it had
/// (`number`, in the name it was shown under, `shown`) while the cloud's name is the one it
/// was given for, and none once the cloud names it otherwise. Pure.
pub(crate) fn keep_number(shown: Option<&OsStr>, number: Option<u32>, name: &OsStr, extension: Option<&str>) -> Option<u32> {
    let number = number?;
    (shown? == show_with_number(name, extension, number)).then_some(number)
}

/// The first number from [`FIRST_NUMBER`] under which `name` is shown under a name
/// `is_taken` does not say is taken; `None` when [`NUMBER_TRIES`] are all taken. Pure.
pub(crate) fn find_free_number(name: &OsStr, extension: Option<&str>, is_taken: impl Fn(&OsStr) -> bool) -> Option<u32> {
    (FIRST_NUMBER..FIRST_NUMBER + NUMBER_TRIES).find(|number| !is_taken(&show_with_number(name, extension, *number)))
}

#[cfg(test)]
mod tests;
