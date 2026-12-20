use k1drive_dbus::{Refusal, RefusalValues};
use k1drive_text::CloudService;

mod account;
mod folder;

#[cfg(test)]
pub use account::{account_refusal_text, dev_refusal_text};
pub use account::{explain_account_error, explain_dev_error, AccountAction};

/// The `sync` subcommand a refusal answered, with the path it named — the
/// context a refusal needs to be explained in terms of *this* user's file.
#[derive(Debug, Clone, Copy)]
pub enum SyncAction<'a> {
    Register(&'a str),
    Forget,
    Hydrate(&'a str),
    Dehydrate(&'a str),
    Refresh,
    Skipped,
    Activity,
    Conflicts,
    Dismiss(&'a str),
    /// `sync delete-removed`, `restore-removed`, with the shared folder's path.
    AnswerRemovals(&'a str),
    FreeUpSpace,
    /// The path the refusal names ([`RefusalValues::path`]), or the paths given, joined with
    /// ", " ([`Context::several`] says when they are several).
    Pin(&'a str),
    /// As [`SyncAction::Pin`].
    Unpin(&'a str),
    /// As [`SyncAction::Pin`].
    Free(&'a str),
    /// `sync open`: `Files.WebUrl`, with the path.
    Open(&'a str),
    /// `sync versions`: `Files.Revisions`, with the path.
    Revisions(&'a str),
    /// `sync restore-version`: `Files.RestoreRevision`, with the path.
    RestoreRevision(&'a str),
    /// `account remove`, with the account's label: `Accounts.Remove` forgets the
    /// folder as `Forget` does, and is refused under the same names.
    Remove(&'a str),
    UploadQueue,
    Pause,
    Resume,
    Ignore,
    /// `sync thumbnails`, `sync free-space`: an account's own sync setting.
    Settings,
    /// `sync anyway`.
    Anyway,
    NotUploaded,
}

impl SyncAction<'_> {
    /// "downloading /path", for the one sentence every refusal without a
    /// name of its own is built from; `service` is the account's.
    fn doing(&self, service: CloudService) -> String {
        match self {
            Self::Register(path) => format!("registering {path}"),
            Self::Forget => "forgetting the sync folder".to_owned(),
            Self::Hydrate(path) => format!("downloading {path}"),
            Self::Dehydrate(path) => format!("freeing up {path}"),
            Self::Refresh => format!("asking {} for changes", service.name()),
            Self::Skipped => "listing what is skipped".to_owned(),
            Self::Activity => "reading what happened".to_owned(),
            Self::Conflicts => "listing the conflicts".to_owned(),
            Self::Dismiss(path) => format!("dismissing the conflict {path}"),
            Self::AnswerRemovals(path) => format!("answering for what was removed in {path}"),
            Self::FreeUpSpace => "freeing up space".to_owned(),
            Self::Pin(paths) => format!("keeping {paths} on this device"),
            Self::Unpin(paths) => format!("no longer keeping {paths} on this device"),
            Self::Free(paths) => format!("freeing up {paths}"),
            Self::Open(path) => format!("opening {path} in {}", service.name()),
            Self::Revisions(path) => format!("reading the versions of {path}"),
            Self::RestoreRevision(path) => format!("restoring a version of {path}"),
            Self::Remove(label) => format!("removing the account {label}"),
            Self::UploadQueue => "listing the changes waiting to upload".to_owned(),
            Self::Pause => "pausing the sync".to_owned(),
            Self::Resume => "resuming the sync".to_owned(),
            Self::Ignore => "changing the ignore list".to_owned(),
            Self::Settings => "changing the sync settings".to_owned(),
            Self::Anyway => "syncing anyway".to_owned(),
            Self::NotUploaded => "listing what is not uploaded".to_owned(),
        }
    }

    fn path(&self) -> &str {
        match self {
            Self::Register(path)
            | Self::Hydrate(path)
            | Self::Dehydrate(path)
            | Self::Dismiss(path)
            | Self::AnswerRemovals(path)
            | Self::Pin(path)
            | Self::Unpin(path)
            | Self::Free(path)
            | Self::Open(path)
            | Self::Revisions(path)
            | Self::RestoreRevision(path) => path,
            Self::Forget
            | Self::Refresh
            | Self::Skipped
            | Self::Activity
            | Self::Conflicts
            | Self::FreeUpSpace
            | Self::Remove(_)
            | Self::UploadQueue
            | Self::Pause
            | Self::Resume
            | Self::Ignore
            | Self::Settings
            | Self::Anyway
            | Self::NotUploaded => "",
        }
    }
}

/// Whether `error` is a call the daemon did not answer within [`ANSWER_LIMIT`](crate::ANSWER_LIMIT):
/// what zbus ends a call with when its connection's limit ran out.
pub fn is_unanswered(error: &zbus::Error) -> bool {
    matches!(error, zbus::Error::InputOutput(io) if io.kind() == std::io::ErrorKind::TimedOut)
}

/// What a command says of a call that [`is_unanswered`].
pub fn unanswered_text() -> String {
    format!("k1drived did not answer within {} seconds", crate::ANSWER_LIMIT.as_secs())
}

/// What a failed call says: the refusal its name names, if it carries a name, and the
/// message — or, of an error with no message, its name; of a call that got no answer,
/// [`unanswered_text`]; of any other error that is no reply, what it says of itself. Every `explain_*` reads an error through this, once.
fn read_error(error: &zbus::Error) -> (Option<Refusal>, String) {
    let detail = match error {
        unanswered if is_unanswered(unanswered) => unanswered_text(),
        zbus::Error::MethodError(_, Some(message), _) => message.clone(),
        zbus::Error::MethodError(name, None, _) => name.to_string(),
        other => other.to_string(),
    };
    (Refusal::from_error(error), detail)
}

/// The daemon's own message of a failed call: empty when it gave none, and of an error that
/// is no reply of the daemon's.
fn message_of(error: &zbus::Error) -> &str {
    match error {
        zbus::Error::MethodError(_, Some(message), _) => message,
        _ => "",
    }
}

/// What the CLI knows of the daemon besides a refusal, read after it: the
/// folder of the account the refusal is about (`Folder.Path`: the chosen
/// account's, or for a path, the folder that holds it), what it shows
/// (`RootSource`), and for a path, every account's folder. Any of them may be
/// empty. The service is the account's, OneDrive when no account is known.
#[derive(Debug, Default, Clone, Copy)]
pub struct Context<'a> {
    pub root: &'a str,
    pub source: &'a str,
    /// Every account's registered folder, for a path command: a path in none
    /// of them is refused `OutsideRoot` before any account sees it.
    pub folders: &'a [String],
    /// How a suggested command names the account ([`command_prefix`](crate::choice::command_prefix)); empty
    /// for plain `k1drivectl`.
    pub prefix: &'a str,
    /// The action's path is several paths joined with ", ", and the refusal
    /// names none of them: a sentence about one file is not said of the list.
    pub several: bool,
    /// The service of the account the refusal is about.
    pub service: CloudService,
}

impl Context<'_> {
    fn prefix(&self) -> &str {
        if self.prefix.is_empty() {
            "k1drivectl"
        } else {
            self.prefix
        }
    }
}

/// What to tell a person when a folder call made for `action` failed.
///
/// Decides by the D-Bus error **name** ([`Refusal`]), never the
/// message: every refusal the folder makes arrives under
/// `k1drive_dbus::ERROR_PREFIX`, and each gets a sentence saying what
/// happened to the user's file and what they can do about it. What the
/// sentence names besides comes from the refusal's values
/// ([`RefusalValues`]): the path it is about, and why.
///
/// The daemon's own message is shown only whole, never cut: where the
/// sentence has a place for the daemon's words, and for anything with no
/// name of its own (`Failed`, or an error from the bus itself), where it is
/// all there is.
///
/// [`Context`] adds what the CLI knows besides: a folder that is not
/// connected yet is told so, a path in no account's folder is told which
/// folders there are.
pub fn explain_sync_error(action: SyncAction<'_>, error: &zbus::Error, context: Context<'_>) -> String {
    let (refusal, detail) = read_error(error);
    let values = RefusalValues::from_error(error);
    let told = folder::Told {
        action,
        detail: &detail,
        message: message_of(error),
        values: &values,
        root: context.root,
        prefix: context.prefix(),
        several: context.several,
        service: context.service,
    };
    text_in(told, refusal.as_ref(), context)
}

/// [`explain_sync_error`] of a refusal `name` with `message` (none when it is empty) and
/// no values, made here — so a test can make one whose name and message disagree.
#[cfg(test)]
pub fn refusal_text_in(action: SyncAction<'_>, name: Option<&str>, message: &str, context: Context<'_>) -> String {
    refusal_text_with(action, name, message, &RefusalValues::default(), context)
}

/// [`refusal_text_in`], with `values`.
#[cfg(test)]
pub fn refusal_text_with(action: SyncAction<'_>, name: Option<&str>, message: &str, values: &RefusalValues, context: Context<'_>) -> String {
    explain_sync_error(action, &refused(name, message, values), context)
}

/// A failed call as zbus gives it: the error `name` with `message` (none when it is empty)
/// and `values` (left out when there are none), or with no name, an error of zbus's own that
/// says `message`.
#[cfg(test)]
fn refused(name: Option<&str>, message: &str, values: &RefusalValues) -> zbus::Error {
    use zbus::message::Message;
    let Some(name) = name else { return zbus::Error::Failure(message.to_owned()) };
    let call = Message::method_call("/io/github/kartas39/K1Drive/Accounts", "Refused").unwrap().build(&()).unwrap();
    let reply = Message::error(&call.header(), name).unwrap();
    let reply = match (message.is_empty(), values.is_empty()) {
        (true, true) => reply.build(&()).unwrap(),
        (false, true) => reply.build(&(message,)).unwrap(),
        (_, false) => reply.build(&(message, values)).unwrap(),
    };
    zbus::Error::from(reply)
}

/// [`explain_sync_error`]'s decision, on the refusal read.
fn text_in(told: folder::Told<'_>, refusal: Option<&Refusal>, context: Context<'_>) -> String {
    use SyncAction::*;
    let action = told.action;
    let path = action.path();
    let path_command = matches!(action, Hydrate(_) | Dehydrate(_) | Pin(_) | Unpin(_) | Free(_) | Open(_) | Revisions(_) | RestoreRevision(_));
    let name = context.service.name();
    // An account removed while this command ran: its object is gone.
    if refusal.is_some_and(Refusal::is_gone) && !path_command {
        return folder::text(&told, Some(&Refusal::NoAccount));
    }
    // `Files` refuses a path in no account's folder before any account sees it; with no
    // folder at all, that is `NoRoot`'s situation.
    if refusal == Some(&Refusal::OutsideRoot) && path_command && context.root.is_empty() {
        return match context.folders {
            [] => folder::text(&folder::Told { root: "", ..told }, Some(&Refusal::NoRoot)),
            [one] if matches!(action, Open(_)) => format!(
                "{path} is not inside the sync folder ({one}). Only what is inside it, and the folder \
                 itself, has a page in {name}"
            ),
            several if matches!(action, Open(_)) => format!(
                "{path} is not inside any account's sync folder ({}). Only what is inside one, and the \
                 folder itself, has a page in its cloud",
                several.join(", ")
            ),
            [one] if matches!(action, Revisions(_) | RestoreRevision(_)) => {
                format!("{path} is not inside the sync folder ({one}). Only files inside it have versions in {name}")
            }
            several if matches!(action, Revisions(_) | RestoreRevision(_)) => format!(
                "{path} is not inside any account's sync folder ({}). Only files inside one have versions in its cloud",
                several.join(", ")
            ),
            [one] => format!(
                "{path} is not inside the sync folder ({one}). Only what is inside it can be downloaded, \
                 freed up or kept on this device"
            ),
            several => format!(
                "{path} is not inside any account's sync folder ({}). Only what is inside one can be \
                 downloaded, freed up or kept on this device",
                several.join(", ")
            ),
        };
    }
    let text = folder::text(&told, refusal);
    match refusal {
        // A folder that shows the cloud downloads from it; it has no source yet only while it
        // waits to be brought up.
        Some(Refusal::NoSource) if CloudService::from_word(context.source).is_some() => "the folder is not connected yet; try again in a moment".to_owned(),
        _ => text,
    }
}

/// The sentence for `name` refused with `message` and no values, with nothing [`Context`]
/// adds — so it can be tested with a name and a message that disagree.
#[cfg(test)]
pub fn refusal_text(action: SyncAction<'_>, name: Option<&str>, message: &str, root: &str) -> String {
    let error = refused(name, message, &RefusalValues::default());
    let (refusal, detail) = read_error(&error);
    let values = RefusalValues::default();
    let told = folder::Told {
        action,
        detail: &detail,
        message: message_of(&error),
        values: &values,
        root,
        prefix: "k1drivectl",
        several: false,
        service: CloudService::OneDrive,
    };
    folder::text(&told, refusal.as_ref())
}

#[cfg(test)]
mod tests;
