
use k1drive_text::CloudService;

use super::formats::shell_word;

/// What a command prints to start a sign-in with a device code: `to` says what the sign-in is
/// for, as a sentence begins ("To add the account"); the person enters `code` at `address`, on
/// any device, within `expires_in` seconds.
pub fn device_code_text(to: &str, code: &str, address: &str, expires_in: u32) -> String {
    let works_for = match expires_in {
        0..60 => count(expires_in, "second"),
        _ => count(expires_in / 60, "minute"),
    };
    format!("{to}, open this address on any device, enter the code {code}, and sign in. The code works for {works_for}:\n\n  {address}\n\n")
}

/// `n` `unit`s, in words: "1 minute", "15 minutes".
fn count(n: u32, unit: &str) -> String {
    if n == 1 {
        format!("1 {unit}")
    } else {
        format!("{n} {unit}s")
    }
}

/// One line of `account list`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountRow {
    /// The account's service (`Account.Service`).
    pub service: CloudService,
    pub id: String,
    pub label: String,
    pub email: String,
    pub state: String,
    pub mode: String,
    /// `Account.ClientId`: empty for K1Drive's app registration; `None` from a daemon that
    /// has no such property.
    pub client_id: Option<String>,
    /// `Folder.Path`: empty with no folder.
    pub folder: String,
    pub root_state: String,
}

/// What `account add` says once its sign-in has ended (`Accounts.SignInFinished`, with
/// `k1drive_dbus::sign_in`'s outcomes): `Ok` is printed, `Err` is what the command fails
/// with. A `cancelled` reaches here only when the command did not cancel: a newer sign-in
/// ended this one. `service` is the account's.
pub fn added_text(outcome: &str, message: &str, service: CloudService) -> Result<String, String> {
    use k1drive_dbus::sign_in::{ALREADY_ADDED, CANCELLED, FAILED, SIGNED_IN};
    match outcome {
        SIGNED_IN => Ok(format!(
            "Signed in. The account is called {message} (`k1drivectl account rename {} <label>` renames it).\n",
            shell_word(message)
        )),
        ALREADY_ADDED => Err(format!("this {} account is already added, as {message}. Nothing was added", service.name())),
        CANCELLED => Err("another sign-in replaced this one. Nothing was added".to_owned()),
        FAILED if !message.is_empty() => Err(format!("the account was not added: {message}")),
        FAILED => Err("the account was not added".to_owned()),
        other => Err(format!("the account was not added: the daemon answered {other:?} ({message})")),
    }
}

/// `account list` (`docs/design/desktop.md` §3): a table of every account, in the order they were added —
/// id, label, service, email, sign-in state, mode, app registration, and the folder with its
/// `Folder.State`.
pub fn account_list_text(rows: &[AccountRow]) -> String {
    if rows.is_empty() {
        return "No accounts yet. `k1drivectl account add` signs in to OneDrive, Google Drive or Nextcloud and adds one.\n".to_owned();
    }
    let none = || "\u{2014}".to_owned();
    let mut table = vec![["ID", "LABEL", "SERVICE", "EMAIL", "STATE", "MODE", "APP REGISTRATION", "FOLDER"].map(str::to_owned)];
    for row in rows {
        let email = if row.email.is_empty() { none() } else { row.email.clone() };
        let registration = match row.client_id.as_deref() {
            None => none(),
            _ if row.service.signs_in_with_password() => none(),
            Some("") => "K1Drive's own".to_owned(),
            Some(_) => "your own".to_owned(),
        };
        let folder = if row.folder.is_empty() { none() } else { format!("{} ({})", row.folder, row.root_state) };
        table.push([row.id.clone(), row.label.clone(), row.service.name().to_owned(), email, row.state.clone(), row.mode.clone(), registration, folder]);
    }
    let mut widths = [0; 8];
    for line in &table {
        for (width, cell) in widths.iter_mut().zip(line) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let mut out = String::new();
    for line in &table {
        let cells: Vec<String> = line.iter().zip(widths).map(|(cell, w)| format!("{cell:<w$}")).collect();
        out.push_str(cells.join("  ").trim_end());
        out.push('\n');
    }
    out
}

/// What `account remove` says it did: what was deleted, and what was kept — the folder, as
/// it is. The copies kept of files changed on both sides are files of the folder, and stay
/// with it. `service` is the account's.
pub fn removed_text(label: &str, folder: &str, service: CloudService) -> String {
    let mut out = format!(
        "Removed the account {label}: it is signed out, and its token, cached name and quota, list of \
         {} items, activity and conflicts list are deleted.\n",
        service.name()
    );
    if folder.is_empty() {
        out.push_str("It had no folder.\n");
    } else {
        out.push_str(&format!(
            "Kept: the folder {folder}, with the files that were downloaded and your own. A file that was \
             never downloaded is not in it.\n"
        ));
    }
    out
}

#[cfg(test)]
mod tests;
