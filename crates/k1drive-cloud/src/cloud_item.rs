//! An item at the service, as the service names and describes it: its drive and id
//! ([`CloudItemReference`]), its state at one moment ([`CloudItemState`]) with its content
//! ([`CloudContent`]) and the service's tags of it ([`ItemTag`], [`ContentTag`]), the hash of
//! a content ([`ContentHash`]), and whether the folder shows it ([`Placement`]).
//!
//! **State owned:** none; values the implementation makes of an answer.
//!
//! **Tested without the rest:** a drive id's spelling.
// test: a_drive_id_is_the_same_in_either_letter_case
// test: opaque_drive_ids_keep_their_case_in_storage_and_comparisons

/// Why an item of the service is not in the folder: the service's own reasons, which its
/// implementation gives (§3.2 of `docs/design/cloud-services.md`), and the folder's, which the
/// listing and the store add. Its words are the bus's (`Folder.Skipped`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SkipReason {
    NameTooLong,
    PersonalVault,
    /// A shortcut to a file, or one whose target is no folder of another drive.
    Shared,
    /// A shortcut into a SharePoint library: libraries are synced on their own
    /// (`docs/design/shared-folders.md` §3.6).
    Library,
    ReservedName,
    /// A folder inside a shared folder that has a shortcut of its own in the account's files: the
    /// folder shows it there (`docs/design/shared-folders.md` §3.3). The store's reason.
    ShownAtShortcut,
    /// A file the service gives no valid size of ([`CloudContent::size`]): shown, it would look
    /// empty, and a save would put that emptiness in place of its content. It is shown once a
    /// listing names it with a size, which is after its next change there. The store's reason.
    NoValidSize,
    Unsupported,
}

impl SkipReason {
    pub fn as_str(self) -> &'static str {
        match self {
            SkipReason::NameTooLong => "name-too-long",
            SkipReason::PersonalVault => "personal-vault",
            SkipReason::Shared => "shared",
            SkipReason::Library => "library",
            SkipReason::ReservedName => "reserved-name",
            SkipReason::ShownAtShortcut => "shown-at-shortcut",
            SkipReason::NoValidSize => "no-valid-size",
            SkipReason::Unsupported => "unsupported",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::NameTooLong, Self::PersonalVault, Self::Shared, Self::Library, Self::ReservedName, Self::ShownAtShortcut, Self::NoValidSize, Self::Unsupported]
            .into_iter()
            .find(|reason| reason.as_str() == value)
    }
}

/// Whether the folder shows an item: an item inside a skipped directory is not placed either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    Placed,
    Skipped(SkipReason),
}

/// How many hexadecimal digits a OneDrive personal drive's id has.
const PERSONAL_DRIVE_ID_DIGITS: usize = 16;

/// The id of a drive at the service: an account's identity, and half of what names an item of
/// the cloud ([`CloudItemReference`]). Never empty: an account that has no drive yet has
/// none (`Option<DriveId>`).
///
/// Graph can vary the case of OneDrive personal drives' hexadecimal ids, and drops the leading
/// zero of one in the `driveId` of a shared folder now and then (abraunegg's issue #3072). Only
/// those are normalized: to lower case, and one of 15 digits to its 16 with that zero
/// (`docs/design/shared-folders.md` §1.2). Business ids (such as `b!…`) and other opaque ids
/// retain their exact spelling: resource ids and base64 values are case-sensitive. Comparisons
/// with text use the same rule as construction.
///
/// Its text is taken by [`as_str`](Self::as_str) or [`into_string`](Self::into_string) and
/// in no other way: it is no `str` by itself and is not formatted into a text, so that
/// every place that takes the normalized text, which may not be the spelling Graph knows the
/// drive by, is found by those two names.
#[derive(Clone, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(transparent)]
pub struct DriveId(String);

impl DriveId {
    /// `text` as a drive id; hexadecimal ids in lower case, one with its leading zero dropped
    /// given it back, opaque ids unchanged. `None` when it is empty.
    pub fn new(text: impl Into<String>) -> Option<Self> {
        let mut text = text.into();
        if text.bytes().all(|b| b.is_ascii_hexdigit()) {
            text.make_ascii_lowercase();
            if text.len() == PERSONAL_DRIVE_ID_DIGITS - 1 {
                text.insert(0, '0');
            }
        }
        (!text.is_empty()).then_some(Self(text))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }

    /// Whether `text` spells this drive's id.
    fn is_spelled(&self, text: &str) -> bool {
        if !self.0.bytes().all(|b| b.is_ascii_hexdigit()) {
            return self.0 == text;
        }
        let dropped_zero = text.len() == PERSONAL_DRIVE_ID_DIGITS - 1 && self.0.len() == PERSONAL_DRIVE_ID_DIGITS && text.bytes().all(|b| b.is_ascii_hexdigit());
        match self.0.strip_prefix('0') {
            Some(rest) if dropped_zero => rest.eq_ignore_ascii_case(text),
            _ => self.0.eq_ignore_ascii_case(text),
        }
    }
}

