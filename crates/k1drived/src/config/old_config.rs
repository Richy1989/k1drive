//! A `config.toml` an earlier version wrote, made today's at the start: the one place that
//! knows an earlier format of it (`docs/design/accounts.md` §4.1). [`make_current`] runs
//! before the file is read, under its lock, and writes the file once; today's file goes
//! through it untouched.
//!
//! What it changes, by the releases that wrote the format:
//!
//! - 0.2.0 to 0.3.1: an account has no `service`, being OneDrive's: it gets
//!   `service = "onedrive"`.
//!
//! A key today's format does not have is left to the read, which ignores it; it goes at the
//! next write.
// test: an_account_without_its_service_gets_onedrives_and_the_rest_stays
// test: a_file_of_today_and_one_that_is_not_toml_are_not_written
// test: a_file_today_s_read_would_refuse_is_not_written

use std::path::Path;

use super::atomic::write_atomic;

/// Makes the file at `file` today's. Nothing for a missing file, one that is today's
/// already, or one that is not TOML or that today's read would refuse made today's: the read
/// then refuses it as it is, and it is not written (§4.2). The error says why it could
/// not be written.
pub(super) fn make_current(file: &Path) -> Result<(), String> {
    let Ok(text) = std::fs::read_to_string(file) else { return Ok(()) };
    let Ok(mut config) = text.parse::<toml::Table>() else { return Ok(()) };
    let mut changed = false;
    if let Some(toml::Value::Array(accounts)) = config.get_mut("accounts") {
        for account in accounts.iter_mut().filter_map(toml::Value::as_table_mut) {
            if !account.contains_key("service") {
                account.insert("service".into(), "onedrive".into());
                changed = true;
            }
        }
    }
    if !changed {
        return Ok(());
    }
    let failed = |e: &dyn std::fmt::Display| format!("{} cannot be made today's: {e}", file.display());
    let text = toml::to_string(&config).map_err(|e| failed(&e))?;
    if toml::from_str::<super::Config>(&text).is_err() {
        return Ok(());
    }
    write_atomic(file, text.as_bytes()).map_err(|e| failed(&e))?;
    tracing::info!("{}: an earlier version's, made today's", file.display());
    Ok(())
}

#[cfg(test)]
mod tests;
