//! Why a change is kept back: the [`Reason`] an unsent item waits or is
//! refused for (what the sync plan answers, and what the steps remember of a
//! failed try and of a refusal), and what an item that cannot stay in the
//! folder still [`WaitsFor`].
//!
//! Each is stored, and sent over D-Bus, as a string: its **key**, and for
//! some a **detail** behind it — `<key>: <detail>` (`refused: <the service's
//! message>`), or `too-big:<needs>:<free>`. The
//! spellings are the contract with the database and with the clients (the
//! window's and Dolphin's tables are keyed by them): [`Reason::key`] is the
//! one place they are written.
//!
//! A string the tables do not know — an older version's, a damaged one — is
//! kept as it is ([`Reason::Other`]) and written back
//! unchanged.
//!
//! Every key has its [`Group`]: what the user can do about it
//! (`NotUploadedSummary()`).
//!
//! A crate of its own, with no dependencies: the store (`k1drive-tree`,
//! which re-exports them) and the daemon hold these, and `k1drivectl` and
//! the window read them without linking the store.

use std::fmt;

/// What the user can do about a reason, in the order the window shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// One action fixes every file of the reason: OneDrive full, a sign-in
    /// that does not allow writes, removals in a shared folder that wait for an answer.
    OneAction,
    /// Each file needs the user: a name OneDrive refuses, a file too large,
    /// refused by OneDrive with a message.
    PerFile,
    /// Goes up by itself.
    Waiting,
}

impl Group {
    pub const ALL: [Group; 3] = [Self::OneAction, Self::PerFile, Self::Waiting];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::OneAction => "one-action",
            Self::PerFile => "per-file",
            Self::Waiting => "waiting",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|g| g.as_str() == value)
    }
}

/// Why an unsent item is not sent now: what the sync plan answers of it, and
/// what the settlement of a step keeps of a failed try or a refusal.
///
/// A variant with an `Option<String>` is stored `<key>: <detail>` when it
/// has one, and as the bare key when not.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Reason {
    /// A writer has the file open (`docs/design/writes.md` §3).
    OpenForWriting,
    /// The name holds one of `" * : < > ? \ |` (`docs/design/writes.md` §3).
    NameCharacters,
    /// The name starts or ends with a space.
    NameSpaces,
    /// A name OneDrive reserves.
    NameReserved,
    /// Linux allows the name; JSON cannot carry it.
    NameNotUtf8,
    /// Larger than OneDrive takes.
    TooLarge,
    /// OneDrive is full (`507`, `quotaLimitReached`), answered to a step that sends no
    /// content: a failed try, tried again (`docs/design/writes.md` §4.7).
    Quota,
    /// `403`: OneDrive does not allow this change. Kept as a refusal for good until the
    /// item changes, the account signs in again or a refresh is asked for
    /// (`docs/design/sync.md` §7.5).
    Forbidden,
    /// `400`: `refused: <the service's message>`. Blocked.
    Refused(Option<String>),
    /// `423`: locked, most likely open for co-authoring.
    Locked,
    /// OneDrive answered that the item is gone (`404`): a listing is asked for.
    NotFound,
    /// Its size or time moved between the plan and the read: not sent
    /// (`docs/design/writes.md` §3).
    Changed,
    /// The folder it goes into is not in OneDrive (yet, or any more).
    Parent,
    /// OneDrive holds other content than was sent: sent again from zero.
    Hash,
    /// The account is paused: an upload in fragments stopped after the
    /// fragment it was sending, its session kept. Waiting, never a failure.
    Paused,
    /// A new file's name is held in OneDrive by the empty file of an
    /// upload session of this folder. Tried again later.
    SessionOpen,
    /// The item's name in OneDrive is held: by an upload session's empty file that no
    /// listing told of, or by another item (`docs/design/writes.md` §4.4). Tried
    /// again later.
    NameHeld,
    /// The item changed in OneDrive each time its removal was sent: in
    /// backoff.
    ChangedAgain,
    /// The upload session ended under the upload twice in one run: in
    /// backoff.
    SessionEnded,
    /// Sending is not allowed now: `not allowed now: <why>` (the folder is read-only).
    /// Waiting until it is; an upload session is kept.
    NotAllowed(Option<String>),
    /// What a blocked row with no reason is listed under.
    Blocked,
    /// The check of the folder on disk at the daemon's start could not read the item, and
    /// left it as it found it: nothing of it is sent until a start's check decides it.
    NotReadOnDisk,
    /// The sync plan cannot judge the item from what the store says of it: the daemon
    /// asks OneDrive for a full listing by itself, and the item waits for it.
    BeingChecked,
    /// The file's content was changed a moment ago: it is sent once its quiet time has
    /// ended, so that a program that saves in several writes is not sent half-way.
    QuietTime,
    /// OneDrive could not be reached. In backoff; the error's
    /// own text is in the journal only.
    Network,
    /// The local file could not be read or written. In backoff.
    LocalIo,
    /// The daemon's own index (the store) failed. In backoff.
    Store,
    /// Any other failure of a step. In backoff.
    Failed,
    /// Refused while OneDrive is full: ready, in its place, not taken until
    /// a quota read lets it go.
    WaitingForSpace,
    /// Refused while space is left: `too-big:<needs>:<free>`, in bytes.
    /// With no sizes it is only the key every such reason is summed under
    /// (`NotUploadedSummary()`), which no row holds.
    TooBig(Option<(u64, u64)>),
    /// In a folder shared with the account to view only: sent if the owner gives Edit back
    /// (`docs/design/shared-folders.md` §3.6).
    SharedReadOnly,
    /// In a folder shared with the account, which a work or school account may not reach
    /// before it allows access to all files (`docs/design/shared-folders.md` §3.10).
    NotGranted,
    /// The drive of the owner of a folder shared with the account is full: a failed try,
    /// tried again (`docs/design/shared-folders.md` §3.5).
    OwnerFull,
    /// Removed here in a folder shared with the account: the owner's item, removed in the
    /// owner's drive once the person says so (`docs/design/shared-folders.md` §3.11).
    RemovalNotConfirmed,
    /// A string no variant spells: kept and written back as it is.
    Other(String),
}

