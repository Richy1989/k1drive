//! The notice that asks about the removals of a folder shared with the account, one per folder
//! ([`RemovalsNotices`]): what was removed here is still in its owner's drive, and the notice's
//! two buttons answer for it. It stands until it is answered or closed, follows the count, and
//! goes by itself when nothing waits any more: the folder itself was removed here, or the answer
//! came another way.
//!
//! What is done with it ([`decide_removals_notice`]), by what is shown and what waits:
//!
//! 1. nothing waits: the notice shown, if one was, is closed.
//! 2. none was shown, and the removals have not stood [`REMOVALS_NOTICE_DELAY`] yet: nothing. A
//!    folder removed whole is gone by then.
//! 3. none was shown, and they have: it is shown.
//! 4. more wait than it says: it is shown with the new count, also when the person closed it.
//! 5. fewer wait than it says: it says so where it still is, and is not shown again.
//! 6. as many as it says: nothing.
//
// test: a_notice_is_closed_once_nothing_waits
// test: the_first_is_shown_once_the_removals_have_stood
// test: a_count_that_grew_is_shown_and_one_that_fell_only_changes_the_notice

use std::collections::HashMap;
use std::time::{Duration, Instant};

use k1drive_dbus::rows::RemovalsToConfirm;
use zbus::zvariant::OwnedObjectPath;

use crate::account_list::AccountList;
use crate::account_record::AccountRecord;
use crate::folder_text;
use crate::notifier::Notice;

/// How long removals stand before the first notice of them.
pub const REMOVALS_NOTICE_DELAY: Duration = Duration::from_secs(2);

/// What is done with a shared folder's notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovalsNotice {
    Nothing,
    /// Shown, in the place of the one that is.
    Show,
    /// Changed where it still is.
    Update,
    Close,
}

/// What is done with the notice of a shared folder that last said `shown` items, none for one not
/// shown yet, when `waiting` items wait and have since `since`.
pub fn decide_removals_notice(shown: Option<u32>, waiting: u32, since: Instant, now: Instant) -> RemovalsNotice {
    match shown {
        Some(_) if waiting == 0 => RemovalsNotice::Close,
        None if waiting == 0 || now.duration_since(since) < REMOVALS_NOTICE_DELAY => RemovalsNotice::Nothing,
        None => RemovalsNotice::Show,
        Some(shown) if waiting > shown => RemovalsNotice::Show,
        Some(shown) if waiting < shown => RemovalsNotice::Update,
        Some(_) => RemovalsNotice::Nothing,
    }
}

/// A change of the notices shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoticeChange {
    Show(Notice),
    Update(Notice),
    Close { account: OwnedObjectPath, shared_folder: String },
}

/// One shared folder in which removals wait.
#[derive(Debug, Clone, Copy)]
struct Waiting {
    since: Instant,
    /// The count its notice last said.
    shown: Option<u32>,
}

/// Every account's notices of removals, by the account and the shared folder's path.
#[derive(Debug, Default)]
pub struct RemovalsNotices {
    waiting: HashMap<(OwnedObjectPath, String), Waiting>,
}

impl RemovalsNotices {
    /// What changes at `now`, by what every account of `list` says waits. An account whose
    /// folder does not answer says nothing, and its notices stay.
    pub fn follow(&mut self, list: &AccountList, now: Instant) -> Vec<NoticeChange> {
        let several = list.records().len() > 1;
        let mut changes = Vec::new();
        for record in list.records().iter().filter(|record| record.sync_available) {
            for removals in &record.queue.removals_to_confirm {
                let key = (record.path.clone(), removals.path.clone());
                let waiting = self.waiting.entry(key).or_insert(Waiting { since: now, shown: None });
                let change = match decide_removals_notice(waiting.shown, removals.count, waiting.since, now) {
                    RemovalsNotice::Show => NoticeChange::Show(notice(record, removals, several)),
                    RemovalsNotice::Update => NoticeChange::Update(notice(record, removals, several)),
                    RemovalsNotice::Nothing | RemovalsNotice::Close => continue,
                };
                waiting.shown = Some(removals.count);
                changes.push(change);
            }
        }
        self.waiting.retain(|(account, shared_folder), waiting| {
            let count = match list.record(account.as_str()) {
                Some(record) if !record.sync_available => return true,
                Some(record) => record.queue.removals_to_confirm.iter().find(|removals| removals.path == *shared_folder).map_or(0, |removals| removals.count),
                None => 0,
            };
            if decide_removals_notice(waiting.shown, count, waiting.since, now) == RemovalsNotice::Close {
                changes.push(NoticeChange::Close { account: account.clone(), shared_folder: shared_folder.clone() });
            }
            count > 0
        });
        changes
    }
}

/// The notice of `removals`, in a folder shared with the account of `record`.
fn notice(record: &AccountRecord, removals: &RemovalsToConfirm, several_accounts: bool) -> Notice {
    let name = folder_text::name(&removals.path);
    let (items, are) = if removals.count == 1 { ("1 item".to_owned(), "It is") } else { (format!("{} items", removals.count), "They are") };
    let title = format!("{name}: {items} removed here");
    Notice {
        event: "removalsWait",
        section: "removedFromShared",
        title: if several_accounts { format!("{title} — {}", record.label()) } else { title },
        text: format!("{are} still in {}. Delete for everyone the folder is shared with, or restore here?", record.owners_drive(&removals.path)),
        count: removals.count,
        account: Some(record.path.clone()),
        shared_folder: removals.path.clone(),
        ..Notice::default()
    }
}

#[cfg(test)]
mod tests;
