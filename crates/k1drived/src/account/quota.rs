//! The quota of one account's drive: one copy, served by `io.github.kartas39.K1Drive.Account`
//! (`QuotaUsed`, `QuotaTotal`, `QuotaRemaining`, `QuotaState`), whoever reads it — the
//! account's info (a sign-in, `RefreshInfo`) or the uploads' space check (`Folder.Refresh`, a
//! refused upload, the check every 30 minutes, `sync_parts::cloud_space`). Between two reads the
//! bytes uploaded come off `QuotaRemaining` and are added to `QuotaUsed`. Its figures
//! ([`QuotaFigures`]) are kept in the account's state ([`AccountSnapshot`]), and cached in
//! `account.json` at every read.

use std::sync::Arc;

use k1drive_cloud::{Quota as CloudQuota, QuotaState};
use serde::{Deserialize, Serialize};

use crate::clock::unix_now;
use crate::account::state::{AccountSnapshot, StateHandle};

/// The quota as last read, whoever read it: the one shape it has in the account's state and
/// in `account.json`, whose keys are the fields' with `quota_` before them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaFigures {
    /// `QuotaUsed`; 0 until read.
    #[serde(rename = "quota_used")]
    pub used: u64,
    /// `QuotaTotal`; 0 until read.
    #[serde(rename = "quota_total")]
    pub total: u64,
    /// `QuotaRemaining`: the cloud's `remaining`, less what went up since.
    #[serde(rename = "quota_remaining")]
    pub remaining: u64,
    /// `QuotaState`: `normal`, `nearing`, `critical`, `exceeded` or `unlimited`; empty until
    /// read.
    #[serde(rename = "quota_state")]
    pub state: String,
    /// Unix seconds of the last read; 0 for none. Not on the bus.
    #[serde(rename = "quota_read_at")]
    pub read_at: i64,
    /// `QuotaInRecycleBin`: what the recycle bin takes of `used`; 0 until read, and when the
    /// last read did not say it. Absent from the `account.json` of 0.4.0 and before: 0 there.
    #[serde(rename = "quota_in_recycle_bin", default)]
    pub in_recycle_bin: u64,
    /// `QuotaInOtherServices`: what the account's other services take of `used` (Google
    /// Drive's Gmail and Google Photos); 0 until read, and for a service that does not say.
    /// Absent from the `account.json` of 0.4.0 and before: 0 there.
    #[serde(rename = "quota_in_other_services", default)]
    pub in_other_services: u64,
}

impl QuotaFigures {
    /// `quota`, read at `at`: `used` and `total` when the cloud gave them (a total of 0 is
    /// none given, but for a drive with no limit, whose `used` is taken), `remaining`, `state`
    /// and `in_other_services` likewise. The recycle bin is empty when it is not said.
    pub(crate) fn read(&mut self, quota: &CloudQuota, at: i64) {
        if quota.total > 0 || quota.state == QuotaState::Unlimited {
            self.total = quota.total;
            self.used = quota.used;
        }
        if let Some(remaining) = quota.remaining {
            self.remaining = remaining;
        }
        if quota.state != QuotaState::NotSaid {
            self.state = quota.state.as_str().to_owned();
        }
        self.in_recycle_bin = quota.in_recycle_bin.unwrap_or(0);
        if let Some(in_other_services) = quota.in_other_services {
            self.in_other_services = in_other_services;
        }
        self.read_at = at;
    }

    /// `bytes` went up: they come off what is left and are added to what is used, once a read
    /// has said what is left.
    fn uploaded(&mut self, bytes: u64) {
        if self.read_at > 0 {
            self.remaining = self.remaining.saturating_sub(bytes);
            self.used = self.used.saturating_add(bytes);
        }
    }

    /// The figures as a read gives them.
    pub(crate) fn as_cloud_quota(&self) -> CloudQuota {
        CloudQuota {
            total: self.total,
            used: self.used,
            remaining: (self.read_at > 0).then_some(self.remaining),
            state: QuotaState::parse(&self.state),
            in_recycle_bin: (self.read_at > 0).then_some(self.in_recycle_bin),
            in_other_services: (self.read_at > 0).then_some(self.in_other_services),
        }
    }
}

/// What a read writes beside the state: the account's cache, which keeps the quota across
/// restarts. `None` keeps it nowhere (a test, a tool).
pub(crate) type Keep = Arc<dyn Fn(&AccountSnapshot) + Send + Sync>;

/// The account's one quota. Cheap to clone: every clone is the same quota.
#[derive(Clone)]
pub struct Quota {
    state: StateHandle,
    keep: Option<Keep>,
}

impl Quota {
    /// The quota in `state`, the account's, cached by `keep` at every read.
    pub fn new(state: StateHandle, keep: Option<Keep>) -> Self {
        Self { state, keep }
    }

    /// A quota of its own, kept nowhere: for a folder with no account (tests).
    #[cfg(test)]
    pub(crate) fn detached() -> Self {
        Self::new(StateHandle::new(AccountSnapshot::default()), None)
    }

    /// The account state the quota is kept in.
    pub(crate) fn state(&self) -> &StateHandle {
        &self.state
    }

    /// A read of the quota, now: every figure it gave replaces the last one, and what it did
    /// not give keeps its last value, but for the recycle bin, which is empty then.
    pub(crate) fn read(&self, quota: &CloudQuota) {
        self.read_at(quota, unix_now());
    }

    /// As [`read`](Self::read), made at `at` (unix seconds).
    pub(crate) fn read_at(&self, quota: &CloudQuota, at: i64) {
        self.state.update(|s| s.quota.read(quota, at));
        if let Some(keep) = &self.keep {
            keep(&self.state.get());
        }
    }

    /// The last read, if it was made within `seconds` of now: what a refusal of another
    /// upload may use instead of asking again. Its figures are the quota's now.
    pub(crate) fn read_within(&self, seconds: i64) -> Option<CloudQuota> {
        let quota = self.state.get().quota;
        (quota.read_at > 0 && unix_now() - quota.read_at < seconds).then(|| quota.as_cloud_quota())
    }

    /// `bytes` went up: they come off what is left and are added to what is used, once a read
    /// has said what is left.
    pub(crate) fn uploaded(&self, bytes: u64) {
        if bytes == 0 {
            return;
        }
        self.state.update(|s| s.quota.uploaded(bytes));
    }
}

#[cfg(test)]
mod tests;
