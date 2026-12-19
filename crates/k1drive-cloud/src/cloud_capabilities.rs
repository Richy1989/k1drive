//! What a service declares of itself ([`CloudCapabilities`]), as typed cases the common code
//! decides by (`docs/design/cloud-services.md` §4). §12 there says which cases are built.
//!
//! **State owned:** none; a service's constant.
//!
//! **Tested without the rest:** nothing to test: no function decides here.

/// What a service declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudCapabilities {
    pub name_rule: NameRule,
    pub hash_kind: HashKind,
    pub unfinished_upload: UnfinishedUpload,
    pub push_channel: PushChannelOffer,
    pub byte_ranges: ByteRanges,
    pub case_only_rename: CaseOnlyRename,
    /// The size of each part of an upload but the last: a multiple of what the service
    /// takes, which it answers part by part.
    pub upload_part_size: u64,
}

/// How names of one directory are told apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameRule {
    /// One item per name, as the fold folds names.
    Unique(NameFold),
    /// Any number of items under one name, and two names are one only byte for byte: Google
    /// Drive's. A second item of a name is shown under a duplicate number
    /// (`docs/design/google-drive.md` §6).
    NotUnique,
}

/// How a service folds a name to compare it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameFold {
    /// Lower case, Unicode composed: OneDrive's (`k1drive_tree::FoldedName`).
    LowerCaseComposed,
}

/// The kind of hash a service tells a content by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HashKind {
    /// QuickXorHash: OneDrive's. Taken at offsets too, so a download in parts is hashed.
    QuickXor,
    /// MD5, in lower-case hexadecimal: Google Drive's `md5Checksum`. Taken from a content's
    /// start only, so a download is not made in parts.
    Md5,
    /// SHA-1, in lower-case hexadecimal: what Nextcloud's own clients send with a content. A
    /// file that came to the server another way has none. Taken from a content's start only.
    Sha1,
}

/// What an upload session holds at the service while it is not finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnfinishedUpload {
    /// Its name, with an empty file: OneDrive's. A name taken on a make may be held by this
    /// folder's own session (removed) or another's (waited for).
    HoldsItsName,
    /// Nothing: a name taken is always held by another item.
    HoldsNothing,
}

/// Whether a service says when the drive changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushChannelOffer {
    /// It does ([`PushChannel`](crate::item_extras::PushChannel)): OneDrive's socket.
    Offered,
    /// It does not: the listing asks on its own, every minute.
    NotOffered,
}

/// Whether a service serves a range of a content's bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteRanges {
    Served,
}

/// How a rename that changes only the case of the name is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseOnlyRename {
    /// As any rename: OneDrive's.
    Direct,
}
