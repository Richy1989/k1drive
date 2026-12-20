//! An HTTP client that sends each request through the proxy its host goes through
//! ([`HttpClient`]): the service has one, and every request it sends goes through it.
//!
//! **State owned:** the `reqwest` clients built so far, one for each way the requests went
//! ([`HostProxy`]), each with its own pool of connections; and the choice they were built
//! under. All are built alike: the bounds of time are each request's own. A request takes the
//! client of its host's way now, so after a change of the choice the next request goes the new
//! way, and no connection made another way is used for it.
//! The clients built under the old choice go at the change, except the direct one, whose
//! connections are direct whatever the choice; a request that runs on one goes on to its
//! end. `reqwest` itself reads no proxy variable: the system's settings are the resolver's.
//!
//! **Redirects** are never followed: each comes back to the caller as it is, so that no
//! request's token goes on to where the redirect leads, and no request goes another host's way
//! on the client of its own. A caller that expects one (a file's content, a thumbnail) follows
//! it itself, through the client of the new host.
//!
//! **Tested without the rest:**
// test: a_request_goes_through_a_manual_http_proxy
// test: an_https_url_is_tunnelled_with_connect
// test: a_request_goes_through_a_socks5_proxy
// test: a_proxy_that_asks_for_a_login_is_given_it
// test: under_the_systems_settings_each_host_goes_its_own_way
// test: a_change_of_the_setting_takes_the_next_request_the_new_way
// test: a_redirect_comes_back_as_it_is

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use url::Url;

use crate::lock;
use crate::proxy_resolver::{HostProxy, ProxyResolver};
use crate::proxy_setting::ProxySetting;

/// The bound on making a connection, a proxy's included.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// The clients of every way; cheap to clone, the clones sharing them and their connections.
#[derive(Clone)]
pub struct HttpClient {
    inner: Arc<Inner>,
}

struct Inner {
    /// How every request names the program.
    user_agent: String,
    resolver: Arc<ProxyResolver>,
    built: Mutex<Built>,
}

/// The clients built under `under`.
struct Built {
    under: ProxySetting,
    clients: HashMap<HostProxy, reqwest::Client>,
}

impl HttpClient {
    /// Requests that name the program `user_agent`, through the proxy `resolver` names. A
    /// client is built at the first request that goes its way: one that cannot be built (the
    /// system's certificates cannot be read) fails that request.
    pub fn new(resolver: &Arc<ProxyResolver>, user_agent: &str) -> Self {
        let built = Built { under: resolver.setting(), clients: HashMap::new() };
        let inner = Inner { user_agent: user_agent.to_owned(), resolver: Arc::clone(resolver), built: Mutex::new(built) };
        Self { inner: Arc::new(inner) }
    }

    /// The client a request to `url` is sent with now: the one of the way its host goes.
    pub async fn client_for(&self, url: &Url) -> reqwest::Result<reqwest::Client> {
        self.client_of(self.inner.resolver.proxy_for(url).await)
    }

    /// The client that goes through no proxy, whatever is chosen: for a request that must not leave
    /// this computer.
    pub fn direct_client(&self) -> reqwest::Result<reqwest::Client> {
        self.client_of(HostProxy::Direct)
    }

    fn client_of(&self, proxy: HostProxy) -> reqwest::Result<reqwest::Client> {
        let setting = self.inner.resolver.setting();
        let mut built = lock(&self.inner.built);
        if built.under != setting {
            built.clients.retain(|proxy, _| *proxy == HostProxy::Direct);
            built.under = setting;
        }
        if let Some(client) = built.clients.get(&proxy) {
            return Ok(client.clone());
        }
        let client = build(&self.inner.user_agent, &proxy)?;
        built.clients.insert(proxy, client.clone());
        Ok(client)
    }

    /// The resolver its requests ask.
    pub fn resolver(&self) -> &Arc<ProxyResolver> {
        &self.inner.resolver
    }

    /// One that sends everything direct: for tests, and the fake OneDrive of the VM suite.
    pub fn direct() -> Self {
        Self::new(&ProxyResolver::direct(), "k1drive-test")
    }
}

fn build(user_agent: &str, proxy: &HostProxy) -> reqwest::Result<reqwest::Client> {
    let builder = reqwest::Client::builder()
        .user_agent(user_agent)
        .connect_timeout(CONNECT_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none());
    let builder = match proxy {
        HostProxy::Direct => builder.no_proxy(),
        HostProxy::Through(server) => {
            let proxy = reqwest::Proxy::all(server.address.proxy_url())?;
            builder.proxy(match &server.login {
                Some(login) => proxy.basic_auth(&url_userinfo(login.user()), &url_userinfo(login.password())),
                None => proxy,
            })
        }
    };
    builder.build()
}

/// A user name or a password as `Proxy::basic_auth` must be given it: every byte but a
/// letter or a digit percent-encoded. reqwest writes it into the proxy's URL, which leaves a
/// `%` as it is, and hyper-util decodes the URL's userinfo into the login it sends, HTTP
/// Basic's or SOCKS5's: a password `p%3Ass` given as it is would go as `p:ss`.
fn url_userinfo(text: &str) -> String {
    percent_encoding::utf8_percent_encode(text, percent_encoding::NON_ALPHANUMERIC).to_string()
}

#[cfg(test)]
mod tests;
