//! The duplicate number: the number the folder shows a second item of one name in a
//! directory of the cloud under, where the cloud holds any number of items under one name
//! (`NameRule::NotUnique`, `docs/design/google-drive.md` §6.2).
//!
//! **State owned:** none; the number of a row is `items.duplicate_number`, beside the cloud
//! name it is shown in (`items.cloud_name` holds the name as the folder shows it, number and
//! all), and is written by the writers of a cloud name alone
//! ([`item_store`](crate::item_store)'s `item_row` and `cloud_versions`).
//!
//! **Answers for:** how a name is shown with a number ([`show_with_number`]); whether a
//! row keeps its number when the cloud names it again ([`keep_number`]): while the cloud's
//! name stays, so a path does not change under the person when the other item goes, and not
//! once it changed; and which number an item is given: the first from 2 whose shown name is
//! free in the directory ([`find_free_number`]).
//!
//! **Tested without the rest:**
// test: a_number_stands_before_the_last_dot_and_before_a_web_links_extension
// test: a_name_too_long_for_its_number_is_cut_between_two_letters
// test: a_row_keeps_its_number_while_the_clouds_name_stays_and_loses_it_when_it_changes
// test: the_number_given_is_the_first_whose_name_is_free

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};

use konedrive_fs::directory_entry_name::NAME_MAX;

/// The first number an item is shown under: the first holder of a name is shown as it is.
pub(crate) const FIRST_NUMBER: u32 = 2;

/// How many numbers are tried for one item before it is left as it is, the plan then waiting
/// for a listing that names one of them otherwise.
const NUMBER_TRIES: u32 = 1000;

/// `name` as the folder shows it under `number`: ` (number)` before the web link extension
/// `extension` the name ends with, and before the last dot of what stands before it, as a
/// conflict copy's mark is (`Report (2).docx`, `.bashrc (2)`, `Budget (2).gsheet.html`).
/// What stands before the mark is cut, between two letters, so that the name is that of a
/// directory entry. Pure.
pub(crate) fn show_with_number(name: &OsStr, extension: Option<&str>, number: u32) -> OsString {
    let name = name.as_bytes();
    let extension = extension.map(str::as_bytes).filter(|extension| name.len() > extension.len() && name.ends_with(extension)).unwrap_or_default();
    let (before_extension, extension) = name.split_at(name.len() - extension.len());
    let (stem, last_part) = match before_extension.iter().rposition(|byte| *byte == b'.') {
        Some(dot) if dot > 0 => before_extension.split_at(dot),
        _ => (before_extension, &[][..]),
    };
    let mark = format!(" ({number})");
    let mut kept = stem.len().min(NAME_MAX.saturating_sub(mark.len() + last_part.len() + extension.len()));
    // Not inside a letter of UTF-8: its later bytes begin with the bits 10.
    while kept > 0 && kept < stem.len() && stem[kept] & 0b1100_0000 == 0b1000_0000 {
        kept -= 1;
    }
    OsString::from_vec([&stem[..kept], mark.as_bytes(), last_part, extension].concat())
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
