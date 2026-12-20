//! A file that was not kept on this device, unpinned, freed up, opened in
//! its cloud, or whose revisions were not read or not restored: the sentence of
//! every [`Operation`] for every name a call is
//! refused under (`k1drive-dbus`'s [`Refusal`]), and what the Dolphin
//! plugin says of a call the daemon never answered.
//!
//! The places of a sentence: `{file}` (the file's name in the plugin, the
//! path on the command line), `{detail}` (the daemon's message), `{service}`
//! (the name of the service of the file's account), and on the
//! command line `{prefix}` (how a command for this account begins) and
//! `{folder}` (` (/the/folder)`, or nothing when it is not known). The
//! plugin's own sentences have `{was not}` ([`WAS_NOT`]) and `{count}` too.
//!
//! A sentence with `{file}` is about one file. `sync pin`, `unpin` and `free`
//! take several paths, and a refusal may name none of them: the command line
//! then says the list form ([`RefusalText::several`], [`FAILED_SEVERAL`]),
//! with `{files}` for the paths as they were given, in no quotes.

use k1drive_dbus::Refusal;

use crate::Sentence::{Desktop, Each, Same};
use crate::{fill, Client, Sentence};

/// What was asked for a file: an entry of Dolphin's menu or of the list one
/// opens, and the `sync` command that does the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    /// "Always keep on this device", checked; `sync pin`.
    Keep,
    /// "Always keep on this device", unchecked; `sync unpin`.
    Unpin,
    /// "Free up space"; `sync free`.
    FreeUp,
    /// "Open in …", the item's page in its cloud; `sync open`.
    OpenOnline,
    /// "Version History…", the list of a file's revisions; `sync versions`. A revision is what
    /// OneDrive, and every sentence here, calls a version: `version` names a version of an
    /// item in the store.
    RevisionHistory,
    /// "Restore" in that list; `sync restore-version`.
    RestoreRevision,
}

impl Operation {
    pub const ALL: [Operation; 6] = [Self::Keep, Self::Unpin, Self::FreeUp, Self::OpenOnline, Self::RevisionHistory, Self::RestoreRevision];
}

/// One of something for each [`Operation`].
#[derive(Debug, Clone, Copy)]
pub struct ByOperation<T> {
    pub keep: T,
    pub unpin: T,
    pub free_up: T,
    pub open_online: T,
    pub revision_history: T,
    pub restore_revision: T,
}

impl<T: Copy> ByOperation<T> {
    pub const fn every(one: T) -> Self {
        Self { keep: one, unpin: one, free_up: one, open_online: one, revision_history: one, restore_revision: one }
    }

    /// The same, with `revision_history` and `restore_revision` for the two operations on
    /// a file's revisions.
    pub const fn with_revisions(self, revision_history: T, restore_revision: T) -> Self {
        Self { revision_history, restore_revision, ..self }
    }

    pub const fn of(&self, operation: Operation) -> T {
        match operation {
            Operation::Keep => self.keep,
            Operation::Unpin => self.unpin,
            Operation::FreeUp => self.free_up,
            Operation::OpenOnline => self.open_online,
            Operation::RevisionHistory => self.revision_history,
            Operation::RestoreRevision => self.restore_revision,
        }
    }
}

impl<T> ByOperation<T> {
    pub fn map<U>(&self, f: impl Fn(&T) -> U) -> ByOperation<U> {
        ByOperation {
            keep: f(&self.keep),
            unpin: f(&self.unpin),
            free_up: f(&self.free_up),
            open_online: f(&self.open_online),
            revision_history: f(&self.revision_history),
            restore_revision: f(&self.restore_revision),
        }
    }
}

impl<T> ByOperation<Option<T>> {
    pub fn of_ref(&self, operation: Operation) -> Option<&T> {
        match operation {
            Operation::Keep => self.keep.as_ref(),
            Operation::Unpin => self.unpin.as_ref(),
            Operation::FreeUp => self.free_up.as_ref(),
            Operation::OpenOnline => self.open_online.as_ref(),
            Operation::RevisionHistory => self.revision_history.as_ref(),
            Operation::RestoreRevision => self.restore_revision.as_ref(),
        }
    }
}

