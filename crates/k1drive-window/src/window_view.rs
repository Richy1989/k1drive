//! The window around the pages: which page shows ([`shows`], [`resolve`]), and what a dialog
//! about an account says of it ([`dialog_text`]).

use crate::account_connection::UnsentPurpose;
use crate::account_list::AccountList;
use crate::account_record::AccountRecord;
use crate::app::BrowserWait;
use crate::app_registration::own_registration_hint;
use crate::data_size;
use crate::sign_in_wait::BrowserSignIn;

pub const SIGN_IN: &str = "signIn";
pub const STATUS: &str = "status";
pub const ISSUES: &str = "issues";
pub const SPACE: &str = "space";
pub const ACCOUNT_SETTINGS: &str = "accountSettings";
pub const SETTINGS: &str = "settings";

/// The dialog that asks how an account being added syncs, before its sign-in.
pub const MODE_CHOICE: &str = "modeChoice";
/// The dialog that adds an account with an app registration of the user's own.
pub const OWN_APPLICATION: &str = "ownApplication";
/// The dialog that changes the app registration of the account shown.
pub const APP_REGISTRATION: &str = "appRegistration";
/// The dialog that adds a Google Drive: the app registration of the user's own it signs in with.
pub const GOOGLE_DRIVE: &str = "googleDrive";
/// The dialog that adds a Nextcloud: the address of its server.
pub const NEXTCLOUD: &str = "nextcloud";
/// The dialog that changes the app registration of the Google Drive account shown.
pub const GOOGLE_REGISTRATION: &str = "googleRegistration";
/// The window's own dialog where an account's folder is typed, when the desktop has no dialog
/// to pick it with; for Use Another Folder, the second.
pub const TYPED_FOLDER: &str = "typedFolder";
pub const TYPED_ANOTHER_FOLDER: &str = "typedAnotherFolder";
/// The window's own message that the folder picked for an account cannot be its folder: what
/// to choose instead, and what is wrong with this one; for Use Another Folder, the second.
pub const REFUSED_FOLDER: &str = "refusedFolder";
pub const REFUSED_ANOTHER_FOLDER: &str = "refusedAnotherFolder";

/// What there is to show: the service, an account chosen, a folder of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Presence {
    pub has_service: bool,
    pub has_account: bool,
    pub has_folder: bool,
}

impl Presence {
    pub fn of(list: &AccountList) -> Self {
        let current = list.current();
        Self {
            has_service: list.service_available,
            has_account: current.is_some(),
            has_folder: current.is_some_and(|record| !record.folder.path.is_empty()),
        }
    }
}

/// Whether the page `name` has something to show: with no account, adding one; with no
/// service, Status; with no folder, Status and Account Settings.
pub fn shows(name: &str, presence: Presence) -> bool {
    match name {
        SIGN_IN => presence.has_service,
        STATUS => !presence.has_service || presence.has_account,
        ISSUES | SPACE => presence.has_service && presence.has_folder,
        ACCOUNT_SETTINGS => presence.has_service && presence.has_account,
        SETTINGS => true,
        _ => false,
    }
}

/// The page shown for `name`: it, or when it has nothing to show the account's Status, or with
/// no account adding one. `None` for a name that is no page.
pub fn resolve(name: &str, presence: Presence) -> Option<&'static str> {
    let page = [SIGN_IN, STATUS, ISSUES, SPACE, ACCOUNT_SETTINGS, SETTINGS].into_iter().find(|page| *page == name)?;
    if shows(page, presence) {
        return Some(page);
    }
    Some(if presence.has_service && !presence.has_account { SIGN_IN } else { STATUS })
}

/// Unpin All's question.
pub fn unpin_question(record: &AccountRecord) -> String {
    let size = data_size::text(record.folder.pinned_bytes);
    if record.folder.pinned_count == 1 {
        format!("1 item ({size}) is no longer always kept on this device. Its files stay downloaded until you free up space.")
    } else {
        format!(
            "{} items ({size}) are no longer always kept on this device. Their files stay downloaded until you free up space.",
            record.folder.pinned_count
        )
    }
}

