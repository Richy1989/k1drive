//! What the Drive API answers in: a file's resource ([`FileResource`]) and the fields asked of
//! it ([`FILE_FIELDS`]), a page of files ([`FileList`]) and of changes ([`ChangeList`]), and who
//! the account is and how full its drive ([`About`]). Only the fields the client uses.
//!
//! Google writes a 64-bit number as text (`"size": "1024"`); both forms are read.
//!
//! **State owned:** none.
//!
//! **Tested without the rest:**
// test: a_files_resource_is_read_with_its_numbers_as_text

use serde::{Deserialize, Deserializer};

/// The MIME type of a folder.
pub const FOLDER_MIME_TYPE: &str = "application/vnd.google-apps.folder";

/// The fields of a file every request that answers one asks for.
pub const FILE_FIELDS: &str = "id,name,mimeType,parents,trashed,size,md5Checksum,headRevisionId,modifiedTime,createdTime,webViewLink";

/// A file or a folder of Google Drive, as `files.get`, `files.list`, `changes.list` and every
/// write answer it with [`FILE_FIELDS`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileResource {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub mime_type: String,
    /// The folder it is in: one at most; none for My Drive's root and for what is not in a
    /// folder of the account's.
    #[serde(default)]
    pub parents: Vec<String>,
    /// In the trash, by itself or by a folder above it.
    #[serde(default)]
    pub trashed: bool,
    #[serde(default, deserialize_with = "number_or_text")]
    pub size: Option<u64>,
    /// Given for every file with bytes of its own, and only for them.
    #[serde(default)]
    pub md5_checksum: Option<String>,
    /// The content's revision, which a change of name or place leaves.
    #[serde(default)]
    pub head_revision_id: Option<String>,
    #[serde(default)]
    pub modified_time: Option<String>,
    #[serde(default)]
    pub created_time: Option<String>,
    /// The page that opens the file in a browser.
    #[serde(default)]
    pub web_view_link: Option<String>,
    /// Where its thumbnail is fetched, asked for by the thumbnail's read alone.
    #[serde(default)]
    pub thumbnail_link: Option<String>,
}

impl FileResource {
    pub fn is_folder(&self) -> bool {
        self.mime_type == FOLDER_MIME_TYPE
    }
}

/// A page of `files.list`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileList {
    #[serde(default)]
    pub files: Vec<FileResource>,
    #[serde(default)]
    pub next_page_token: Option<String>,
}

/// One entry of `changes.list`: a file as it is now, or one that is gone.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    /// `file`, or `drive` for a shared drive's own change.
    #[serde(default)]
    pub change_type: String,
    /// The file is gone, or the account can no longer see it.
    #[serde(default)]
    pub removed: bool,
    #[serde(default)]
    pub file_id: String,
    #[serde(default)]
    pub file: Option<FileResource>,
}

/// A page of `changes.list`: the next page's token, or the token the next read starts from.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeList {
    #[serde(default)]
    pub changes: Vec<Change>,
    #[serde(default)]
    pub next_page_token: Option<String>,
    #[serde(default)]
    pub new_start_page_token: Option<String>,
}

/// Who the account is, and how full its drive.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct About {
    #[serde(default)]
    pub user: AboutUser,
    #[serde(default)]
    pub storage_quota: StorageQuota,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AboutUser {
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub email_address: String,
}

/// The account's storage: `limit` is absent where it has none.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageQuota {
    #[serde(default, deserialize_with = "number_or_text")]
    pub limit: Option<u64>,
    #[serde(default, deserialize_with = "number_or_text")]
    pub usage: Option<u64>,
    /// What the files in Drive take of `usage`, the trash among them.
    #[serde(default, deserialize_with = "number_or_text")]
    pub usage_in_drive: Option<u64>,
    /// What the files in Drive's trash take.
    #[serde(default, deserialize_with = "number_or_text")]
    pub usage_in_drive_trash: Option<u64>,
}

/// A number Google writes as text, or as a number.
fn number_or_text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<u64>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Number {
        Text(String),
        Number(u64),
    }
    Ok(match Option::<Number>::deserialize(deserializer)? {
        Some(Number::Text(text)) => Some(text.parse().map_err(serde::de::Error::custom)?),
        Some(Number::Number(number)) => Some(number),
        None => None,
    })
}

#[cfg(test)]
mod tests;
