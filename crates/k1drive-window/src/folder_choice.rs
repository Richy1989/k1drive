//! Whether a folder picked can be an account's folder: [`check`], and why not in the window's
//! words ([`refusal`]).

use std::path::Path;

use crate::folder_text;

/// What a folder picked is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderCheck {
    /// An empty directory: it can be the account's folder.
    Free,
    /// Not there, or not to be looked at: the daemon makes no folder, and would refuse it after
    /// the folder an account leaves was forgotten.
    Missing,
    /// Something is in it, or it is a file or a link, not a directory.
    NotEmpty,
    /// It is another account's folder.
    AnotherAccountsFolder,
    /// It is inside another account's folder.
    InsideAnotherAccountsFolder,
    /// It is the folder the account has now, which it is to leave.
    ItsOwnFolder,
    /// It is inside the folder the account has now.
    InsideItsOwnFolder,
}

/// `path` without `.`, `..`, doubled and trailing slashes, as Qt's `QDir::cleanPath` writes it.
pub fn clean(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|last| *last != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            part => parts.push(part),
        }
    }
    let joined = parts.join("/");
    match (absolute, joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".to_owned(),
        (false, false) => joined,
    }
}

/// What `path` is, against the folder the account leaves for it (`own`) and the folders other
/// accounts have (`taken`).
pub fn check(path: &str, own: Option<&str>, taken: &[String]) -> FolderCheck {
    let folder = clean(path);
    if let Some(own) = own {
        match within(&folder, own) {
            Some(true) => return FolderCheck::ItsOwnFolder,
            Some(false) => return FolderCheck::InsideItsOwnFolder,
            None => {}
        }
    }
    for other in taken {
        match within(&folder, other) {
            Some(true) => return FolderCheck::AnotherAccountsFolder,
            Some(false) => return FolderCheck::InsideAnotherAccountsFolder,
            None => {}
        }
    }
    let path = Path::new(&folder);
    let Ok(metadata) = path.symlink_metadata() else { return FolderCheck::Missing };
    if !metadata.is_dir() {
        return FolderCheck::NotEmpty;
    }
    match path.read_dir().map(|mut entries| entries.next().is_none()) {
        Ok(true) => FolderCheck::Free,
        _ => FolderCheck::NotEmpty,
    }
}

/// Whether `folder`, cleaned, is `other` (`Some(true)`) or inside it (`Some(false)`).
fn within(folder: &str, other: &str) -> Option<bool> {
    let other = clean(other);
    if folder == other {
        return Some(true);
    }
    folder.starts_with(&format!("{}/", other.trim_end_matches('/'))).then_some(false)
}

/// What the window says of a folder picked or typed that cannot be the account's folder: what to
/// choose instead, first, as the title of its message, and what is wrong with this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRefusal {
    pub title: &'static str,
    pub reason: String,
}

/// What the window says of `path`, which is `check`; `None` for a folder that can be the
/// account's. Every refusal is answered the same way, by choosing another folder: the window's
/// own message offers it, or the field it was typed in.
pub fn refusal(check: FolderCheck, path: &str, home: &str) -> Option<FolderRefusal> {
    let folder = folder_text::text(path, home);
    let (title, reason) = match check {
        FolderCheck::Free => return None,
        FolderCheck::Missing => ("Choose Another Folder", format!("There is no folder {folder}.")),
        FolderCheck::NotEmpty => ("Choose an Empty Folder", format!("{folder} is not empty. Hidden files count too.")),
        FolderCheck::AnotherAccountsFolder => ("Choose Another Folder", format!("{folder} is already the folder of another account.")),
        FolderCheck::InsideAnotherAccountsFolder => ("Choose Another Folder", format!("{folder} is inside the folder of another account.")),
        FolderCheck::ItsOwnFolder => ("Choose Another Folder", format!("{folder} is already this account's folder.")),
        FolderCheck::InsideItsOwnFolder => ("Choose Another Folder", format!("{folder} is inside this account's folder.")),
    };
    Some(FolderRefusal { title, reason })
}

#[cfg(test)]
mod tests;
