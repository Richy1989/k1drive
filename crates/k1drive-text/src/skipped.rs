//! Why an item the cloud has is not shown in the folder: the reasons of
//! `Folder.Skipped()`, which are also the detail of a
//! `name-taken-in-onedrive` event.

/// The sentence of `reason` as sent; one for every reason this build does not
/// know.
pub fn text(reason: &str) -> &'static str {
    match reason {
        "name-too-long" => "The name is longer than Linux allows (255 bytes; a Cyrillic letter takes two).",
        "personal-vault" => "The Personal Vault is locked separately and is not synced.",
        "shared" => "A shortcut to a shared file, or to a folder of your own OneDrive: only shortcuts to folders shared with you are synced.",
        "library" => "A shortcut to a SharePoint library: K1Drive does not sync libraries through a shortcut.",
        "onenote" => "A OneNote notebook, which is not a file.",
        "shown-at-shortcut" => "A folder inside a shared folder that has a shortcut of its own in your files: it is shown there.",
        "reserved-name" => "The name begins with .k1drive-, which K1Drive keeps for itself.",
        _ => "It is neither a file nor a folder K1Drive can show.",
    }
}
