//! What the service's answer to a folder picked or typed for an account means in the window
//! ([`answer`]), in the window's words. The window looks at no folder itself: whether one can
//! be the account's is the service's to say (`docs/design/accounts.md` §7.1), and the window
//! says the refusal by its name, as `k1drivectl` does.

use k1drive_dbus::Refusal;

use crate::account_connection::CallError;
use crate::folder_text;

/// What the window says of a folder picked or typed that cannot be the account's folder: what to
/// choose instead, first, as the title of its message, and what is wrong with this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRefusal {
    pub title: &'static str,
    pub reason: String,
}

/// The service's answer to `Folder.Register`, as the window takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderAnswer {
    /// The folder is the account's now.
    Taken,
    /// The folder cannot be the account's: said where it was picked or typed, which offers
    /// another.
    Refused(FolderRefusal),
    /// Not about the folder: the account's error line says it.
    Failed(String),
}

/// What `answer`, the service's answer to registering `folder`, means; `home` writes the folder
/// from `~`. A refusal about the folder is said by its name, as `k1drivectl` says it; any other
/// is the account's error line, in the service's words whole. Pure.
pub fn answer(answer: &Result<(), CallError>, folder: &str, home: &str) -> FolderAnswer {
    let Err(error) = answer else { return FolderAnswer::Taken };
    let folder = folder_text::text(folder, home);
    let refused = |title, reason| FolderAnswer::Refused(FolderRefusal { title, reason });
    match Refusal::parse(&error.name) {
        Refusal::NotEmpty => refused("Choose an Empty Folder", format!("{folder} is not empty. Hidden files count too.")),
        Refusal::ForeignFolder => refused("Choose an Empty Folder", format!("{folder} holds the files of another account's folder.")),
        Refusal::Overlaps => refused("Choose Another Folder", format!("{folder} is used by another account.")),
        Refusal::Unsupported => {
            let why = error.values.why.as_deref().unwrap_or(&error.message);
            refused("Choose Another Folder", format!("{folder} cannot be used as this account's folder: {why}."))
        }
        // A path that does not start at `/`: only a typed one can be.
        Refusal::InvalidArgs => refused("Type a Full Path", "Type the folder's full path, from / or ~.".to_owned()),
        Refusal::NotSignedIn => FolderAnswer::Failed("Sign in first, then choose the folder.".to_owned()),
        // Another client gave the account a folder meanwhile (`AlreadyRegistered`), no folder
        // to leave, the service's own failure, a name this window does not know, or an error
        // with no name: the service's words.
        _ => FolderAnswer::Failed(error.message.clone()),
    }
}

#[cfg(test)]
mod tests;