/// How every *too big* reason begins, the sizes behind it.
pub const TOO_BIG_PREFIX: &str = "too-big:";
/// The key every *too big* reason is summed under.
const TOO_BIG_KEY: &str = "too-big";

impl Reason {
    /// Every variant but [`Reason::Other`], those with a detail without it.
    pub const ALL: [Reason; 34] = [
        Self::OpenForWriting,
        Self::NameCharacters,
        Self::NameSpaces,
        Self::NameReserved,
        Self::NameNotUtf8,
        Self::TooLarge,
        Self::Quota,
        Self::Forbidden,
        Self::Refused(None),
        Self::Locked,
        Self::NotFound,
        Self::Changed,
        Self::Parent,
        Self::Hash,
        Self::Paused,
        Self::SessionOpen,
        Self::NameHeld,
        Self::ChangedAgain,
        Self::SessionEnded,
        Self::NotAllowed(None),
        Self::Blocked,
        Self::NotReadOnDisk,
        Self::BeingChecked,
        Self::QuietTime,
        Self::Network,
        Self::LocalIo,
        Self::Store,
        Self::Failed,
        Self::WaitingForSpace,
        Self::TooBig(None),
        Self::SharedReadOnly,
        Self::NotGranted,
        Self::OwnerFull,
        Self::RemovalNotConfirmed,
    ];

    /// The stored spelling of the reason without its detail: what it is
    /// summed under, and what the clients' tables are keyed by. For
    /// [`Reason::Other`], what [`key_of`] makes of the string.
    pub fn key(&self) -> &str {
        match self {
            Self::OpenForWriting => "open-for-writing",
            Self::NameCharacters => "name-characters",
            Self::NameSpaces => "name-spaces",
            Self::NameReserved => "name-reserved",
            Self::NameNotUtf8 => "name-not-utf8",
            Self::TooLarge => "too-large",
            Self::Quota => "quota-exceeded",
            Self::Forbidden => "forbidden",
            Self::Refused(_) => "refused",
            Self::Locked => "locked",
            Self::NotFound => "not-found",
            Self::Changed => "changed-while-sending",
            Self::Parent => "parent-not-in-onedrive",
            Self::Hash => "hash-mismatch",
            Self::Paused => "paused",
            Self::SessionOpen => "upload-session-open",
            Self::NameHeld => "name-held-by-an-upload",
            Self::ChangedAgain => "changed in OneDrive again and again",
            Self::SessionEnded => "the upload session ended twice",
            Self::NotAllowed(_) => "not allowed now",
            Self::Blocked => "blocked",
            Self::NotReadOnDisk => "not-read-on-disk",
            Self::BeingChecked => "being-checked",
            Self::QuietTime => "quiet-time",
            Self::Network => "network",
            Self::LocalIo => "local-error",
            Self::Store => "index-error",
            Self::Failed => "upload-error",
            Self::WaitingForSpace => "waiting-for-space",
            Self::TooBig(_) => TOO_BIG_KEY,
            Self::SharedReadOnly => "shared-read-only",
            Self::NotGranted => "not-granted",
            Self::OwnerFull => "owner-full",
            Self::RemovalNotConfirmed => "removal-not-confirmed",
            Self::Other(stored) => key_of(stored),
        }
    }