/// The words of one refusal.
#[derive(Debug, Clone)]
pub struct RefusalText {
    pub refusal: Refusal,
    /// The sentence for each operation. `None`: it has none of its own, and
    /// is told as any failure ([`FAILED`]) — on the command line, after its
    /// own table of folder commands had nothing either.
    pub sentence: ByOperation<Option<Sentence>>,
    /// Said instead, whatever the operation, when the daemon gave no message.
    pub without_detail: Option<&'static str>,
    /// The command line's alone: what it says when the operation was asked of
    /// several paths and the refusal names none of them. `None`: the sentence
    /// above has no file in quotes, and is said of the list too.
    pub several: ByOperation<Option<&'static str>>,
}

/// No list form.
const OF_ONE: ByOperation<Option<&str>> = ByOperation::every(None);

/// The list form of the operations that take several paths; "Open in …" and
/// the operations on a file's revisions take one.
const fn listed(keep: &'static str, unpin: &'static str, free_up: &'static str) -> ByOperation<Option<&'static str>> {
    ByOperation { keep: Some(keep), unpin: Some(unpin), free_up: Some(free_up), open_online: None, revision_history: None, restore_revision: None }
}

/// A refusal told the same for every operation.
const fn every(refusal: Refusal, sentence: Sentence) -> RefusalText {
    RefusalText { refusal, sentence: ByOperation::every(Some(sentence)), without_detail: None, several: OF_ONE }
}

/// One sentence for the operations on what is kept on this device and its page, with one
/// list form for those that take several paths, and `restore` for a restore of a revision.
const fn kept_and_listed(refusal: Refusal, sentence: Sentence, several: &'static str, restore: Option<Sentence>) -> RefusalText {
    RefusalText {
        refusal,
        sentence: ByOperation::every(Some(sentence)).with_revisions(None, restore),
        without_detail: None,
        several: listed(several, several, several),
    }
}

/// A refusal with a sentence for the operations on a file's revisions alone.
const fn of_revisions(refusal: Refusal, revision_history: Option<Sentence>, restore_revision: Option<Sentence>) -> RefusalText {
    RefusalText { refusal, sentence: ByOperation::every(None).with_revisions(revision_history, restore_revision), without_detail: None, several: OF_ONE }
}

/// A refusal with no sentence of its own for a file operation.
const fn as_failed(refusal: Refusal) -> RefusalText {
    RefusalText { refusal, sentence: ByOperation::every(None), without_detail: None, several: OF_ONE }
}

/// What the command line says of keeping or unpinning a file changed here is
/// what everybody says of freeing it up.
const MODIFIED_FREE: &str =
    "“{file}” was changed here and has not been uploaded, so freeing its space would lose your edits. It was left exactly as it is.";

const MODIFIED_SEVERAL: &str =
    "{files}: one of these was changed here and has not been uploaded, so freeing its space would lose your edits. It was left exactly as it is.";

const NOT_MANAGED_OPEN: &str = "“{file}” is not a {service} file: it is a file of your own in the sync folder, so it has no page in {service}.";

const OUTSIDE: Sentence = Each {
    desktop: "“{file}” is not inside any of K1Drive's folders, so nothing was done with it. Only files and folders inside them can be kept on this device or freed up.",
    command_line: "{file}: only files and folders inside the sync folder{folder} can be kept on this device or freed up — not symbolic links, or anything outside it.",
};

// The plugin shows the daemon's message as it is, with no file name in front:
// the failure may be any path of the call.
const NOT_ALLOWED_KEPT: Sentence = Desktop("Could not change what is kept on this device: {detail}");

const NO_REVISIONS_NOT_MANAGED: Sentence =
    Same("“{file}” is not a {service} file: it is a file of your own in the sync folder, so {service} keeps no versions of it.");

const NO_REVISIONS_OUTSIDE: Sentence = Each {
    desktop: "“{file}” is not inside any of K1Drive's folders, so {service} keeps no versions of it.",
    command_line: "{file}: only files inside the sync folder{folder} have versions in {service} — not symbolic links, or anything outside it.",
};

const NO_REVISIONS_NOT_UPLOADED: Sentence = Each {
    desktop: "“{file}” is not uploaded yet, so {service} keeps no versions of it.",
    command_line: "{file} is not uploaded yet, so {service} keeps no versions of it. It has them once it is uploaded (`{prefix} sync upload-queue`).",
};

const NO_REVISIONS_FOLDER: Sentence = Each {
    desktop: "“{file}” is a folder: {service} keeps versions of files alone.",
    command_line: "{file} is a folder: {service} keeps versions of files alone.",
};

/// Every name of [`Refusal`], in its order.
pub static REFUSALS: [RefusalText; 31] = [
    as_failed(Refusal::NotEmpty),
    // Of a registration alone, which the command line words with the other refusals of one.
    as_failed(Refusal::ForeignFolder),
    // A folder has no revisions; registering one that cannot be used is the command line's.
    of_revisions(Refusal::Unsupported, Some(NO_REVISIONS_FOLDER), Some(NO_REVISIONS_FOLDER)),
    kept_and_listed(
        Refusal::InUse,
        Same("“{file}” is open in another program, so its space cannot be freed right now. Close it there and try again."),
        "{files}: one of these is open in another program, so its space cannot be freed right now. Close it there and try again.",
        Some(Same("“{file}” is open for writing in another program, so nothing was restored. Close it there and try again.")),
    ),
    // The command line says how to register a folder, as for any of its commands.
    every(Refusal::NoRoot, Desktop("The folder holding “{file}” is no longer registered with K1Drive, so nothing was done with it.")),
    RefusalText {
        refusal: Refusal::NotManaged,
        sentence: ByOperation {
            keep: Some(Same("“{file}” is not a {service} file: it is a file of your own in the sync folder, so there is nothing for K1Drive to keep downloaded.")),
            unpin: Some(Same("“{file}” is not a {service} file: it is a file of your own in the sync folder, so it was never pinned.")),
            free_up: Some(Same(
                "“{file}” is not a {service} file: it is a file of your own in the sync folder, and K1Drive never frees the space of a file it could not download again.",
            )),
            open_online: Some(Same(NOT_MANAGED_OPEN)),
            revision_history: Some(NO_REVISIONS_NOT_MANAGED),
            restore_revision: Some(NO_REVISIONS_NOT_MANAGED),
        },
        without_detail: None,
        several: listed(
            "{files}: one of these is not a {service} file but a file of your own in the sync folder, so there is nothing for K1Drive to keep downloaded.",
            "{files}: one of these is not a {service} file but a file of your own in the sync folder, so it was never pinned.",
            "{files}: one of these is not a {service} file but a file of your own in the sync folder, and K1Drive never frees the space of a file it could not download again.",
        ),
    },
    kept_and_listed(
        Refusal::NotHydrated,
        Same("“{file}” is being downloaded, so its space cannot be freed yet: try again once it is downloaded."),
        "{files}: one of these is being downloaded, so its space cannot be freed yet: try again once it is downloaded.",
        None,
    ),
    RefusalText {
        refusal: Refusal::ModifiedLocally,
        sentence: ByOperation {
            keep: Some(Each {
                desktop: "“{file}” was changed here and has not been uploaded, so downloading it again would overwrite your edits. It was left exactly as it is.",
                command_line: MODIFIED_FREE,
            }),
            unpin: Some(Each {
                desktop: "“{file}” was changed here and has not been uploaded, so it was left exactly as it is.",
                command_line: MODIFIED_FREE,
            }),
            free_up: Some(Same(MODIFIED_FREE)),
            open_online: None,
            revision_history: None,
            restore_revision: Some(Each {
                desktop: "“{file}” was changed here and is not uploaded yet, so nothing was restored. Try again once it is uploaded.",
                command_line: "{file} was changed here and is not uploaded yet, so nothing was restored. Try again once it is uploaded (`{prefix} sync upload-queue` shows what waits).",
            }),
        },
        without_detail: None,
        several: listed(MODIFIED_SEVERAL, MODIFIED_SEVERAL, MODIFIED_SEVERAL),
    },
    RefusalText {
        refusal: Refusal::OutsideRoot,
        sentence: ByOperation {
            keep: Some(OUTSIDE),
            unpin: Some(OUTSIDE),
            free_up: Some(OUTSIDE),
            open_online: Some(Each {
                desktop: "“{file}” is not inside any of K1Drive's folders, so it has no page in {service}.",
                command_line: "{file}: only files and folders inside the sync folder{folder}, and the folder itself, have a page in {service} — not symbolic links, or anything outside it.",
            }),
            revision_history: Some(NO_REVISIONS_OUTSIDE),
            restore_revision: Some(NO_REVISIONS_OUTSIDE),
        },
        without_detail: None,
        several: OF_ONE,
    },
    as_failed(Refusal::AlreadyRegistered),
    RefusalText {
        refusal: Refusal::NotSignedIn,
        sentence: ByOperation {
            keep: None,
            unpin: None,
            free_up: None,
            open_online: Some(Each {
                desktop: "The account is not signed in, so {service} cannot be asked for the page of “{file}”. Sign in and try again.",
                command_line: "The account is not signed in, so {service} cannot be asked for the page of {file}. Sign in with `{prefix} login` and try again.",
            }),
            revision_history: Some(Each {
                desktop: "The account is not signed in, so {service} cannot be asked for the versions of “{file}”. Sign in and try again.",
                command_line: "The account is not signed in, so {service} cannot be asked for the versions of {file}. Sign in with `{prefix} login` and try again.",
            }),
            restore_revision: Some(Each {
                desktop: "The account is not signed in, so nothing was restored. Sign in and try again.",
                command_line: "The account is not signed in, so nothing was restored. Sign in with `{prefix} login` and try again.",
            }),
        },
        without_detail: None,
        several: OF_ONE,
    },
    // Of a download alone.
    RefusalText {
        refusal: Refusal::NoSource,
        sentence: ByOperation::every(Some(Each {
            desktop: "The folder is not connected to {service} yet, so “{file}” cannot be downloaded. Try again in a moment.",
            command_line: "The folder is not connected to {service} yet, so {file} cannot be downloaded. Try again in a moment.",
        }))
        .with_revisions(None, None),
        without_detail: None,
        several: OF_ONE,
    },
    as_failed(Refusal::NoConflict),
    RefusalText {
        refusal: Refusal::NotAllowed,
        sentence: ByOperation {
            keep: Some(NOT_ALLOWED_KEPT),
            unpin: Some(NOT_ALLOWED_KEPT),
            free_up: Some(Desktop("Could not free up space: {detail}")),
            open_online: Some(NOT_ALLOWED_KEPT),
            revision_history: None,
            // In a folder shared with the account that takes no change.
            restore_revision: Some(Each {
                desktop: "“{file}” is in a folder shared with you that takes no change here, so nothing was restored. Status says why.",
                command_line: "{file} is in a folder shared with you that takes no change here, so nothing was restored. `k1drivectl sync state` and that path say why.",
            }),
        },
        without_detail: None,
        several: OF_ONE,
    },
    as_failed(Refusal::Overlaps),
    as_failed(Refusal::NoAccount),
    RefusalText {
        refusal: Refusal::NotUploaded,
        sentence: ByOperation {
            keep: None,
            unpin: None,
            free_up: Some(Each {
                desktop: "“{file}” is not uploaded yet, so freeing it up would lose the changes made here. It was left exactly as it is.",
                command_line: "{file} is not uploaded yet, so freeing up its space would lose the changes made here. It was left as it is; its space can be freed once it is uploaded (`{prefix} sync upload-queue`).",
            }),
            open_online: Some(Each {
                desktop: "“{file}” is not uploaded yet, so it has no page in {service}.",
                command_line: "{file} is not uploaded yet, so it has no page in {service}. It can be opened there once it is uploaded (`{prefix} sync upload-queue`).",
            }),
            revision_history: Some(NO_REVISIONS_NOT_UPLOADED),
            restore_revision: Some(NO_REVISIONS_NOT_UPLOADED),
        },
        without_detail: None,
        several: OF_ONE,
    },
    // "Open in …" asks the cloud each time. The daemon's message is the
    // cause (no network, a locked secret storage, an answer that cannot be read).
    RefusalText {
        refusal: Refusal::Unreachable,
        sentence: ByOperation::every(Some(Same("{service} could not be reached: {detail}"))),
        without_detail: Some("{service} could not be reached."),
        several: OF_ONE,
    },
    as_failed(Refusal::NotUp),
    as_failed(Refusal::Failed),
    as_failed(Refusal::WritesNotAllowed),
    of_revisions(
        Refusal::ModeNotGranted,
        None,
        Some(Each {
            desktop: "The account is read-only, so nothing was restored. Switch it to read-write and try again.",
            command_line: "The account is read-only, so nothing was restored. Switch it to read-write with `{prefix} account mode read-write` and try again.",
        }),
    ),
    of_revisions(
        Refusal::ItemChanged,
        Some(Same("“{file}” is not in {service} any more.")),
        Some(Each {
            desktop: "“{file}” changed in {service} after its versions were read, so nothing was restored. Reload the versions and choose again.",
            // A path command takes no `--account`: the path decides it.
            command_line: "{file} changed in {service} after its versions were read, so nothing was restored. List its versions again with `k1drivectl sync versions` and that path, and choose again.",
        }),
    ),
    of_revisions(
        Refusal::Paused,
        None,
        Some(Each {
            desktop: "Syncing is paused, so nothing was restored. Resume syncing, or choose Sync Anyway when it paused by itself (a metered connection, the battery), and try again.",
            command_line: "Syncing is paused, so nothing was restored. Resume it with `{prefix} sync resume`, or with `{prefix} sync anyway` when it paused by itself (a metered connection, the battery), and try again.",
        }),
    ),
    // A throttled download (`Hydrate`) is told as any failure: the daemon's message says how long.
    of_revisions(
        Refusal::Throttled,
        None,
        Some(Each {
            desktop: "{service} asked K1Drive to wait, so nothing was restored. Try again in a few minutes.",
            command_line: "{file} was not restored: {detail}. Try again after that.",
        }),
    ),
    as_failed(Refusal::InvalidArgs),
    as_failed(Refusal::BusFailed),
    as_failed(Refusal::UnknownObject),
    as_failed(Refusal::UnknownMethod),
    as_failed(Refusal::UnknownInterface),
    as_failed(Refusal::Internal),
];

/// A refusal with no sentence of its own, a name nobody knows, or an error
/// from the bus itself: the daemon's message is all there is, so it is kept
/// whole.
pub const FAILED: ByOperation<&str> = ByOperation {
    keep: "Keeping “{file}” on this device failed: {detail}",
    unpin: "Unpinning “{file}” failed: {detail}",
    free_up: "Freeing up “{file}” failed: {detail}",
    open_online: "Opening “{file}” in {service} failed: {detail}",
    revision_history: "Reading the versions of “{file}” failed: {detail}",
    restore_revision: "Restoring a version of “{file}” failed: {detail}",
};

/// [`FAILED`] on the command line, of several paths none of which the
/// refusal names.
pub const FAILED_SEVERAL: ByOperation<Option<&str>> =
    listed("Keeping {files} on this device failed: {detail}", "Unpinning {files} failed: {detail}", "Freeing up {files} failed: {detail}");

/// "…, so “file” was not {was not}.": how the plugin says a file was not
/// changed, in a sentence that is the same for every operation.
pub const WAS_NOT: ByOperation<&str> = ByOperation {
    keep: "kept on this device",
    unpin: "unpinned",
    free_up: "freed up",
    open_online: "opened in {service}",
    revision_history: "looked up in {service}",
    restore_revision: "restored to an earlier version",
};

/// The plugin's alone: the call never reached a running daemon.
pub const NOT_RUNNING: &str = "K1Drive is not running, so “{file}” was not {was not}. Start it with “systemctl --user start k1drived” and try again.";

/// The plugin's alone: the daemon left the bus while the call waited for it.
pub const STOPPED: ByOperation<&str> = ByOperation {
    keep: "K1Drive stopped before it finished downloading everything of “{file}”. Its emblem shows whether it is fully downloaded yet; if it is not, start K1Drive again (“systemctl --user start k1drived”) and try again.",
    unpin: "K1Drive stopped before it finished unpinning “{file}”. Its emblem shows whether it is still pinned; if it is, start K1Drive again (“systemctl --user start k1drived”) and try again.",
    free_up: "K1Drive stopped before it finished freeing up “{file}”. Its emblem shows whether it still takes space; if it does, start K1Drive again (“systemctl --user start k1drived”) and try again.",
    open_online: "K1Drive stopped before it found the page of “{file}” in {service}. Start K1Drive again (“systemctl --user start k1drived”) and try again.",
    revision_history: "K1Drive stopped before {service} told the versions of “{file}”. Start K1Drive again (“systemctl --user start k1drived”) and try again.",
    restore_revision: "K1Drive stopped before {service} answered the restore of “{file}”, which may have been made all the same. Start K1Drive again (“systemctl --user start k1drived”) and look at its versions.",
};

/// The plugin's alone: the file was not sent, since an earlier call for it
/// has no answer yet.
pub const ALREADY_WAITING: &str = "K1Drive has not yet answered an earlier request for “{file}”, so it was not asked again.";

/// The plugin's alone: the file was not sent, since too many calls wait.
pub const TOO_MANY_WAITING: &str =
    "{count} requests to K1Drive are already waiting for an answer, so “{file}” was not {was not}. Try again once some of them have finished.";

/// The entry of a refusal; `None` for a name this build does not know.
pub fn entry(refusal: &Refusal) -> Option<&'static RefusalText> {
    REFUSALS.iter().find(|entry| entry.refusal == *refusal)
}

