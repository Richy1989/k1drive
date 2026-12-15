//! The cloud services built into the program (`CloudService`), and what an account's
//! folder opens its drive with (`DriveConnection`) (`docs/design/cloud-services.md` §7).
//!
//! **State owned:** none: an enum, and the parts of a connection that is not opened yet.
//!
//! **Answers for:** the one place each service is named: what `config.toml` calls it, and
//! which implementation of `CloudDrive` an account's drive is. A closed set: every place a
//! new service must answer is a `match` the compiler names.
//!
//! **Tested without the rest:** by the tests of `config` (the word in `config.toml`), by
//! every test that opens a drive, and:
// test: a_drive_opened_alone_answers_a_throttled_request_at_once

use std::sync::Arc;

use konedrive_cloud::reachability::Reachability;
use konedrive_cloud::transfer_pool::TransferPool;
use konedrive_cloud::CloudDrive;
use konedrive_oauth::token::TokenSource;
use konedrive_onedrive::drive::{DriveClient, RetryPolicy};
use konedrive_onedrive::sign_in::Endpoints;
use konedrive_onedrive::OneDrive;
use konedrive_proxy::http_client::HttpClient;
use konedrive_proxy::proxy_setting::ProxySetting;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

/// A cloud service the program can sync with: what `config.toml`'s `service` names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CloudService {
    /// Microsoft OneDrive, through Microsoft Graph. An account whose `service` is absent
    /// is one.
    #[default]
    OneDrive,
}

impl CloudService {
    /// The connection to the drive of the account `tokens` are of, through `http`, at the
    /// service's addresses (`endpoints`: tests point them at a mock).
    pub fn connect(self, endpoints: &Endpoints, tokens: Arc<dyn TokenSource>, http: &HttpClient) -> DriveConnection {
        match self {
            CloudService::OneDrive => DriveConnection::OneDrive(DriveClient::new(endpoints.graph.clone(), tokens, http)),
        }
    }
}

/// What an account's drive is opened with, before it reports into a transfer pool and a
/// reachability: the service's client, on the account's tokens. Cheap to clone.
#[derive(Clone)]
pub enum DriveConnection {
    OneDrive(DriveClient),
}

impl DriveConnection {
    /// The drive, reporting into `pool` and `reachability`, the account's.
    pub fn open(&self, pool: Arc<TransferPool>, reachability: Arc<Reachability>) -> Arc<dyn CloudDrive> {
        match self {
            DriveConnection::OneDrive(client) => Arc::new(OneDrive::new(client.clone().with_pool(pool).with_reachability(reachability))),
        }
    }

    /// The drive with a transfer pool and a reachability of its own, which nothing else
    /// uses: for the account's own questions (who is signed in, which drive it is, its
    /// quota). A request the service throttles is answered at once, not waited out: the
    /// account page and a sign-in show what came back.
    pub fn open_alone(&self) -> Arc<dyn CloudDrive> {
        match self {
            DriveConnection::OneDrive(client) => Arc::new(OneDrive::new(client.clone().with_retry(RetryPolicy { attempts: 1, ..RetryPolicy::default() }))),
        }
    }

    /// The changes of the proxy the drive's requests go through.
    pub fn proxy_changes(&self) -> watch::Receiver<ProxySetting> {
        match self {
            DriveConnection::OneDrive(client) => client.http().resolver().changes(),
        }
    }
}

#[cfg(test)]
mod tests;
