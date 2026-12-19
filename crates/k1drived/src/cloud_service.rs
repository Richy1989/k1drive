//! What an account's service is made of in the daemon (`docs/design/cloud-services.md` §7): the
//! addresses of every service (`ServiceEndpoints`), what an account's drives are opened with
//! (`connect`, `DriveConnection`), and each service's own values of a sign-in
//! (`access_scopes`, `oauth_endpoints`, `redirect_host`). Which services there are is
//! `k1drive-cloud`'s `CloudService`. A sentence in the words of an account's service is said
//! through `ForService`, here, below every layer, as `Display` is; the sentences are
//! `crate::sentences`'s.
//!
//! **State owned:** the account's one transfer pool and one reachability, in its connection,
//! which every drive opened from it reports into (`docs/design/account-drives.md` §2.2). Made
//! with the connection, never replaced.
//!
//! **Answers for:** the one place each service's crate is named. A closed set: every place a
//! new service must answer is a `match` the compiler names.
//!
//! **Tested without the rest:** by the tests of `config` (the word in `config.toml`), by
//! every test that opens a drive or signs in, and:
// test: a_drive_opened_alone_answers_a_throttled_request_at_once
// test: a_google_drive_opened_alone_answers_a_throttled_request_at_once
// test: two_drives_of_one_connection_share_its_pool_and_its_reachability
// test: each_service_signs_in_at_its_own_addresses_with_its_own_scopes

use std::fmt;
use std::sync::Arc;

use k1drive_cloud::reachability::Reachability;
use k1drive_cloud::transfer_pool::TransferPool;
use k1drive_cloud::{CloudDrive, DriveId};
use k1drive_google_drive::drive_api::{DriveApiClient, RetryPolicy as DriveApiRetryPolicy};
use k1drive_google_drive::GoogleDrive;
use k1drive_nextcloud::{NextcloudDrive, WebDavClient};
use k1drive_oauth::access_scopes::AccessScopes;
use k1drive_oauth::oauth_client::{AuthorizationParameters, OAuthEndpoints};
use k1drive_oauth::token::TokenSource;
use k1drive_onedrive::drive::{DriveClient, RetryPolicy};
use k1drive_onedrive::OneDrive;
use k1drive_proxy::http_client::HttpClient;
use k1drive_proxy::proxy_setting::ProxySetting;
use tokio::sync::watch;
use url::Url;

pub use k1drive_cloud::CloudService;
pub use k1drive_nextcloud::sign_in::{LoginError, LoginFlow, ASK_EVERY};
pub use k1drive_nextcloud::ServerAddress;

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

/// The addresses of every service. Tests point them at a mock server. Nextcloud's is an
/// account's own ([`with_server`](Self::with_server)).
#[derive(Debug, Clone)]
pub struct ServiceEndpoints {
    pub microsoft: k1drive_onedrive::sign_in::Endpoints,
    pub google: k1drive_google_drive::sign_in::Endpoints,
    pub nextcloud: ServerAddress,
}

impl ServiceEndpoints {
    /// The services' own.
    pub fn real() -> Self {
        Self { microsoft: k1drive_onedrive::sign_in::Endpoints::microsoft(), google: k1drive_google_drive::sign_in::Endpoints::google(), nextcloud: ServerAddress::nowhere() }
    }

    /// Every service under `base`, an address ending in `/`: Microsoft's sign-in and Graph
    /// at it, Google's sign-in at `authorize` and `token` under it and its API at it.
    pub fn at(base: &Url) -> Self {
        let under = |path: &str| base.join(path).expect("a relative path");
        Self {
            microsoft: k1drive_onedrive::sign_in::Endpoints { login: base.clone(), graph: base.clone() },
            google: k1drive_google_drive::sign_in::Endpoints { authorization: under("authorize"), token: under("token"), api: base.clone() },
            nextcloud: ServerAddress::parse(base.as_str()).unwrap_or_else(|_| ServerAddress::nowhere()),
        }
    }