/// A question whose answer leaves the folder behind: first how many items made here wait to be
/// sent ([`waiting_to_be_sent`]), then the question. Built again at every change: while the
/// question is open the count is read again as the upload queue moves (`App`), and the line
/// goes once nothing waits.
fn unsent_first(record: &AccountRecord, question: String) -> String {
    let unsent = record.unsent.get(&UnsentPurpose::Prompt).copied().unwrap_or(0);
    match waiting_to_be_sent(unsent, record.account.service.name(), "If you go on") {
        Some(first) => format!("{first}\n\n{question}"),
        None => question,
    }
}

/// What `UploadQueue.UnsentCount` says, `unsent` items of this device that wait to be sent to
/// `cloud`, said before what `going_on` leaves them unsent; `None` for none. Not "uploaded": a
/// deletion or a rename is sent, not uploaded.
pub fn waiting_to_be_sent(unsent: u64, cloud: &str, going_on: &str) -> Option<String> {
    let kinds = "new or changed files and folders, renames, deletions";
    match unsent {
        0 => None,
        1 => Some(format!("1 item is waiting to be sent to {cloud}: {kinds}. {going_on}, it is not sent.")),
        count => Some(format!("{count} items are waiting to be sent to {cloud}: {kinds}. {going_on}, they are not sent.")),
    }
}

/// The card over the window while a sign-in the window asked for waits in the browser: its
/// title, and what it waits for, with what Cancel leaves. The company in what the sign-in asks,
/// the service in the rest.
pub fn browser_wait_text(wait: &BrowserWait) -> (String, String) {
    let company = wait.service.company();
    let cloud = wait.service.name();
    let (title, text) = match wait.kind {
        BrowserSignIn::Adding => {
            ("Sign In in Your Browser", format!("K1Drive waits until you sign in to {company} in your browser. Cancel adds no account."))
        }
        BrowserSignIn::Again => (
            "Sign In in Your Browser",
            format!("K1Drive waits until you sign in to {company} again in your browser. Cancel leaves the account signed out."),
        ),
        BrowserSignIn::TwoWay => (
            "Allow Two-Way Sync in Your Browser",
            format!("K1Drive waits until you allow it, in your browser, to change your files in {cloud}. Cancel keeps the folder read-only."),
        ),
        BrowserSignIn::Registration => (
            "Sign In with the New App Registration",
            format!(
                "K1Drive waits until you sign in to {company} with the new app registration in your browser. Cancel keeps the app \
                 registration the account has."
            ),
        ),
        BrowserSignIn::AllFiles => (
            "Allow Access in Your Browser",
            "K1Drive waits until you allow it, in your browser, to reach the files shared with you and your organization's \
             libraries. Cancel keeps this account to its own files."
                .to_owned(),
        ),
    };
    let text = if wait.own_registration { format!("{text} {}", own_registration_hint(wait.service)) } else { text };
    (title.to_owned(), text)
}

/// What the dialog `kind`, asked about `record`, says of it; empty for a dialog whose words are
/// all its own. The service's log is `journal`, empty until it is read.
pub fn dialog_text(kind: &str, record: Option<&AccountRecord>, journal: &str) -> String {
    match (kind, record) {
        ("serviceLog", _) => journal.to_owned(),
        ("unpinAll", Some(record)) => unpin_question(record),
        ("anotherFolder", Some(record)) => {
            let question = if record.folder.path.is_empty() {
                String::new()
            } else {
                format!(
                    "You choose an empty folder, and your {} moves there: files download again when you open them. K1Drive \
                     stops syncing {} and leaves the files downloaded so far, and your own, there as local files. Until you choose \
                     a folder, nothing changes.",
                    record.account.service.name(),
                    record.folder.path
                )
            };
            unsent_first(record, question)
        }
        ("disconnect", Some(record)) => {
            let cloud = record.account.service.name();
            let question = if record.folder.path.is_empty() {
                format!("K1Drive signs out of this account and forgets it on this device. Nothing in {cloud} is deleted.")
            } else {
                format!(
                    "K1Drive stops syncing {} and signs out of the account. The files downloaded so far, and your own, stay there as \
                     local files; the rest are only in {cloud}. Nothing in {cloud} is deleted.",
                    record.folder.path
                )
            };
            unsent_first(record, question)
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests;