    /// The part behind the key: a message, an error, an errno, the sizes
    /// (`<needs>:<free>`).
    pub fn detail(&self) -> Option<String> {
        match self {
            Self::Refused(detail)
            | Self::NotAllowed(detail) => detail.clone(),
            Self::TooBig(sizes) => sizes.map(|(needs, free)| format!("{needs}:{free}")),
            Self::Other(stored) => detail_of(stored),
            _ => None,
        }
    }

    /// The same reason with `detail` behind it, for a variant that carries
    /// one as `<key>: <detail>`.
    fn with(self, detail: &str) -> Option<Self> {
        let detail = Some(detail.to_owned());
        Some(match self {
            Self::Refused(_) => Self::Refused(detail),
            Self::NotAllowed(_) => Self::NotAllowed(detail),
            _ => return None,
        })
    }

    /// The variant spelled exactly `key`, without a detail.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.iter().find(|reason| reason.key() == key).cloned()
    }

    /// The reason a stored string spells. Writing it back
    /// ([`fmt::Display`]) gives the same string, byte for byte: what would
    /// not is [`Reason::Other`].
    pub fn parse(stored: &str) -> Self {
        if let Some(reason) = Self::from_key(stored) {
            return reason;
        }
        if let Some(sizes) = too_big_sizes(stored) {
            let reason = Self::TooBig(Some(sizes));
            if reason.to_string() == stored {
                return reason;
            }
        }
        stored
            .split_once(": ")
            .and_then(|(key, detail)| Self::from_key(key)?.with(detail))
            .unwrap_or_else(|| Self::Other(stored.to_owned()))
    }

    /// The group of a row kept back for this reason, by the reason alone
    /// (a blocked row is never [`Group::Waiting`]: the daemon's
    /// `upload_queue::decide_group`). `None` for a string in no table.
    pub fn group(&self) -> Option<Group> {
        Some(match self {
            Self::Quota | Self::WaitingForSpace | Self::TooBig(_) | Self::Forbidden | Self::NotGranted | Self::RemovalNotConfirmed => Group::OneAction,
            Self::NameCharacters | Self::NameSpaces | Self::NameReserved | Self::NameNotUtf8 | Self::TooLarge | Self::Refused(_) => {
                Group::PerFile
            }
            // Beside those, what no step can work with: an item the start-up check could not
            // read on disk, and `Blocked`, no reason at all.
            Self::NotReadOnDisk
            | Self::Blocked => Group::PerFile,
            Self::OpenForWriting
            | Self::BeingChecked
            | Self::QuietTime
            | Self::Locked
            | Self::NotFound
            | Self::Changed
            | Self::Parent
            | Self::Hash
            | Self::Network
            | Self::LocalIo
            | Self::Store
            | Self::Failed
            | Self::Paused
            | Self::SessionOpen
            | Self::NameHeld
            | Self::ChangedAgain
            | Self::SessionEnded
            | Self::NotAllowed(_)
            | Self::SharedReadOnly
            | Self::OwnerFull => Group::Waiting,
            Self::Other(stored) => return known_group(key_of(stored)),
        })
    }

    /// `(needs, free)` of a *too big* reason.
    pub fn sizes(&self) -> Option<(u64, u64)> {
        match self {
            Self::TooBig(sizes) => *sizes,
            Self::Other(stored) => too_big_sizes(stored),
            _ => None,
        }
    }

    /// Whether a row with this reason waits for space: not taken until a
    /// quota read lets it go.
    pub fn waits_for_space(&self) -> bool {
        match self {
            Self::WaitingForSpace | Self::TooBig(Some(_)) => true,
            Self::Other(stored) => stored.starts_with(TOO_BIG_PREFIX),
            _ => false,
        }
    }

    /// Whether the stored string is empty: a row that says nothing.
    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Other(stored) if stored.is_empty())
    }
}

