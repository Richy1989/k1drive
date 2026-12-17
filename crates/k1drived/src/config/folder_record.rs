//! The folder an account has, recorded once more in its own directory
//! (`accounts/<id>/folder.toml`) as `config.toml` records it: what the start's clean-up gives
//! back once the account is gone from `config.toml` (`docs/design/accounts.md` §4.4).
//! `config.toml` stays the folder's record for everything else.

use std::path::Path;

use super::RootConfig;

/// Records `root` in `file`, or removes the file for no folder; nothing is written where the
/// file says so already. The error says what could not be done.
pub(crate) fn write(file: &Path, root: Option<&RootConfig>) -> Result<(), String> {
    if read(file).is_ok_and(|recorded| recorded.as_ref() == root) {
        return Ok(());
    }
    let written = match root {
        Some(root) => toml::to_string(root).map_err(anyhow::Error::from).and_then(|text| super::atomic::write_atomic(file, text.as_bytes())),
        None => match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        },
    };
    written.map_err(|e| format!("cannot record the account's folder in {}: {e}", file.display()))
}

/// The folder `file` records; none where there is no file. A file that cannot be read, or
/// read as a record, is the error: what it records is not known, which is not "no folder".
pub(crate) fn read(file: &Path) -> Result<Option<RootConfig>, String> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {}: {e}", file.display())),
    };
    toml::from_str(&text).map(Some).map_err(|e| format!("cannot read {} as the record of a folder: {e}", file.display()))
}

#[cfg(test)]
mod tests;
