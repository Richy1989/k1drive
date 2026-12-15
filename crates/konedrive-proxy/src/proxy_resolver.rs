//! Which proxy, if any, one URL goes through ([`ProxyResolver::proxy_for`]): the person's
//! choice, and for the system's settings what the system said for the URL's host.
//!
//! **State owned:**
//! - the choice ([`ProxySetting`]), changed by [`ProxyResolver::set_setting`] alone, when
//!   `Accounts.SetProxy` or `Accounts.SetManualProxy` has written it, and when the manual
//!   proxy's password comes from the secret store. Whoever must act at a change follows
//!   [`ProxyResolver::changes`];
//! - what the system said for each scheme, host and port, kept for [`KEPT_FOR`], and
//!   forgotten at every change of the choice; an answer asked for under an earlier choice is
//!   not kept;
//! - what was said in the journal already, so that each thing is said once.
//!
//! **What a host gets under the system's settings:** what is kept for it; otherwise the portal
//! is asked, and the request waits for its answer (at most
//! [`PORTAL_LIMIT`](crate::portal::PORTAL_LIMIT)). Only the scheme, the host and the port are
//! asked about, never a path or a query: a download's URL carries a token. With no portal, or
//! no answer from it, the environment's variables answer for that host, and that answer is
//! kept as long. A proxy the system names that KOneDrive cannot use is gone around: the host
//! goes direct, and the journal says so once. Two requests for a host nobody asked about yet
//! may each ask: the last answer stays.
//!
//! **Tested without the rest:**
// test: each_host_gets_what_the_portal_says_for_it
// test: an_answer_is_kept_and_forgotten_at_a_change
// test: an_answer_asked_for_before_a_change_is_not_kept
// test: with_no_portal_the_environment_answers
// test: no_proxy_and_manual_never_ask_the_system
// test: an_unusable_system_proxy_is_gone_around
// test: a_change_is_told_to_whoever_follows_it

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;
use url::Url;

use crate::lock;
use crate::portal::{ask_portal, PortalTrouble};
use crate::proxy_setting::{ProxyServer, ProxySetting};
use crate::system_proxy::{environment_proxy, portal_proxy, ProxyEnvironment, SystemProxy};

/// How long what the system said for a host is kept: a change of the system's settings is
/// followed within this.
pub const KEPT_FOR: Duration = Duration::from_secs(60);

/// How one connection to a host goes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum HostProxy {
    /// Straight to the host.
    Direct,
    /// Through this proxy, with its login.
    Through(ProxyServer),
}

/// The choice, and what the system said lately: the service's one.
pub struct ProxyResolver {
    setting: watch::Sender<ProxySetting>,
    /// The session bus, where the portal is; none where there is no session bus.
    portal: Option<zbus::Connection>,
    environment: ProxyEnvironment,
    answers: Mutex<Answers>,
    /// What the journal was told already.
    said: Mutex<HashSet<String>>,
}

/// What the system said lately.
#[derive(Default)]
struct Answers {
    /// Counts the changes of the choice: an answer asked for before the last one is not kept.
    choice: u64,
    /// By `scheme://host:port/`.
    by_host: HashMap<String, Kept>,
}

/// What the system said for a host, and until when it holds.
struct Kept {
    proxy: HostProxy,
    until: Instant,
}

impl ProxyResolver {
    /// `portal` is the session bus, where the desktop portal is asked; `environment` stands
    /// for the system's settings without one.
    pub fn new(setting: ProxySetting, portal: Option<zbus::Connection>, environment: ProxyEnvironment) -> Arc<Self> {
        Arc::new(Self {
            setting: watch::Sender::new(setting),
            portal,
            environment,
            answers: Mutex::new(Answers::default()),
            said: Mutex::new(HashSet::new()),
        })
    }

    /// One that sends everything direct and asks nothing: for tests, and the fake OneDrive
    /// of the VM suite.
    pub fn direct() -> Arc<Self> {
        Self::new(ProxySetting::NoProxy, None, ProxyEnvironment::default())
    }

    /// The choice now.
    pub fn setting(&self) -> ProxySetting {
        self.setting.borrow().clone()
    }

    /// Takes `setting`, and forgets what the system said; whoever follows
    /// [`changes`](Self::changes) is told. False when it is the choice already.
    pub fn set_setting(&self, setting: ProxySetting) -> bool {
        let changed = self.setting.send_if_modified(|current| {
            if *current == setting {
                return false;
            }
            *current = setting;
            true
        });
        if changed {
            let mut answers = lock(&self.answers);
            answers.by_host.clear();
            answers.choice += 1;
            drop(answers);
            tracing::info!("connections now go {}", described(&self.setting()));
        }
        changed
    }

    /// Each change of the choice, as it comes.
    pub fn changes(&self) -> watch::Receiver<ProxySetting> {
        self.setting.subscribe()
    }

    /// Which proxy, if any, a connection to `url`'s host goes through now.
    pub async fn proxy_for(&self, url: &Url) -> HostProxy {
        match self.setting() {
            ProxySetting::NoProxy => HostProxy::Direct,
            ProxySetting::Manual(server) => HostProxy::Through(server),
            ProxySetting::System => self.system_proxy(url).await,
        }
    }

    async fn system_proxy(&self, url: &Url) -> HostProxy {
        let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else { return HostProxy::Direct };
        let key = format!("{}://{host}:{port}/", url.scheme());
        let choice = {
            let answers = lock(&self.answers);
            if let Some(kept) = answers.by_host.get(&key).filter(|kept| kept.until > Instant::now()) {
                return kept.proxy.clone();
            }
            answers.choice
        };
        let answer = match ask_portal(self.portal.as_ref(), &key).await {
            Ok(list) => portal_proxy(&list),
            Err(trouble) => {
                match trouble {
                    PortalTrouble::Missing => self.say_once("missing".to_owned(), || {
                        tracing::info!("no desktop portal answers for the system's proxy settings; the environment's proxy variables stand for them");
                    }),
                    PortalTrouble::Failed(why) => self.say_once(format!("failed {key}"), || {
                        tracing::warn!("the desktop portal did not say which proxy {host} goes through: {why}; the environment's proxy variables answer for it");
                    }),
                }
                environment_proxy(&self.environment, url)
            }
        };
        let proxy = match answer {
            SystemProxy::Direct => HostProxy::Direct,
            SystemProxy::Through(address) => HostProxy::Through(address),
            SystemProxy::Unusable(what) => {
                self.say_once(format!("unusable {key}"), || {
                    tracing::warn!("the system's proxy for {host} is {}, which KOneDrive cannot use; it connects directly", what.join(", "));
                });
                HostProxy::Direct
            }
        };
        let mut answers = lock(&self.answers);
        if answers.choice == choice {
            answers.by_host.insert(key, Kept { proxy: proxy.clone(), until: Instant::now() + KEPT_FOR });
        }
        proxy
    }

    /// Runs `say` the first time `what` comes.
    fn say_once(&self, what: String, say: impl FnOnce()) {
        if lock(&self.said).insert(what) {
            say();
        }
    }
}

/// The choice, for the journal.
fn described(setting: &ProxySetting) -> String {
    match setting {
        ProxySetting::System => "as the system's proxy settings say".to_owned(),
        ProxySetting::NoProxy => "direct, through no proxy".to_owned(),
        ProxySetting::Manual(server) => format!("through the proxy {server}"),
    }
}

#[cfg(test)]
mod tests;
