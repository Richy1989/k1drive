//! The address of a person's Nextcloud server ([`ServerAddress`]), as they type it.
//!
//! **State owned:** none.
//!
//! **Answers for:** a password never goes over plain HTTP, but to this computer itself.
//!
//! **Tested without the rest:**
// test: an_address_is_read_as_a_person_types_it
// test: an_address_a_password_must_not_go_to_is_refused

use k1drive_proxy::http_client::HttpClient;
use url::{Host, Url};

/// Why an address is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AddressRefusal {
    #[error("this is not the address of a server")]
    NotAnAddress,
    #[error("the address must begin with https://, so that the password is sent encrypted")]
    NotEncrypted,
    #[error("the address must not hold a user name or a password")]
    HoldsLogin,
}

/// The root of a Nextcloud server, ending in `/`: `https://cloud.example.org/`, or with a path
/// where the server is not at the host's root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerAddress(Url);

impl ServerAddress {
    /// `text` as an address: with no scheme it is HTTPS; a trailing `index.php` and what follows
    /// it, a query and a fragment are left out.
    pub fn parse(text: &str) -> Result<Self, AddressRefusal> {
        let text = text.trim();
        let whole = if text.contains("://") { text.to_owned() } else { format!("https://{text}") };
        let mut url = Url::parse(&whole).map_err(|_| AddressRefusal::NotAnAddress)?;
        if !url.username().is_empty() || url.password().is_some() {
            return Err(AddressRefusal::HoldsLogin);
        }
        let is_this_computer = match url.host().ok_or(AddressRefusal::NotAnAddress)? {
            Host::Domain(name) => name == "localhost",
            Host::Ipv4(address) => address.is_loopback(),
            Host::Ipv6(address) => address.is_loopback(),
        };
        match url.scheme() {
            "https" => {}
            "http" if is_this_computer => {}
            "http" => return Err(AddressRefusal::NotEncrypted),
            _ => return Err(AddressRefusal::NotAnAddress),
        }
        url.set_query(None);
        url.set_fragment(None);
        let path = url.path().split("/index.php").next().unwrap_or_default().trim_end_matches('/').to_owned();
        url.set_path(&format!("{path}/"));
        Ok(Self(url))
    }

    /// An address no server has (RFC 2606): an account's whose own cannot be read.
    pub fn nowhere() -> Self {
        Self(Url::parse("https://nextcloud.invalid/").expect("an address"))
    }

    pub fn as_url(&self) -> &Url {
        &self.0
    }

    /// The client a request to `url`, an address of a server, is sent with. Without encryption a
    /// server is asked only on this computer, and what goes there goes through no proxy, which
    /// would read the password.
    pub(crate) async fn client_for(http: &HttpClient, url: &Url) -> reqwest::Result<reqwest::Client> {
        match url.scheme() {
            "https" => http.client_for(url).await,
            _ => http.direct_client(),
        }
    }

    /// The address of `segments` under the server's root, each escaped.
    pub(crate) fn under<'a>(&self, segments: impl IntoIterator<Item = &'a str>) -> Url {
        let mut url = self.0.clone();
        if let Ok(mut path) = url.path_segments_mut() {
            path.pop_if_empty().extend(segments);
        }
        url
    }

    /// The server without its scheme, as an account's identity holds it:
    /// `cloud.example.org/nextcloud`.
    pub(crate) fn name(&self) -> String {
        let port = self.0.port().map(|port| format!(":{port}")).unwrap_or_default();
        format!("{}{port}{}", self.0.host_str().unwrap_or_default(), self.0.path().trim_end_matches('/'))
    }
}

#[cfg(test)]
mod tests;
