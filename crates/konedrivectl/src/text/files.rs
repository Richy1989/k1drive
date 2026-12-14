use konedrive_dbus::rows::{Conflict, FileRevision, Freed, FreedSpace};
use konedrive_dbus::Refusal;

use super::formats::{human_bytes, local_time};

/// What each `Skipped()` reason means to the person whose file it is: the
/// catalogue's sentence (`konedrive-text`), which the window shows too.
pub fn skip_reason_text(reason: &str) -> &'static str {
    konedrive_text::skipped::text(reason)
}

/// What `Skipped()` says keeps an item on this computer that the folder
/// cannot hold any more (`waits`, as sent); `None` for an item that is not
/// here. The catalogue's sentences (`konedrive-text`), which the window
/// shows too.
pub fn still_here_text(waits: &str) -> Option<String> {
    konedrive_text::waits::text(waits)
}

/// Where an item `Skipped()` lists still is on this computer. The same
/// sentence as the window's.
pub fn where_here_text(here: &str) -> String {
    format!("It is at {here}.")
}

/// `sync conflicts`: each file changed here and in OneDrive, the copy kept of the local
/// version beside it, and when.
pub fn conflicts_text(conflicts: &[Conflict]) -> String {
    if conflicts.is_empty() {
        return "No conflicts.\n".to_owned();
    }
    let mut out = String::new();
    for Conflict { at, original, kept, .. } in conflicts {
        out.push_str(&format!("{original}\n    changed here and in OneDrive: yours is kept beside it as {kept}, {}\n", local_time(*at)));
    }
    out
}

/// `sync free-up-space`: "Freed N files (X)."
pub fn free_up_text(freed: &FreedSpace) -> String {
    let FreedSpace { files, bytes } = *freed;
    if files == 0 {
        return "Nothing was downloaded, so there was nothing to free up.".to_owned();
    }
    format!("Freed {files} {} ({}).", if files == 1 { "file" } else { "files" }, human_bytes(bytes))
}

/// `sync versions`: a file's revisions, newest first, one a line in aligned columns; the
/// first is its current content, and is marked so. What OneDrive did not say is "—"; a
/// name is printed on its line whatever it holds. A revision is what OneDrive, and every
/// text here, calls a version: `version` names a version of an item in the store.
pub fn revisions_text(revisions: &[FileRevision]) -> String {
    if revisions.is_empty() {
        return "OneDrive keeps no versions of this file.\n".to_owned();
    }
    const MISSING: &str = "—";
    let one_line = |name: &str| name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>();
    let mut rows = vec![["Version".to_owned(), "Modified".to_owned(), "Modified by".to_owned(), "Bytes".to_owned(), String::new()]];
    for (at, FileRevision { id, modified_at, modified_by, size }) in revisions.iter().enumerate() {
        rows.push([
            one_line(id),
            if *modified_at == 0 { MISSING.to_owned() } else { local_time(*modified_at) },
            if modified_by.is_empty() { MISSING.to_owned() } else { one_line(modified_by) },
            if *size < 0 { MISSING.to_owned() } else { size.to_string() },
            if at == 0 { "current".to_owned() } else { String::new() },
        ]);
    }
    let width = |column: usize| rows.iter().map(|row| row[column].chars().count()).max().unwrap_or(0);
    let widths = [width(0), width(1), width(2), width(3)];
    let mut out = String::new();
    for row in &rows {
        let mut line = String::new();
        for (column, cell) in row.iter().enumerate().take(3) {
            line.push_str(&format!("{cell:<0$}  ", widths[column]));
        }
        line.push_str(&format!("{:>1$}  {2}", row[3], widths[3], row[4]));
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// What `sync restore-version` was given against the revisions the file has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevisionChoice {
    /// An earlier revision: it is restored, once the question is answered.
    Earlier,
    /// The first: the file's content already.
    Current,
    /// None of them: the command line has to change.
    NotListed,
}

/// Whether `id` names one of `revisions` (newest first), and which. Pure.
pub fn decide_revision_choice(revisions: &[FileRevision], id: &str) -> RevisionChoice {
    match revisions.iter().position(|revision| revision.id == id) {
        Some(0) => RevisionChoice::Current,
        Some(_) => RevisionChoice::Earlier,
        None => RevisionChoice::NotListed,
    }
}

/// `sync restore-version` of an id that is no revision of the file, or of its current one.
pub fn revision_choice_text(choice: RevisionChoice, path: &str, id: &str) -> Option<String> {
    match choice {
        RevisionChoice::Earlier => None,
        RevisionChoice::Current => Some(format!("version {id} is the current content of {path} already, so there is nothing to restore")),
        RevisionChoice::NotListed => {
            Some(format!("{path} has no version {id} in OneDrive. `konedrivectl sync versions` with the file lists those it has"))
        }
    }
}

/// The question `sync restore-version` asks before it restores.
pub fn restore_question(path: &str, id: &str) -> String {
    format!("Make version {id} the current content of {path} in OneDrive? The current content stays among its versions. [y/N] ")
}

/// `sync restore-version`, done.
pub fn restored_text(path: &str, id: &str) -> String {
    format!("Version {id} is now the current content of {path} in OneDrive. The file here follows at the next sync.")
}

/// `sync hydrate`, done.
pub const DOWNLOADED: &str = "Downloaded.";

/// `sync dehydrate`, done.
pub const FREED_UP: &str = "Freed up: it takes no space on this computer.";

/// How a suggested command starts when the accounts could not be read to name one.
pub const PLAIN_PREFIX: &str = "konedrivectl";

/// After a path command did what it was asked: the folders could not be read (`error` says
/// why), so the account of a suggested command is not named and whether a folder needs
/// attention was not checked.
pub fn folders_unread_text(error: &str) -> String {
    format!("done, but the sync folders could not be read afterwards, so whether one needs attention was not checked: {error}")
}

/// `sync pin`: that the paths are kept on this device, and how many of their
/// files are downloading now.
pub fn pin_text(queued: u32, prefix: &str) -> String {
    match queued {
        0 => "Kept on this device. Everything in it is here already.".to_owned(),
        1 => format!("Kept on this device. 1 file is downloading (`{prefix} sync transfers`)."),
        n => format!("Kept on this device. {n} files are downloading (`{prefix} sync transfers`)."),
    }
}

/// The path a `NotAllowed` refusal is about: the daemon says exactly
/// `<path> is pinned: unpin it first`.
pub(crate) fn pinned_path(detail: &str) -> Option<&str> {
    detail.strip_suffix(" is pinned: unpin it first")
}

/// The one path a `NotAllowed` or `NotUploaded` refusal of a call on several
/// is about. `None` for any other error.
pub fn refused_path(error: &zbus::Error) -> Option<&str> {
    let zbus::Error::MethodError(name, Some(detail), _) = error else { return None };
    refused_path_of(name.as_str(), detail)
}

/// [`refused_path`], on the error's name and message.
fn refused_path_of<'a>(name: &str, detail: &'a str) -> Option<&'a str> {
    match Refusal::parse(name) {
        Refusal::NotAllowed => pinned_path(detail),
        // "<path> is not uploaded yet, so freeing it up would lose …"
        Refusal::NotUploaded => detail.split_once(" is not uploaded yet").map(|(path, _)| path),
        _ => None,
    }
}