/// As the text it is, quoted: what `{:?}` printed while the id was a `String`, which
/// `Accounts.LastError` and the log say.
impl std::fmt::Debug for DriveId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.0, f)
    }
}

impl PartialEq<str> for DriveId {
    fn eq(&self, other: &str) -> bool {
        self.is_spelled(other)
    }
}

impl PartialEq<&str> for DriveId {
    fn eq(&self, other: &&str) -> bool {
        self.is_spelled(other)
    }
}

impl PartialEq<String> for DriveId {
    fn eq(&self, other: &String) -> bool {
        self.is_spelled(other)
    }
}

/// The id the service has for an item within its drive, as the service gave it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CloudItemId(String);

impl CloudItemId {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What names one item at the service, as Graph's `itemReference` does: a drive and the
/// item's id within it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CloudItemReference {
    pub drive_id: DriveId,
    pub item_id: CloudItemId,
}

/// An item as the journal names it: its id, which names it within its drive.
impl std::fmt::Display for CloudItemReference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.item_id.as_str())
    }
}

/// Whether an item is a file or a directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CloudItemKind {
    File,
    Directory,
}

/// The service's tag of a whole item, which any change of it moves — its content, its name, its
/// place: OneDrive's item tag. What a write is guarded with where no content is sent
/// ([`WritePrecondition`](crate::item_write::WritePrecondition)).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ItemTag(String);

impl From<String> for ItemTag {
    fn from(text: String) -> Self {
        Self(text)
    }
}

impl From<&str> for ItemTag {
    fn from(text: &str) -> Self {
        Self(text.to_owned())
    }
}

impl ItemTag {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The service's tag of an item's content alone, which a rename or a move leaves: OneDrive's
/// content tag.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ContentTag(String);

impl From<String> for ContentTag {
    fn from(text: String) -> Self {
        Self(text)
    }
}

impl From<&str> for ContentTag {
    fn from(text: &str) -> Self {
        Self(text.to_owned())
    }
}

impl ContentTag {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A content's hash as the service gives it, of the drive's one
/// [`HashKind`](crate::cloud_capabilities::HashKind): OneDrive's QuickXorHash in base64, Google
/// Drive's MD5 in hexadecimal; for a web link, the hash of the bytes its implementation makes
/// ([`CloudItemState::web_link_extension`]). The store keeps the text; a hash of another kind is
/// never given beside it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ContentHash(String);

impl From<String> for ContentHash {
    fn from(text: String) -> Self {
        Self(text)
    }
}

impl From<&str> for ContentHash {
    fn from(text: &str) -> Self {
        Self(text.to_owned())
    }
}

impl ContentHash {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

/// A file's content as the service describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudContent {
    /// `None` where the service says none, or one no content has: Graph gives files of work accounts
    /// sizes below 0 now and then. Never taken for 0, which is an empty file: the folder does not
    /// show such a file ([`SkipReason::NoValidSize`]), unless its row knows the size of this very
    /// content, by the content tag.
    pub size: Option<u64>,
    /// When the content was last modified, as the service keeps it: Unix seconds.
    pub mtime: i64,
    /// `None` where the service gives no hash of this content (OneDrive's for an empty file).
    pub hash: Option<ContentHash>,
    pub content_tag: Option<ContentTag>,
    /// The MIME type the service gives, which tells an image or a video for a thumbnail.
    pub mime: Option<String>,
}

/// An item at one moment, as the service answered a read, a listing or a write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudItemState {
    pub item: CloudItemReference,
    /// The directory the service has the item in; `None` for the drive's root and nothing else.
    pub parent: Option<CloudItemReference>,
    /// The name as the service stores it.
    pub name: String,
    pub kind: CloudItemKind,
    /// A file's content; `None` for a directory.
    pub content: Option<CloudContent>,
    pub item_tag: Option<ItemTag>,
    /// Whether the folder may show it, by the service's own reasons alone: the folder's are
    /// the listing's to add.
    pub placement: Placement,
    /// How many items a directory holds, where the answer said it: a directory made by a
    /// request whose answer was lost is the request's own only while it is empty.
    pub child_count: Option<u64>,
    /// When the service made the item, Unix seconds, where the answer said it: the empty file an
    /// unfinished upload holds its name with is told by it
    /// ([`UnfinishedUpload::HoldsItsName`](crate::cloud_capabilities::UnfinishedUpload::HoldsItsName)).
    pub created_at: Option<i64>,
    /// The extension the folder shows a web link under, after its name (`.gsheet.html`): an
    /// item of the service with no bytes of its own, shown as a small read-only file that
    /// opens its page (`docs/design/google-drive.md` §5). `None` for an item shown as itself.
    pub web_link_extension: Option<String>,
    /// The folder of another drive a shortcut of this drive points to, its content listed from
    /// there (`docs/design/shared-folders.md` §3.3): a directory's alone. `None` for an item
    /// that is itself.
    pub shortcut_target: Option<CloudItemReference>,
}

#[cfg(test)]
mod tests;
