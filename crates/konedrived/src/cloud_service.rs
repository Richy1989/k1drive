//! What an account's service is made of in the daemon (`docs/design/cloud-services.md` §7): the
//! addresses of every service (`ServiceEndpoints`), what an account's folder opens its drive
//! with (`connect`, `DriveConnection`), and each service's own values of a sign-in
//! (`access_scopes`, `oauth_endpoints`, `redirect_host`). Which services there are is
//! `konedrive-cloud`'s `CloudService`. A sentence in the words of an account's service is said
//! through `ForService`, here, below every layer, as `Display` is; the sentences are
//! `crate::sentences`'s.
//!
//! **State owned:** none: the parts of a connection that is not opened yet.
//!
//! **Answers for:** the one place each service's crate is named. A closed set: every place a
//! new service must answer is a `match` the compiler names.
//!
//! **Tested without the rest:** by the tests of `config` (the word in `config.toml`), by
//! every test that opens a drive or signs in, and:
// test: a_drive_opened_alone_answers_a_throttled_request_at_once
// test: a_google_drive_opened_alone_answers_a_throttled_request_at_once
// test: each_service_signs_in_at_its_own_addresses_with_its_own_scopes

use std::fmt;
use std::sync::Arc;

use konedrive_cloud::reachability::Reachability;
use konedrive_cloud::transfer_pool::TransferPool;
use konedrive_cloud::CloudDrive;
use konedrive_google_drive::drive_api::{DriveApiClient, RetryPolicy as DriveApiRetryPolicy};
use konedrive_google_drive::GoogleDrive;
use konedrive_oauth::access_scopes::AccessScopes;
use konedrive_oauth::oauth_client::OAuthEndpoints;
use konedrive_oauth::token::TokenSource;
use konedrive_onedrive::drive::{DriveClient, RetryPolicy};
use konedrive_onedrive::OneDrive;
use konedrive_proxy::http_client::HttpClient;
use konedrive_proxy::proxy_setting::ProxySetting;
use tokio::sync::watch;
use url::Url;

pub use konedrive_cloud::CloudService;

/// A case of trouble whose sentence names the account's service. Its sentences are
/// `crate::sentences`'s; a layer below it says one through [`said`](ForService::said), as it
/// says any other through `Display`.
pub trait ForService {
    /// Writes the sentence for an account of `service`.
    fn say(&self, f: &mut fmt::Formatter<'_>, service: CloudService) -> fmt::Result;

    /// The sentence for an account of `service`, as a `Display`.
    fn said(&self, service: CloudService) -> Said<'_, Self> {
        Said(self, service)
    }
}

/// A case's sentence for an account of a service ([`ForService::said`]).
pub struct Said<'a, T: ?Sized>(&'a T, CloudService);

impl<T: ForService + ?Sized> fmt::Display for Said<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.say(f, self.1)
    }
}

/// The addresses of every service. Tests point them at a mock server.
#[derive(Debug, Clone)]
pub struct ServiceEndpoints {
    pub microsoft: konedrive_onedrive::sign_in::Endpoints,
    pub google: konedrive_google_drive::sign_in::Endpoints,
}

impl ServiceEndpoints {
    /// The services' own.
    pub fn real() -> Self {
        Self { microsoft: konedrive_onedrive::sign_in::Endpoints::microsoft(), google: konedrive_google_drive::sign_in::Endpoints::google() }
    }

    /// Every service under `base`, an address ending in `/`: Microsoft's sign-in and Graph
    /// at it, Google's sign-in at `authorize` and `token` under it and its API at it.
    pub fn at(base: &Url) -> Self {
        let under = |path: &str| base.join(path).expect("a relative path");
        Self {
            microsoft: konedrive_onedrive::sign_in::Endpoints { login: base.clone(), graph: base.clone() },
            google: konedrive_google_drive::sign_in::Endpoints { authorization: under("authorize"), token: under("token"), api: base.clone() },
        }
    }
}

