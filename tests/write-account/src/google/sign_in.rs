//! The run's own sign-in to the test account (`docs/design/google-drive.md` §9.4, guard 5): the
//! measurements come before the daemon can add a Google account, so the harness signs in by
//! itself, with the test account's app registration, as the daemon will.
//!
//! The registration comes from the file Google Cloud's console downloads for a client of type
//! "Desktop app" (`client_secret_….json`), kept private. The refresh token is kept in a private
//! file the command line names: the first run signs in and writes it; the next runs refresh it.
//! It is deleted by hand when the measurements are done.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

use konedrive_google_drive::sign_in::{Endpoints, READ_WRITE_SCOPE, REDIRECT_HOST};
use konedrive_oauth::loopback::{Callback, LoopbackListener};
use konedrive_oauth::oauth_client::OAuthClient;
use konedrive_oauth::pkce::{random_token, Pkce};
use konedrive_proxy::http_client::HttpClient;
use serde_json::Value;

use crate::args::{read_private, read_token};

/// How long the run waits for the browser.
const SIGN_IN_WAIT: Duration = Duration::from_secs(600);

/// A Desktop app client of Google's: its ID and secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppRegistration {
    pub client_id: String,
    pub client_secret: String,
}

/// The registration in the private file Google Cloud's console downloads.
pub fn read_registration(path: &Path) -> Result<AppRegistration, String> {
    let shown = path.display();
    let text = read_private(path)?;
    let json: Value = serde_json::from_str(&text).map_err(|e| format!("{shown} is not the JSON Google Cloud's console downloads: {e}"))?;
    let installed = json.get("installed").ok_or_else(|| format!("{shown} is not a client of type \"Desktop app\" (no \"installed\")"))?;
    let field = |name: &str| installed.get(name).and_then(Value::as_str).filter(|value| !value.is_empty()).map(str::to_owned).ok_or_else(|| format!("{shown} has no {name}"));
    Ok(AppRegistration { client_id: field("client_id")?, client_secret: field("client_secret")? })
}

/// The client of the registration, asking for `scope`.
pub fn client(registration: &AppRegistration, scope: &'static str) -> OAuthClient {
    OAuthClient::new(HttpClient::direct(), Endpoints::google().oauth_endpoints(), registration.client_id.clone(), scope).with_client_secret(registration.client_secret.clone())
}

/// The refresh token in `path`; when there is none, a sign-in in the browser, whose refresh token
/// is written there, private.
pub async fn refresh_token(registration: &AppRegistration, path: &Path) -> Result<String, String> {
    if path.exists() {
        return read_token(path);
    }
    let listener = LoopbackListener::bind().await.map_err(|e| format!("the sign-in's listener: {e}"))?;
    let redirect = listener.redirect_uri(REDIRECT_HOST);
    let (pkce, state) = (Pkce::new(), random_token());
    let client = client(registration, READ_WRITE_SCOPE);
    println!("Sign in as the TEST account, in a browser on this machine:\n\n  {}\n", client.picker_authorize_url(&redirect, &pkce, &state));
    let (callback, answer) = listener.wait(&state, SIGN_IN_WAIT).await.map_err(|e| format!("the sign-in: {e}"))?;
    let code = match callback {
        Callback::Code(code) => code,
        Callback::Error { error, description } => {
            answer.say("The sign-in was refused.");
            return Err(format!("Google refused the sign-in: {error} {description}"));
        }
    };
    let token = client.exchange_code(&code, &pkce.verifier, &redirect).await;
    let token = match token {
        Ok(token) => token,
        Err(e) => {
            answer.say("The sign-in did not go through.");
            return Err(format!("the code's exchange: {e}"));
        }
    };
    println!("  the redirect to {redirect} was taken; scope granted: {}", token.granted(READ_WRITE_SCOPE));
    let Some(refresh) = token.refresh_token else {
        answer.say("Google gave no refresh token.");
        return Err("Google gave no refresh token without access_type=offline and prompt=consent".into());
    };
    answer.say("Signed in. Go back to the terminal.");
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(refresh.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("  a refresh token was given, and is kept in {}", path.display());
    Ok(refresh)
}

/// An access token of `scope`, by a refresh of `refresh_token`: its token and the scope granted.
pub async fn access_token(registration: &AppRegistration, refresh_token: &str, scope: &'static str) -> Result<(String, String), String> {
    let answer = client(registration, scope).refresh(refresh_token).await.map_err(|e| format!("a refresh: {e}"))?;
    let granted = answer.granted(scope);
    Ok((answer.access_token, granted))
}
