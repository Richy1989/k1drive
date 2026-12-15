//! Who a token signs in as ([`CloudIdentity`]) and how full its drive is ([`Quota`]).
//!
//! **State owned:** none; values the implementation makes of an answer.
//!
//! **Tested without the rest:** a quota state's word, read and written.
// test: a_quota_state_is_read_from_its_word_and_an_unknown_one_is_not_said

/// Who a token signs in as: the person's name and address, where the service gives them. The
/// drive it reaches, the account's identity (`docs/design/accounts.md` §2), is read alone
/// (`CloudDrive::read_drive_id`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudIdentity {
    /// Empty where the service gives none.
    pub display_name: String,
    /// The account's address; empty where the service gives none.
    pub address: String,
}

/// How full the drive is, as the service says: what the account page shows and what a full
/// drive is decided by. `remaining` is the service's own figure, never `total - used`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Quota {
    pub total: u64,
    pub used: u64,
    /// `None` where the service left it out.
    pub remaining: Option<u64>,
    pub state: QuotaState,
}

/// How near the drive is to full, in Graph's words, which the bus publishes
/// (`Account.QuotaState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QuotaState {
    Normal,
    Nearing,
    Critical,
    Exceeded,
    /// The service said none, or a word not known here.
    #[default]
    NotSaid,
}

impl QuotaState {
    /// The word: `normal`, `nearing`, `critical`, `exceeded`, or empty.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Nearing => "nearing",
            Self::Critical => "critical",
            Self::Exceeded => "exceeded",
            Self::NotSaid => "",
        }
    }

    /// What the service's word says; an unknown word is [`NotSaid`](Self::NotSaid).
    pub fn parse(word: &str) -> Self {
        [Self::Normal, Self::Nearing, Self::Critical, Self::Exceeded].into_iter().find(|state| state.as_str() == word).unwrap_or(Self::NotSaid)
    }
}

#[cfg(test)]
mod tests;