impl fmt::Display for Reason {
    /// The stored spelling, whole.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Other(stored) => f.write_str(stored),
            Self::TooBig(Some((needs, free))) => write!(f, "{TOO_BIG_PREFIX}{needs}:{free}"),
            _ => match self.detail() {
                Some(detail) => write!(f, "{}: {detail}", self.key()),
                None => f.write_str(self.key()),
            },
        }
    }
}

impl From<&str> for Reason {
    fn from(stored: &str) -> Self {
        Self::parse(stored)
    }
}

impl From<String> for Reason {
    fn from(stored: String) -> Self {
        Self::parse(&stored)
    }
}

/// What keeps an item in the folder that OneDrive has where the folder cannot show it
/// any more (a name too long, the Personal Vault...): it leaves the folder once nothing of
/// these holds. The third field of a line of `Skipped()`.
///
/// Sent as `<key>:<detail>`: the number of changes, or the full path of the file. A line
/// of an item that is not on this computer has the empty string.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum WaitsFor {
    /// It is still here, and no plan has looked at it yet.
    Cycle,
    /// So many changes of it wait to be sent.
    Uploads(u64),
    /// A file a program has open for writing.
    OpenForWriting(String),
    /// A string no variant spells.
    Other(String),
}

impl WaitsFor {
    pub fn key(&self) -> &str {
        match self {
            Self::Cycle => "cycle",
            Self::Uploads(_) => "uploads",
            Self::OpenForWriting(_) => "open-for-writing",
            Self::Other(stored) => stored.split_once(':').map_or(stored.as_str(), |(key, _)| key),
        }
    }

    /// The path of what keeps it; none for the variants without one.
    pub fn path(&self) -> Option<&str> {
        match self {
            Self::OpenForWriting(path) => Some(path),
            _ => None,
        }
    }

    pub fn parse(stored: &str) -> Self {
        let (key, detail) = stored.split_once(':').unwrap_or((stored, ""));
        match key {
            "cycle" if detail.is_empty() => Self::Cycle,
            "uploads" => detail.parse().map_or_else(|_| Self::Other(stored.to_owned()), Self::Uploads),
            "open-for-writing" => Self::OpenForWriting(detail.to_owned()),
            _ => Self::Other(stored.to_owned()),
        }
    }
}

impl fmt::Display for WaitsFor {
    /// The spelling as sent.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cycle => f.write_str("cycle"),
            Self::Uploads(n) => write!(f, "uploads:{n}"),
            Self::OpenForWriting(path) => write!(f, "open-for-writing:{path}"),
            Self::Other(stored) => f.write_str(stored),
        }
    }
}

/// `(needs, free)` of `too-big:<needs>:<free>`.
fn too_big_sizes(stored: &str) -> Option<(u64, u64)> {
    let (needs, free) = stored.strip_prefix(TOO_BIG_PREFIX)?.split_once(':')?;
    Some((needs.parse().ok()?, free.parse().ok()?))
}

/// The key a stored reason is summed under: its key;
/// the key of a reason that carries a detail behind it, `<key>: <detail>`,
/// for every key of the table; and `too-big` for every
/// `too-big:<needs>:<free>`. A string in no table is its own key.
pub fn key_of(stored: &str) -> &str {
    if too_big_sizes(stored).is_some() {
        return TOO_BIG_KEY;
    }
    match stored.split_once(": ") {
        Some((key, _)) if known_group(key).is_some() => key,
        _ => stored,
    }
}

/// What stands behind the key ([`key_of`]) in a string no variant spells.
fn detail_of(stored: &str) -> Option<String> {
    let rest = stored.strip_prefix(key_of(stored))?;
    rest.strip_prefix(": ").or_else(|| rest.strip_prefix(':')).map(str::to_owned)
}

/// The group of a key ([`key_of`]); `None` for one no code of the daemon writes.
pub fn known_group(key: &str) -> Option<Group> {
    Reason::from_key(key)?.group()
}

#[cfg(test)]
mod tests;
