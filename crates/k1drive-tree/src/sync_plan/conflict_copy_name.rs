//! The name of a conflict copy: the name the user's own item is renamed to here when another
//! item has, or takes, the name it had, chosen free on both sides as the cloud compares
//! names (`docs/design/writes.md` §5).

use std::ffi::{OsStr, OsString};

use crate::duplicate_number::add_mark;

/// How many names are tried for one conflict copy before the plan says none is free.
const CONFLICT_COPY_NAME_TRIES: u32 = 100;

/// The `attempt`th name of a conflict copy of `name`, counted from 1: this computer's name
/// added before the extension (`Report.docx` → `Report-pc.docx`, `archive.tar.gz` →
/// `archive.tar-pc.gz`, `.bashrc` → `.bashrc-pc`), and from the second attempt its number
/// after it (`Report-pc-2.docx`); of a web link before all of its `web_link_extension`
/// (`Notes.onenote.html` → `Notes-pc.onenote.html`), which the cloud is not sent. What stands
/// before the extension is cut, between two letters, so that the name is that of a directory
/// entry ([`add_mark`]).
pub(crate) fn make_conflict_copy_name(name: &OsStr, web_link_extension: Option<&str>, computer_name: &str, attempt: u32) -> OsString {
    let mark = if attempt <= 1 { format!("-{computer_name}") } else { format!("-{computer_name}-{attempt}") };
    add_mark(name, web_link_extension, &mark)
}

/// The names a conflict copy of `name` is given, in the order they are tried: every attempt
/// of [`make_conflict_copy_name`], [`CONFLICT_COPY_NAME_TRIES`] of them.
///
/// The plan's reading asks it too: the rows of what has such a name in the directory of an
/// item, on either side, are given with the item, up to the first that is free
/// ([`SyncPlanInput`](super::SyncPlanInput), `sync_plan_reading`).
pub(crate) fn list_conflict_copy_names<'a>(name: &'a OsStr, web_link_extension: Option<&'a str>, computer_name: &'a str) -> impl Iterator<Item = OsString> + 'a {
    (1..=CONFLICT_COPY_NAME_TRIES).map(move |attempt| make_conflict_copy_name(name, web_link_extension, computer_name, attempt))
}

/// The first conflict copy's name of `name` that `is_taken` does not say is taken, as
/// the cloud compares names; `None` when [`CONFLICT_COPY_NAME_TRIES`] names are all taken.
pub(crate) fn find_free_conflict_copy_name(name: &OsStr, web_link_extension: Option<&str>, computer_name: &str, is_taken: impl Fn(&OsStr) -> bool) -> Option<OsString> {
    list_conflict_copy_names(name, web_link_extension, computer_name).find(|candidate| !is_taken(candidate))
}

#[cfg(test)]
mod tests;
