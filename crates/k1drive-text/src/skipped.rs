//! Why an item the cloud has is not shown in the folder: the reasons of
//! `Folder.Skipped()`, which are also the detail of a
//! `name-taken-in-onedrive` event; and `onenote`, of such an event alone: a notebook
//! holds a name it is not shown under.

/// The sentence of `reason` as sent; one for every reason this build does not
/// know.
pub fn text(reason: &str) -> &'static str {
    match reason {
        "name-too-long" => "The name is longer than Linux allows (255 bytes; a Cyrillic letter takes two).",
        "personal-vault" => "The Personal Vault is locked separately and is not synced.",
        "shared" => "A shared folder added to your OneDrive; shared folders are not synced yet.",
        "onenote" => "A OneNote notebook, shown here as a file: its name and .onenote.html.",
        "reserved-name" => "The name begins with .k1drive-, which K1Drive keeps for itself.",
        _ => "It is neither a file nor a folder K1Drive can show.",
    }
}