    /// These, with the Nextcloud server `server`: those of an account at it.
    pub fn with_server(self, server: ServerAddress) -> Self {
        Self { nextcloud: server, ..self }
    }
}

/// The connection to the drives of `service` of the account `tokens` are of, through `http`,
/// at its `endpoints`, with a transfer pool and a reachability of its own: the account's.
pub fn connect(service: CloudService, endpoints: &ServiceEndpoints, tokens: Arc<dyn TokenSource>, http: &HttpClient) -> DriveConnection {
    match service {
        CloudService::OneDrive => DriveConnection::new(DriveClient::new(endpoints.microsoft.graph.clone(), tokens, http)),
        CloudService::GoogleDrive => DriveConnection::new(DriveApiClient::new(endpoints.google.api.clone(), tokens, http)),
        CloudService::Nextcloud => DriveConnection::new(WebDavClient::new(endpoints.nextcloud.clone(), tokens, http)),
    }
}

/// What an account of `service` asks for in each mode, and how a granted scope reads.
pub fn access_scopes(service: CloudService) -> &'static AccessScopes {
    match service {
        CloudService::OneDrive => &k1drive_onedrive::sign_in::ACCESS_SCOPES,
        CloudService::GoogleDrive => &k1drive_google_drive::sign_in::ACCESS_SCOPES,
        CloudService::Nextcloud => &k1drive_nextcloud::sign_in::ACCESS_SCOPES,
    }
}

/// Where an account of `service` signs in, at `endpoints`; `tenant` is the sign-in address's
/// directory where the service has one (`SignInRule::tenant`), and nothing elsewhere. A service
/// that signs in with a password has no such address, and is asked at none: its is the server's.
pub fn oauth_endpoints(service: CloudService, endpoints: &ServiceEndpoints, tenant: &str) -> OAuthEndpoints {
    match service {
        CloudService::OneDrive => endpoints.microsoft.oauth_endpoints(tenant),
        CloudService::GoogleDrive => endpoints.google.oauth_endpoints(),
        CloudService::Nextcloud => OAuthEndpoints {
            issuer: "Nextcloud",
            authorization: endpoints.nextcloud.as_url().clone(),
            token: endpoints.nextcloud.as_url().clone(),
            device_authorization: None,
            parameters: AuthorizationParameters { every: &[], picker: &[], pinned: &[] },
            refresh_names_scope: false,
        },
    }
}

/// The host the redirect of a sign-in to `service` names, on the loopback listener's port.
/// A sign-in to Nextcloud has no redirect.
pub fn redirect_host(service: CloudService) -> &'static str {
    match service {
        CloudService::OneDrive => k1drive_onedrive::sign_in::REDIRECT_HOST,
        CloudService::GoogleDrive => k1drive_google_drive::sign_in::REDIRECT_HOST,
        CloudService::Nextcloud => "http://localhost",
    }
}

/// The client of an account's service, on the account's tokens.
#[derive(Clone)]
pub enum ServiceClient {
    OneDrive(DriveClient),
    GoogleDrive(DriveApiClient),
    Nextcloud(WebDavClient),
}

impl From<DriveClient> for ServiceClient {
    fn from(client: DriveClient) -> Self {
        Self::OneDrive(client)
    }
}

impl From<DriveApiClient> for ServiceClient {
    fn from(client: DriveApiClient) -> Self {
        Self::GoogleDrive(client)
    }
}

impl From<WebDavClient> for ServiceClient {
    fn from(client: WebDavClient) -> Self {
        Self::Nextcloud(client)
    }
}

