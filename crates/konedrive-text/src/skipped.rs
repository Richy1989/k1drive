//! Why an item the cloud has is not shown in the folder: the reasons of
//! `Folder.Skipped()`, which are also the detail of a
//! `name-taken-in-onedrive` event.

/// The sentence of `reason` as sent; one for every reason this build does not
/// know.
pub fn text(reason: &str) -> &'static str {
    match reason {
        "name-too-long" => "The name is longer than Linux allows (255 bytes; a Cyrillic letter takes two).",
        "personal-vault" => "The Personal Vault is locked separately and is not synced.",
        "shared" => "A shared folder added to your OneDrive; shared folders are not synced yet.",
        "onenote" => "A OneNote notebook, which is not a file.",
        "reserved-name" => "The name begins with .konedrive-, which konedrive keeps for itself.",
        _ => "It is neither a file nor a folder konedrive can show.",
    }
}
