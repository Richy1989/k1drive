//! Signing in to a Nextcloud server in the browser: the server's Login Flow v2 ([`LoginFlow`]).
//! The server gives a page for the person to open and a token to ask with; once they approved,
//! the asking is answered, once, with an app password made for this program ([`Credentials`]).
//! The person's own password is typed at the server's page alone.
//!
//! **State owned:** the token of one sign-in under way.
//!
//! **Answers for:** the server's answer cannot send the sign-in elsewhere: the page and the
//! address to ask at must be of the server the person named, as encrypted as that one is.
//! What is secret is in no `Debug`.
//!
//! The server knows no scopes: the password may do all the person may. What an account asks for
//! in each mode ([`ACCESS_SCOPES`]) is the program's own rule, which it keeps by sending no
//! writes for a read-only account.
//!
//! **Tested without the rest**, against wiremock:
// test: an_approved_sign_in_gives_the_app_password
// test: a_sign_in_led_to_another_server_is_refused
// test: a_server_that_is_no_nextcloud_is_said_to_be_none
// test: the_credentials_are_kept_as_one_text
// test: a_password_is_in_no_debug_output
// test: a_password_is_not_in_the_debug_output_of_the_tokens_it_is_handed_on_as
// test: a_password_is_never_taken_for_one_that_can_only_read

use std::fmt;
use std::time::Duration;

use k1drive_oauth::access_scopes::AccessScopes;
use k1drive_proxy::http_client::HttpClient;
use reqwest::{Response, StatusCode};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use url::Url;

use crate::server_address::ServerAddress;

const READ: &str = "files:read";
const READ_WRITE: &str = "files:read files:write";

/// What each mode asks for. No password can only read, so none is ever handed out as one that
/// does (`is_read_only`).
pub static ACCESS_SCOPES: AccessScopes = AccessScopes { read_only: READ, read_write: READ_WRITE, grants_writes: |scope| scope == READ_WRITE, is_read_only: |_| false, all_files: None };

/// How often the server is asked whether the person approved.
pub const ASK_EVERY: Duration = Duration::from_secs(2);

/// How long the server keeps a sign-in open.
pub const LIFETIME: Duration = Duration::from_secs(20 * 60);

const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

/// Why a sign-in did not go through.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LoginError {
    /// Nothing answered: asking again may help.
    #[error("cannot reach the server: {0}")]
    Unreachable(String),
    #[error("there is no Nextcloud at this address")]
    NotNextcloud,
    /// The server believes to be at another address than the one the person named.
    #[error("the server sends the sign-in to another address, {0}: use that address, or correct the server's own (overwrite.cli.url, overwriteprotocol)")]
    Elsewhere(String),
    #[error("the server answered the sign-in with status {0}")]
    Answered(u16),
}

/// What an account signs in with: the name to sign in by, and the app password.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    login: String,
    password: String,
}

impl Credentials {
    /// `None` for a name HTTP cannot sign in by: an empty one, or one with a `:`.
    pub fn new(login: impl Into<String>, password: impl Into<String>) -> Option<Self> {
        let (login, password) = (login.into(), password.into());
        (!login.is_empty() && !login.contains(':') && !password.is_empty()).then_some(Self { login, password })
    }

    /// Reads what [`to_secret`](Self::to_secret) wrote.
    pub fn from_secret(secret: &str) -> Option<Self> {
        let (login, password) = secret.split_once(':')?;
        Self::new(login, password)
    }

    /// Both as the one text the secret store keeps.
    pub fn to_secret(&self) -> String {
        format!("{}:{}", self.login, self.password)
    }

    pub(crate) fn login(&self) -> &str {
        &self.login
    }

    pub(crate) fn password(&self) -> &str {
        &self.password
    }
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Credentials(..)")
    }
}

/// A sign-in under way.
pub struct LoginFlow {
    http: HttpClient,
    page: Url,
    ask_at: Url,
    token: String,
}

impl fmt::Debug for LoginFlow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LoginFlow(..)")
    }
}

#[derive(Deserialize)]
struct Begun {
    poll: Poll,
    login: String,
}

#[derive(Deserialize)]
struct Poll {
    token: String,
    endpoint: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Approved {
    login_name: String,
    app_password: String,
}

impl LoginFlow {
    /// Begins a sign-in at `server`. The server names the app password by the program's user
    /// agent, which `http` carries.
    pub async fn begin(server: &ServerAddress, http: &HttpClient) -> Result<Self, LoginError> {
        let url = server.under(["index.php", "login", "v2"]);
        let response = post(http, &url, None).await?;
        match response.status() {
            StatusCode::OK => {}
            status if status.is_redirection() => {
                let to = response.headers().get(reqwest::header::LOCATION).and_then(|to| to.to_str().ok()).and_then(|to| url.join(to).ok());
                return Err(to.map_or(LoginError::NotNextcloud, |to| LoginError::Elsewhere(origin(&to))));
            }
            StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED => return Err(LoginError::NotNextcloud),
            status => return Err(LoginError::Answered(status.as_u16())),
        }
        let begun: Begun = read(response).await?;
        let of_the_server = |address: &str| {
            let address = Url::parse(address).map_err(|_| LoginError::NotNextcloud)?;
            if address.origin() == server.as_url().origin() { Ok(address) } else { Err(LoginError::Elsewhere(origin(&address))) }
        };
        Ok(Self { http: http.clone(), page: of_the_server(&begun.login)?, ask_at: of_the_server(&begun.poll.endpoint)?, token: begun.poll.token })
    }

    /// The page the person approves the sign-in at.
    pub fn page(&self) -> &Url {
        &self.page
    }

    /// Asks once whether the person approved: `None` while they did not, and after
    /// [`LIFETIME`]. The server gives the password once, and forgets it.
    pub async fn ask(&self) -> Result<Option<Credentials>, LoginError> {
        let response = post(&self.http, &self.ask_at, Some(&self.token)).await?;
        match response.status() {
            StatusCode::OK => {}
            StatusCode::NOT_FOUND => return Ok(None),
            status => return Err(LoginError::Answered(status.as_u16())),
        }
        let approved: Approved = read(response).await?;
        Credentials::new(approved.login_name, approved.app_password).map(Some).ok_or(LoginError::NotNextcloud)
    }
}

async fn post(http: &HttpClient, url: &Url, token: Option<&str>) -> Result<Response, LoginError> {
    let unreachable = |e: reqwest::Error| LoginError::Unreachable(e.without_url().to_string());
    let request = ServerAddress::client_for(http, url).await.map_err(unreachable)?.post(url.clone()).timeout(ANSWER_TIMEOUT);
    let request = match token {
        Some(token) => request.form(&[("token", token)]),
        None => request.header(reqwest::header::CONTENT_LENGTH, 0),
    };
    request.send().await.map_err(unreachable)
}

async fn read<T: DeserializeOwned>(response: Response) -> Result<T, LoginError> {
    let body = response.bytes().await.map_err(|e| LoginError::Unreachable(e.without_url().to_string()))?;
    // The reader's own words could quote the password.
    serde_json::from_slice(&body).map_err(|_| LoginError::NotNextcloud)
}

/// `https://cloud.example.org:8443`: an address without what may be secret in it.
fn origin(url: &Url) -> String {
    url.origin().ascii_serialization()
}

#[cfg(test)]
mod tests;
