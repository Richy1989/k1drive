//! The check for a newer release (`docs/design/accounts.md` §13): the package site's
//! `latest.json` ([`latest_release_address`]) is asked once a day, and an hour later again when it
//! did not answer ([`run`]), through the service's client and so through the proxy set. A release
//! newer than the running service is `Accounts.NewerRelease` ([`newer`]); the window tells it,
//! `k1drivectl status` says it.
//!
//! **State owned:** none; what was found is the accounts manager's.
//!
//! **Tested without the rest:**
// test: the_sites_answer_is_read
// test: the_latest_release_is_asked_at_the_package_site
// test: only_a_newer_release_is_said
// test: a_newer_release_found_is_said

use std::time::Duration;

use k1drive_proxy::http_client::HttpClient;
use tokio::sync::watch;
use url::Url;

use crate::daemon::build_version::BuildVersion;

/// The package site's address, where the packages' repositories are too
/// (`packaging/repository/address`, `docs/design/packaging.md` §6).
const PACKAGE_SITE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../packaging/repository/address")).trim_ascii_end();
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const RETRY: Duration = Duration::from_secs(60 * 60);
const ASK_LIMIT: Duration = Duration::from_secs(30);

/// The latest release: its tag and its page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestRelease {
    pub tag: String,
    pub page: String,
}

/// A release newer than the running service: its version as the window shows it, and its
/// page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewerRelease {
    pub version: String,
    pub page: String,
}

/// Where the package site names the latest release: its `latest.json`, which the release writes.
pub fn latest_release_address() -> Option<Url> {
    Url::parse(&format!("{PACKAGE_SITE}/latest.json")).ok()
}

/// The site's `latest.json`, read: its `tag_name` and `html_url`, as GitHub names a release's;
/// `None` for one that is not a release with an https page.
pub fn read(answer: &[u8]) -> Option<LatestRelease> {
    let release: serde_json::Value = serde_json::from_slice(answer).ok()?;
    let tag = release.get("tag_name")?.as_str()?.to_owned();
    let page = release.get("html_url")?.as_str()?.to_owned();
    let https = Url::parse(&page).is_ok_and(|url| url.scheme() == "https");
    (!tag.is_empty() && https).then_some(LatestRelease { tag, page })
}

/// `latest`, when it is newer than `running`.
pub fn newer(running: BuildVersion, latest: LatestRelease) -> Option<NewerRelease> {
    let version = BuildVersion::parse(&latest.tag).filter(|version| running.is_older_than(version))?;
    Some(NewerRelease { version: version.to_string(), page: latest.page })
}

async fn ask(http: &HttpClient, url: &Url) -> Option<LatestRelease> {
    let client = match http.client_for(url).await {
        Ok(client) => client,
        Err(error) => {
            tracing::debug!("no question about the latest release: {}", error.without_url());
            return None;
        }
    };
    let answer = client.get(url.clone()).timeout(ASK_LIMIT).send().await;
    let answer = match answer {
        Ok(answer) if answer.status() == reqwest::StatusCode::OK => answer,
        Ok(answer) => {
            tracing::debug!("no answer about the latest release: {}", answer.status());
            return None;
        }
        Err(error) => {
            tracing::debug!("no answer about the latest release: {}", error.without_url());
            return None;
        }
    };
    read(&answer.bytes().await.ok()?)
}

/// `newer` in `found`, which is told only of a change.
fn say(found: &watch::Sender<Option<NewerRelease>>, newer: Option<NewerRelease>) {
    found.send_if_modified(|said| {
        let changed = *said != newer;
        *said = newer;
        changed
    });
}

/// Asks `url` through `http` at once, then once a day, and an hour later after no answer. What
/// it found for `running` goes to `found`. Never ends by itself: its owner ends it.
pub async fn run(url: Url, http: HttpClient, running: BuildVersion, found: watch::Sender<Option<NewerRelease>>) {
    loop {
        let answer = ask(&http, &url).await;
        let wait = if answer.is_some() { DAY } else { RETRY };
        if let Some(latest) = answer {
            say(&found, newer(running, latest));
        }
        tokio::time::sleep(wait).await;
    }
}

#[cfg(test)]
mod tests;
