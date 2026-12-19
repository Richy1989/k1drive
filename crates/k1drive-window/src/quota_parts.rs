//! What of an account's quota used is not the files of its folder: the items the Space page adds
//! to the drive's root, so that the chart adds up to the quota ([`QuotaParts`]). The recycle bin
//! and the other services are the service's own figures (`Account.QuotaInRecycleBin`,
//! `QuotaInOtherServices`); what is left is the rest ([`QuotaRest`]).

/// The quota as the account last read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct QuotaReading {
    /// `QuotaUsed`: 0 until read.
    pub used: u64,
    /// `QuotaTotal`: 0 while not known, and for an account with no limit.
    pub total: u64,
    pub in_recycle_bin: u64,
    pub in_other_services: u64,
}

impl QuotaReading {
    /// The account told it: the limit or what is used.
    pub fn is_told(&self) -> bool {
        self.used > 0 || self.total > 0
    }
}

/// What is left of the quota used beyond the files, the recycle bin and the other services.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuotaRest {
    /// The quota was not read yet: nothing of it is shown.
    NotRead,
    /// What the quota counts beyond them: older versions of files, and what the folder does not
    /// show.
    Beyond(u64),
    /// The files take more than the quota says is used: some are not counted for this account
    /// (a file of another person in a shared folder), or the quota was read before the latest
    /// uploads. No rest is shown then.
    FilesTakeMore,
}

/// The items of the drive's root beyond its files, in bytes; 0 for one that is not shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct QuotaParts {
    pub recycle_bin: u64,
    pub other_services: u64,
    pub versions_and_other: u64,
}

/// What is left of `reading` beyond `files` bytes of files in the cloud.
pub fn decide_rest(reading: QuotaReading, files: u64) -> QuotaRest {
    if reading.used == 0 {
        return QuotaRest::NotRead;
    }
    let counted = files.saturating_add(reading.in_recycle_bin).saturating_add(reading.in_other_services);
    match reading.used.checked_sub(counted) {
        Some(rest) => QuotaRest::Beyond(rest),
        None => QuotaRest::FilesTakeMore,
    }
}

/// The items the root shows beyond `files` bytes of files in the cloud.
pub fn parts_of(reading: QuotaReading, files: u64) -> QuotaParts {
    match decide_rest(reading, files) {
        QuotaRest::NotRead => QuotaParts::default(),
        QuotaRest::Beyond(rest) => QuotaParts { recycle_bin: reading.in_recycle_bin, other_services: reading.in_other_services, versions_and_other: rest },
        QuotaRest::FilesTakeMore => QuotaParts { recycle_bin: reading.in_recycle_bin, other_services: reading.in_other_services, versions_and_other: 0 },
    }
}

#[cfg(test)]
mod tests;