/// `sync unpin`: how many pins came off; the files stay.
pub fn unpin_text(unpinned: u32) -> String {
    match unpinned {
        0 => "Nothing here was kept on this device, so nothing changed.".to_owned(),
        1 => "No longer kept on this device. What is downloaded stays; `konedrivectl sync free` frees it.".to_owned(),
        n => format!(
            "{n} items are no longer kept on this device. What is downloaded stays; `konedrivectl sync free` frees it."
        ),
    }
}

/// The keys of `Files.Menu`'s answer, in the order `sync menu` prints them.
const MENU_KEYS: [&str; 7] = ["paths", "always-keep", "free-up", "free-up-why", "open-online", "open-online-path", "revision-history"];

/// `sync menu`: the answer of `Files.Menu`, one line per key, `key: value`. A list is
/// its entries, each quoted, with a space between; an empty value leaves the line at
/// the key. A key this build does not know is printed after the others.
pub fn menu_text(answer: &std::collections::HashMap<String, zbus::zvariant::OwnedValue>) -> String {
    use zbus::zvariant::Value;
    fn shown(value: &Value<'_>) -> String {
        match value {
            Value::Str(text) => text.to_string(),
            Value::Array(entries) => entries
                .iter()
                .map(|entry| match entry {
                    Value::Str(text) => format!("{:?}", text.as_str()),
                    other => shown(other),
                })
                .collect::<Vec<_>>()
                .join(" "),
            other => format!("{other:?}"),
        }
    }
    let mut unknown: Vec<&str> = answer.keys().map(String::as_str).filter(|key| !MENU_KEYS.contains(key)).collect();
    unknown.sort_unstable();
    let mut out = String::new();
    for key in MENU_KEYS.into_iter().chain(unknown) {
        if let Some(value) = answer.get(key) {
            out.push_str(format!("{key}: {}", shown(value)).trim_end());
            out.push('\n');
        }
    }
    out
}

/// `sync free`: what was freed, and the downloaded files left as they are: being
/// downloaded, open for writing, or changed here and not uploaded yet.
pub fn free_text(freed: &Freed) -> String {
    let Freed { files, bytes, pinned } = *freed;
    if files == 0 && pinned == 0 {
        return "Nothing here was downloaded, so there was nothing to free up.".to_owned();
    }
    let mut out = if files == 0 {
        "Nothing was freed up.".to_owned()
    } else {
        format!("Freed {files} {} ({}).", if files == 1 { "file" } else { "files" }, human_bytes(bytes))
    };
    if pinned > 0 {
        let were = if pinned == 1 { "file was" } else { "files were" };
        out.push_str(&format!(" {pinned} {were} kept on this device: being downloaded, open for writing, or changed here and not uploaded yet."));
    }
    out
}

#[cfg(test)]
mod tests;
