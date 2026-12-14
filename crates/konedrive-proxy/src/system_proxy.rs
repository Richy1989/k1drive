//! What the system's settings say for one host ([`SystemProxy`]): the desktop portal's list
//! ([`portal_proxy`]), or, with no portal to ask, the environment's variables
//! ([`environment_proxy`]). Decisions alone: the portal is asked in [`crate::portal`], and the
//! environment is read once, by [`ProxyEnvironment::of_process`].
//!
//! **The portal's list** names proxies best first, in GLib's form: `direct://`,
//! `http://host:port`, `https://…`, `socks://…` (a SOCKS proxy of any version, taken as
//! SOCKS5), `socks5://…`, `socks4://…`, each with the login the system keeps for it, if any
//! (`http://user:password@host:port`, as GNOME's settings give it). The first that KOneDrive
//! can use is taken, with its login; one of SOCKS 4 is passed over.
//!
//! **The environment** is read as curl reads it: `https_proxy` for an `https://` URL,
//! `http_proxy` for an `http://` one, `all_proxy` for either when that one is not set, and
//! `no_proxy`'s hosts, domains and networks go direct. Each in small letters first, then in
//! capitals, and one set empty is not set. A value without a scheme is an HTTP proxy, and a
//! login in it is the proxy's.
//!
//! **Tested without the rest:**
// test: direct_is_direct
// test: the_first_usable_proxy_of_the_list_is_taken
// test: an_entry_without_a_port_takes_its_schemes_own
// test: socks_of_any_version_is_taken_as_socks5
// test: an_entry_with_a_login_is_taken_with_it
// test: a_list_of_nothing_usable_is_unusable_with_its_schemes
// test: an_empty_list_is_direct
// test: the_environment_names_a_proxy_for_each_scheme
// test: no_proxy_hosts_go_direct
// test: all_proxy_stands_in_for_the_one_not_set
// test: an_environment_proxy_with_a_login_is_taken_with_it
// test: no_variable_is_direct
// test: small_letters_come_before_capitals

use url::Url;

use base64::Engine;
use percent_encoding::percent_decode_str;

use crate::proxy_setting::{ProxyAddress, ProxyLogin, ProxyScheme, ProxyServer};

/// What the system's settings say for one host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemProxy {
    /// Straight to the host.
    Direct,
    /// Through this proxy.
    Through(ProxyServer),
    /// The system names proxies, none of which KOneDrive can use: what each one is, for the
    /// log (its scheme, never the entry, which may hold a password).
    Unusable(Vec<String>),
}

/// The portal's list for one URL, best first.
pub fn portal_proxy(uris: &[String]) -> SystemProxy {
    let mut passed_over = Vec::new();
    for uri in uris {
        match system_address(uri) {
            Entry::Direct => return SystemProxy::Direct,
            Entry::Proxy(address) => return SystemProxy::Through(address),
            Entry::Unusable(what) => passed_over.push(what),
        }
    }
    if passed_over.is_empty() {
        SystemProxy::Direct
    } else {
        SystemProxy::Unusable(passed_over)
    }
}

/// The environment's proxy variables, as the process found them: an empty string for one
/// that is not set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProxyEnvironment {
    /// `https_proxy`.
    pub https: String,
    /// `http_proxy`.
    pub http: String,
    /// `all_proxy`.
    pub all: String,
    /// `no_proxy`.
    pub no: String,
}

impl ProxyEnvironment {
    /// This process's ([`read`](Self::read)).
    pub fn of_process() -> Self {
        Self::read(|name| std::env::var(name).ok())
    }

    /// The variables `variable` gives: each in small letters, else in capitals, as curl, wget
    /// and git read them; one set empty is not set.
    pub fn read(variable: impl Fn(&str) -> Option<String>) -> Self {
        let first = |name: &str| {
            [name.to_owned(), name.to_ascii_uppercase()].iter().find_map(|name| variable(name).filter(|value| !value.is_empty())).unwrap_or_default()
        };
        Self { https: first("https_proxy"), http: first("http_proxy"), all: first("all_proxy"), no: first("no_proxy") }
    }
}

/// What `environment` says for `url`.
pub fn environment_proxy(environment: &ProxyEnvironment, url: &Url) -> SystemProxy {
    use hyper_util::client::proxy::matcher::Matcher;
    let matcher = Matcher::builder()
        .https(environment.https.as_str())
        .http(environment.http.as_str())
        .all(environment.all.as_str())
        .no(environment.no.as_str())
        .build();
    let Ok(uri) = url.as_str().parse::<http::Uri>() else { return SystemProxy::Direct };
    let Some(intercept) = matcher.intercept(&uri) else { return SystemProxy::Direct };
    let login = intercept_login(&intercept);
    match system_address(&intercept.uri().to_string()) {
        Entry::Direct => SystemProxy::Direct,
        Entry::Proxy(address) => SystemProxy::Through(ProxyServer { login: login.or(address.login), address: address.address }),
        Entry::Unusable(what) => SystemProxy::Unusable(vec![what]),
    }
}

/// The login the environment's variable gave its proxy: HTTP's as the Basic header it makes,
/// SOCKS's as it is.
fn intercept_login(intercept: &hyper_util::client::proxy::matcher::Intercept) -> Option<ProxyLogin> {
    if let Some((user, password)) = intercept.raw_auth() {
        return Some(ProxyLogin::new(user, password));
    }
    let header = intercept.basic_auth()?.to_str().ok()?;
    let decoded = base64::engine::general_purpose::STANDARD.decode(header.strip_prefix("Basic ")?).ok()?;
    let decoded = String::from_utf8(decoded).ok()?;
    let (user, password) = decoded.split_once(':').unwrap_or((&decoded, ""));
    Some(ProxyLogin::new(user, password))
}

/// One entry the system named.
enum Entry {
    Direct,
    Proxy(ProxyServer),
    /// Not one KOneDrive can use: what it is, without the entry itself.
    Unusable(String),
}

/// One entry of the portal's list, or the environment's proxy: unlike a person's address, a
/// port left out is the scheme's own, and a login written in it is the proxy's.
fn system_address(entry: &str) -> Entry {
    let Ok(url) = Url::parse(entry) else { return Entry::Unusable("an unreadable entry".to_owned()) };
    let (scheme, default_port) = match url.scheme() {
        "direct" => return Entry::Direct,
        "http" => (ProxyScheme::Http, 80),
        "https" => (ProxyScheme::Https, 443),
        "socks" | "socks5" | "socks5h" => (ProxyScheme::Socks5, 1080),
        other => return Entry::Unusable(format!("{other}://")),
    };
    let decoded = |text: &str| percent_decode_str(text).decode_utf8_lossy().into_owned();
    let login = (!url.username().is_empty()).then(|| ProxyLogin::new(&decoded(url.username()), &decoded(url.password().unwrap_or_default())));
    match url.host() {
        Some(host) if !host.to_string().is_empty() => {
            Entry::Proxy(ProxyServer { address: ProxyAddress::new(scheme, host.to_string(), url.port().unwrap_or(default_port)), login })
        }
        _ => Entry::Unusable(format!("{}:// with no host", url.scheme())),
    }
}

#[cfg(test)]
mod tests;