/// What an account's drives are opened with (`docs/design/account-drives.md` §2.2): the service's
/// client, on the account's tokens, and the account's one transfer pool and one reachability,
/// which every drive opened from it reports into, in every folder of the account: a throttle of
/// one holds them all. Cheap to clone; a clone shares the pool and the reachability.
#[derive(Clone)]
pub struct DriveConnection {
    client: ServiceClient,
    pool: Arc<TransferPool>,
    reachability: Arc<Reachability>,
}

impl DriveConnection {
    /// The connection of `client`, with a pool and a reachability of its own.
    pub fn new(client: impl Into<ServiceClient>) -> Self {
        Self { client: client.into(), pool: TransferPool::new(k1drive_cloud::transfer_pool::DEFAULT_CEILING), reachability: Reachability::new() }
    }

    /// The service's client.
    pub fn client(&self) -> &ServiceClient {
        &self.client
    }

    /// The account's transfer pool: what the folder shows and sets the limits of.
    pub fn pool(&self) -> &Arc<TransferPool> {
        &self.pool
    }

    /// Whether the service answers the account's requests.
    pub fn reachability(&self) -> &Arc<Reachability> {
        &self.reachability
    }

    /// The account's own drive, reporting into the account's pool and reachability.
    pub fn open(&self) -> Arc<dyn CloudDrive> {
        match &self.client {
            ServiceClient::OneDrive(client) => Arc::new(OneDrive::new(self.reporting(client.clone()))),
            ServiceClient::GoogleDrive(client) => Arc::new(GoogleDrive::new(client.clone().with_pool(Arc::clone(&self.pool)).with_reachability(Arc::clone(&self.reachability)))),
            ServiceClient::Nextcloud(client) => Arc::new(NextcloudDrive::new(client.clone().with_pool(Arc::clone(&self.pool)).with_reachability(Arc::clone(&self.reachability)))),
        }
    }

    /// Another drive the account's token reaches, by its id, reporting into the same pool and
    /// reachability as the account's own; `None` for a service that opens no drive but the
    /// account's own (Google Drive, `docs/design/google-drive.md` §8; Nextcloud).
    pub fn open_drive(&self, id: DriveId) -> Option<Arc<dyn CloudDrive>> {
        match &self.client {
            ServiceClient::OneDrive(client) => Some(Arc::new(OneDrive::new(self.reporting(client.clone().with_drive(id))))),
            ServiceClient::GoogleDrive(_) | ServiceClient::Nextcloud(_) => None,
        }
    }

    /// `client`, reporting into the account's pool and reachability.
    fn reporting(&self, client: DriveClient) -> DriveClient {
        client.with_pool(Arc::clone(&self.pool)).with_reachability(Arc::clone(&self.reachability))
    }

    /// The own drive with a transfer pool and a reachability of its own, which nothing else
    /// uses: for the account's own questions (who is signed in, which drive it is, its
    /// quota). A request the service throttles is answered at once, not waited out: the
    /// account page and a sign-in show what came back.
    pub fn open_alone(&self) -> Arc<dyn CloudDrive> {
        match &self.client {
            ServiceClient::OneDrive(client) => Arc::new(OneDrive::new(client.clone().with_retry(RetryPolicy { attempts: 1, ..RetryPolicy::default() }))),
            ServiceClient::GoogleDrive(client) => Arc::new(GoogleDrive::new(client.clone().with_retry(DriveApiRetryPolicy { attempts: 1, ..DriveApiRetryPolicy::default() }))),
            // It never waits a throttle out by itself.
            ServiceClient::Nextcloud(client) => Arc::new(NextcloudDrive::new(client.clone())),
        }
    }

    /// The changes of the proxy the drive's requests go through.
    pub fn proxy_changes(&self) -> watch::Receiver<ProxySetting> {
        match &self.client {
            ServiceClient::OneDrive(client) => client.http().resolver().changes(),
            ServiceClient::GoogleDrive(client) => client.http().resolver().changes(),
            ServiceClient::Nextcloud(client) => client.http().resolver().changes(),
        }
    }
}

#[cfg(test)]
mod tests;
