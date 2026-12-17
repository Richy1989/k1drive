//! Daemon configuration (`~/.config/k1drive/config.toml`, version 2) and file locations.
//!
//! One [`ConfigStore`] owns the file: it loads it, holds back accounts that collide
//! ([`Config::holds`]), and runs every
//! read-modify-write under one lock ([`ConfigStore::update`]).
//!
//! - `config_trouble` — why an account is held back, and what `Accounts.LastError` says;
//! - `paths` — where the daemon's files are, and each account's;
//! - `ids` — [`AccountId`] and [`DriveId`];
//! - `model` — what the file holds, and the rules of what it may hold;
//! - `store` — [`ConfigStore`];
//! - `app_registration` — the app registration an account signs in with, and its tenant;
//! - `atomic` — one file replaced in one step;
//! - `old_config` — a file an earlier version wrote, made today's at the start: the one
//!   place that knows an earlier format.

mod app_registration;
mod atomic;
mod config_trouble;
pub(crate) mod folder_record;
mod ids;
mod model;
mod old_config;
mod paths;
mod store;

pub use app_registration::{
    AppRegistration, Tenant, DEFAULT_CLIENT_ID, INVALID_CLIENT_ID, INVALID_TENANT, TENANT_WITHOUT_CLIENT_ID,
};
pub(crate) use atomic::write_atomic;
pub use config_trouble::{AccountHold, ConfigTrouble};
pub use ids::{AccountId, DriveId};
pub use model::{DOWNLOAD_AFTER, 
    check_label, signed_in_label, AccountConfig, Config, HoldSettings, Mode, OnBattery, RootConfig, SecretStoreKind,
    SecretStoreSetting,
    TransfersConfig, DEFAULT_FREE_SPACE_RESERVE_GB, FALLBACK_LABEL,
};
pub use paths::{AccountPaths, Paths};
pub use store::{ConfigError, ConfigStore, WriteStanding};

#[cfg(test)]
mod tests;
