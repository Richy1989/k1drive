//! A Graph `driveItem` as the delta feed, `GET /items/{id}` and the writes
//! return it — only the fields the client uses.

use k1drive_cloud::timestamps::parse_rfc3339;
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveItem {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    /// As Graph sends it, signed: the size of a work account's folder, or of a file in a OneNote
    /// notebook, is below 0 now and then (OneDrive/onedrive-api-docs #617, #1053), and an unsigned
    /// number would make the whole page of one such item unreadable, and the listing stop at it
    /// for good (#412). [`valid_size`] is what is used of it.
    #[serde(default)]
    pub size: Option<i64>,
    #[serde(default)]
    pub e_tag: Option<String>,
    #[serde(default)]
    pub c_tag: Option<String>,
    #[serde(default)]
    pub parent_reference: Option<ParentReference>,
    #[serde(default)]
    pub file: Option<FileFacet>,
    #[serde(default)]
    pub folder: Option<serde_json::Value>,
    #[serde(default)]
    pub deleted: Option<serde_json::Value>,
    #[serde(default)]
    pub root: Option<serde_json::Value>,
    /// What a shortcut points to: an item of another drive (`docs/design/shared-folders.md`
    /// §1.1).
    #[serde(default)]
    pub remote_item: Option<RemoteItem>,
    #[serde(default)]
    pub package: Option<PackageFacet>,
    #[serde(default)]
    pub special_folder: Option<SpecialFolder>,
    #[serde(default)]
    pub file_system_info: Option<FileSystemInfo>,
    #[serde(default)]
    pub last_modified_date_time: Option<String>,
    /// When the item was made in OneDrive (its own clock): tells the empty
    /// file an upload session of this folder may have left from someone else's
    /// older file (`docs/design/writes.md` §4.4).
    #[serde(default)]
    pub created_date_time: Option<String>,
    #[serde(default, rename = "@microsoft.graph.downloadUrl")]
    pub download_url: Option<String>,
    /// The address of the item's page in OneDrive's web interface. Asked for
    /// when the page is opened (`Files.WebUrl`), and kept nowhere.
    #[serde(default)]
    pub web_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParentReference {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub drive_id: Option<String>,
    /// `personal`, `business` or `documentLibrary`, where the answer says it.
    #[serde(default)]
    pub drive_type: Option<String>,
}

/// The item a shortcut points to, as the shortcut's answer gives it: its id, whether it is a
/// folder, a package (a OneNote notebook is both) or a file, and its drive with that drive's type.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteItem {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub folder: Option<serde_json::Value>,
    #[serde(default)]
    pub package: Option<PackageFacet>,
    #[serde(default)]
    pub parent_reference: Option<ParentReference>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileFacet {
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub hashes: Option<Hashes>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hashes {
    #[serde(default)]
    pub quick_xor_hash: Option<String>,
}

/// An item OneDrive keeps as one unit, though it holds others: a OneNote notebook, whose `kind`
/// is `oneNote`, the only one Graph documents ("expect other package types").
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PackageFacet {
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
}

impl PackageFacet {
    /// Graph's `package.type` of a OneNote notebook.
    pub const ONE_NOTE: &'static str = "oneNote";

    /// Whether it is a OneNote notebook.
    pub fn is_one_note(&self) -> bool {
        self.kind.as_deref() == Some(Self::ONE_NOTE)
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SpecialFolder {
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSystemInfo {
    #[serde(default)]
    pub last_modified_date_time: Option<String>,
}

/// `size`, a size as Graph sends it, where it is one; `None` for one below 0 and for none.
pub(crate) fn valid_size(size: Option<i64>) -> Option<u64> {
    u64::try_from(size?).ok()
}

impl DriveItem {
    /// The time the file was last changed, as the user sees it: the file
    /// system's own time when Graph has it, the item's otherwise, and 0 when
    /// neither can be read.
    pub fn mtime(&self) -> i64 {
        self.file_system_info
            .as_ref()
            .and_then(|f| f.last_modified_date_time.as_deref())
            .or(self.last_modified_date_time.as_deref())
            .and_then(parse_rfc3339)
            .unwrap_or(0)
    }

    pub fn quick_xor_hash(&self) -> Option<&str> {
        self.file.as_ref()?.hashes.as_ref()?.quick_xor_hash.as_deref()
    }
}

#[cfg(test)]
mod tests;