/// What a sentence of the command line is filled with.
#[derive(Debug, Clone, Copy, Default)]
pub struct Told<'a> {
    /// The path the refusal is about; for a list form, the paths given.
    pub file: &'a str,
    /// The daemon's message; empty when it gave none.
    pub detail: &'a str,
    /// How a command suggested for this account begins.
    pub prefix: &'a str,
    /// ` (/the/folder)`, or nothing.
    pub folder: &'a str,
    /// The name of the service of the account the path is in.
    pub service: &'a str,
}

impl Told<'_> {
    fn fill(&self, sentence: &str) -> String {
        fill(
            sentence,
            &[("file", self.file), ("files", self.file), ("detail", self.detail), ("prefix", self.prefix), ("folder", self.folder), ("service", self.service)],
        )
    }
}

/// The sentence of `refusal` for `operation`, as `client` says it; `None`
/// where the catalogue has none for this client.
pub fn text(operation: Operation, refusal: &Refusal, client: Client, told: &Told<'_>) -> Option<String> {
    let entry = entry(refusal)?;
    let sentence = entry.sentence.of(operation)?.of(client)?;
    match entry.without_detail {
        Some(bare) if told.detail.is_empty() => Some(told.fill(bare)),
        _ => Some(told.fill(sentence)),
    }
}

/// What the command line says of `refusal` when `operation` was asked of
/// several paths and the refusal names none of them (`told.file` is the
/// paths); `None` where the refusal has no list form.
pub fn text_of_several(operation: Operation, refusal: &Refusal, told: &Told<'_>) -> Option<String> {
    Some(told.fill(entry(refusal)?.several.of(operation)?))
}

/// [`FAILED_SEVERAL`], filled in; `None` for an operation that takes one path.
pub fn failed_of_several(operation: Operation, told: &Told<'_>) -> Option<String> {
    Some(told.fill(FAILED_SEVERAL.of(operation)?))
}

/// [`FAILED`], filled in.
pub fn failed(operation: Operation, told: &Told<'_>) -> String {
    told.fill(FAILED.of(operation))
}

#[cfg(test)]
mod tests;