/// The connection to the drive of `service` of the account `tokens` are of, through `http`,
/// at its `endpoints`.
pub fn connect(service: CloudService, endpoints: &ServiceEndpoints, tokens: Arc<dyn TokenSource>, http: &HttpClient) -> DriveConnection {
    match service {
        CloudService::OneDrive => DriveConnection::OneDrive(DriveClient::new(endpoints.microsoft.graph.clone(), tokens, http)),
        CloudService::GoogleDrive => DriveConnection::GoogleDrive(DriveApiClient::new(endpoints.google.api.clone(), tokens, http)),
    }
}

/// What an account of `service` asks for in each mode, and how a granted scope reads.
pub fn access_scopes(service: CloudService) -> &'static AccessScopes {
    match service {
        CloudService::OneDrive => &konedrive_onedrive::sign_in::ACCESS_SCOPES,
        CloudService::GoogleDrive => &konedrive_google_drive::sign_in::ACCESS_SCOPES,
    }
}

/// Where an account of `service` signs in, at `endpoints`; `tenant` is the sign-in address's
/// directory where the service has one (`SignInRule::tenant`), and nothing elsewhere.
pub fn oauth_endpoints(service: CloudService, endpoints: &ServiceEndpoints, tenant: &str) -> OAuthEndpoints {
    match service {
        CloudService::OneDrive => endpoints.microsoft.oauth_endpoints(tenant),
        CloudService::GoogleDrive => endpoints.google.oauth_endpoints(),
    }
}

/// The host the redirect of a sign-in to `service` names, on the loopback listener's port.
pub fn redirect_host(service: CloudService) -> &'static str {
    match service {
        CloudService::OneDrive => konedrive_onedrive::sign_in::REDIRECT_HOST,
        CloudService::GoogleDrive => konedrive_google_drive::sign_in::REDIRECT_HOST,
    }
}

/// What an account's drive is opened with, before it reports into a transfer pool and a
/// reachability: the service's client, on the account's tokens. Cheap to clone.
#[derive(Clone)]
pub enum DriveConnection {
    OneDrive(DriveClient),
    GoogleDrive(DriveApiClient),
}

impl DriveConnection {
    /// The drive, reporting into `pool` and `reachability`, the account's.
    pub fn open(&self, pool: Arc<TransferPool>, reachability: Arc<Reachability>) -> Arc<dyn CloudDrive> {
        match self {
            DriveConnection::OneDrive(client) => Arc::new(OneDrive::new(client.clone().with_pool(pool).with_reachability(reachability))),
            DriveConnection::GoogleDrive(client) => Arc::new(GoogleDrive::new(client.clone().with_pool(pool).with_reachability(reachability))),
        }
    }

    /// The drive with a transfer pool and a reachability of its own, which nothing else
    /// uses: for the account's own questions (who is signed in, which drive it is, its
    /// quota). A request the service throttles is answered at once, not waited out: the
    /// account page and a sign-in show what came back.
    pub fn open_alone(&self) -> Arc<dyn CloudDrive> {
        match self {
            DriveConnection::OneDrive(client) => Arc::new(OneDrive::new(client.clone().with_retry(RetryPolicy { attempts: 1, ..RetryPolicy::default() }))),
            DriveConnection::GoogleDrive(client) => Arc::new(GoogleDrive::new(client.clone().with_retry(DriveApiRetryPolicy { attempts: 1, ..DriveApiRetryPolicy::default() }))),
        }
    }

    /// The changes of the proxy the drive's requests go through.
    pub fn proxy_changes(&self) -> watch::Receiver<ProxySetting> {
        match self {
            DriveConnection::OneDrive(client) => client.http().resolver().changes(),
            DriveConnection::GoogleDrive(client) => client.http().resolver().changes(),
        }
    }
}

#[cfg(test)]
mod tests;
