//! Who a token signs in as ([`CloudIdentity`], [`AccountKind`]) and how full its drive is
//! ([`Quota`]).
//!
//! **State owned:** none; values the implementation makes of an answer.
//!
//! **Tested without the rest:** a quota state's word and an account's kind's, read and written.
// test: a_quota_state_is_read_from_its_word_and_an_unknown_one_is_not_said
// test: an_account_kind_is_read_from_its_word

/// Who a token signs in as: the person's name and address, where the service gives them, and the
/// kind of account it is, where the service says it. The drive it reaches, the account's identity
/// (`docs/design/accounts.md` §2), is read alone (`CloudDrive::read_drive_id`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudIdentity {
    /// Empty where the service gives none.
    pub display_name: String,
    /// The account's address; empty where the service gives none.
    pub address: String,
    /// `None` where the service does not say it.
    pub kind: Option<AccountKind>,
}

/// Whose account signed in (`docs/design/account-drives.md` §2.1): a person's own, or one an
/// organization gives (Microsoft's work or school account). An organization's may need its
/// administrator's approval for what reaches other people's files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountKind {
    Personal,
    Organization,
}

impl AccountKind {
    /// The word: `personal` or `organization`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::Organization => "organization",
        }
    }

    /// What the word says; any other is none.
    pub fn parse(word: &str) -> Option<Self> {
        [Self::Personal, Self::Organization].into_iter().find(|kind| kind.as_str() == word)
    }
}

/// How full the drive is, as the service says: what the account page shows and what a full
/// drive is decided by. `remaining` is the service's own figure where it gives one; for a
/// service that gives only the limit and the usage (Google Drive), the limit less the usage,
/// made by its implementation. A drive with no limit has `total` 0 and the state
/// [`QuotaState::Unlimited`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Quota {
    pub total: u64,
    pub used: u64,
    /// `None` where the service left it out.
    pub remaining: Option<u64>,
    pub state: QuotaState,
    /// What the files in the drive's recycle bin take of `used`; `None` where the service left
    /// it out.
    pub in_recycle_bin: Option<u64>,
    /// What the account's other services take of `used`, where the drive shares its storage with
    /// them (Google Drive's with Gmail and Google Photos); `None` where the service does not say.
    pub in_other_services: Option<u64>,
}

/// How near the drive is to full, in Graph's words, which the bus publishes
/// (`Account.QuotaState`); and `unlimited` for a drive with no limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QuotaState {
    Normal,
    Nearing,
    Critical,
    Exceeded,
    /// The drive has no limit: it is never full (Google Drive's `storageQuota` with no
    /// `limit`).
    Unlimited,
    /// The service said none, or a word not known here.
    #[default]
    NotSaid,
}

impl QuotaState {
    /// The word: `normal`, `nearing`, `critical`, `exceeded`, `unlimited`, or empty.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Nearing => "nearing",
            Self::Critical => "critical",
            Self::Exceeded => "exceeded",
            Self::Unlimited => "unlimited",
            Self::NotSaid => "",
        }
    }

    /// What the service's word says; an unknown word is [`NotSaid`](Self::NotSaid).
    pub fn parse(word: &str) -> Self {
        [Self::Normal, Self::Nearing, Self::Critical, Self::Exceeded, Self::Unlimited].into_iter().find(|state| state.as_str() == word).unwrap_or(Self::NotSaid)
    }
}

#[cfg(test)]
mod tests;
