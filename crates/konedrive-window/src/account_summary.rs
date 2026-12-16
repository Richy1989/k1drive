//! Every account as it is now, in a few facts: who it is, the state of its sync, what needs the
//! user and how full its drive is ([`summary`]). The sidebar lists them; the head of the page
//! shows the one chosen.

use slint::Color;

use crate::account_list::AccountList;
use crate::account_record::AccountRecord;
use crate::account_status::{icon, AccountStatus};
use crate::{data_size, issues_view, AccountSummary, QuotaLevel};

/// The share of the space used from which a OneDrive is nearly full.
const NEARLY_FULL: f64 = 0.9;

/// `QuotaState` of a drive with no storage limit.
pub(crate) const UNLIMITED: &str = "unlimited";

/// How full a drive is that uses `used` bytes of `total`, 0 while the total is not known or
/// where the drive has no limit (`unlimited`); `full` is the daemon's word that an upload found
/// no room, which holds whatever the numbers say.
pub fn quota_level(used: u64, total: u64, unlimited: bool, full: bool) -> QuotaLevel {
    if full || (total > 0 && used >= total) {
        QuotaLevel::Full
    } else if unlimited {
        QuotaLevel::Unlimited
    } else if total == 0 {
        QuotaLevel::Unknown
    } else if used as f64 >= total as f64 * NEARLY_FULL {
        QuotaLevel::NearlyFull
    } else {
        QuotaLevel::Normal
    }
}

/// The colours an avatar may have.
const AVATAR_COLORS: [(u8, u8, u8); 8] = [
    (0xe9, 0x3a, 0x9a),
    (0x9b, 0x59, 0xb6),
    (0x3d, 0xae, 0xe9),
    (0x16, 0xa0, 0x85),
    (0x27, 0xae, 0x60),
    (0xf6, 0x74, 0x00),
    (0xda, 0x44, 0x53),
    (0x1d, 0x99, 0xf3),
];

/// The letters of an avatar and its colour: the first letters of the first and the last word,
/// on a colour of the name's own.
pub fn avatar(name: &str) -> (String, Color) {
    let words: Vec<&str> = name.split_whitespace().collect();
    let first = |word: &&str| word.chars().next().into_iter().flat_map(char::to_uppercase);
    let initials: String = match words.as_slice() {
        [] => String::new(),
        [only] => first(only).collect(),
        [one, .., last] => first(one).chain(first(last)).collect(),
    };
    // FNV-1a: the same name has the same colour every time.
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193));
    let (red, green, blue) = AVATAR_COLORS[hash as usize % AVATAR_COLORS.len()];
    (initials, Color::from_rgb_u8(red, green, blue))
}

/// `record` at `now` (unix seconds).
pub fn summary(record: &AccountRecord, now: i64) -> AccountSummary {
    let status = AccountStatus::of(record, now);
    let (initial, color) = avatar(record.label());
    let used = record.account.quota_used;
    let total = record.account.quota_total;
    let unlimited = record.account.quota_state == UNLIMITED;
    // The bar says what the sizes under it say, also when the daemon calls OneDrive full first.
    let quota_part = if total > 0 { (used as f64 / total as f64).clamp(0.0, 1.0) as f32 } else { 0.0 };
    let size = |bytes: u64| if total > 0 { data_size::text(bytes) } else { String::new() };
    // A drive with no limit has the space used and nothing left to say.
    let used_text = if unlimited && total == 0 { data_size::text(used) } else { size(used) };
    AccountSummary {
        id: record.id.as_str().into(),
        label: record.label().into(),
        service: record.account.service.name().into(),
        email: record.account.email.as_str().into(),
        initial: initial.into(),
        color,
        state: status.state.as_str().into(),
        icon: icon(status.state).into(),
        headline: status.headline.into(),
        issues: issues_view::badge(Some(record)),
        quota_level: quota_level(used, total, unlimited, record.queue.quota_full),
        quota_part,
        quota_used: used_text.into(),
        quota_left: size(total.saturating_sub(used)).into(),
    }
}

/// Every account of `list`, in its order.
pub fn summaries(list: &AccountList, now: i64) -> Vec<AccountSummary> {
    list.records().iter().map(|record| summary(record, now)).collect()
}

#[cfg(test)]
mod tests;
