//! "Immediately when the network comes back" (Poller):
//! NetworkManager's `StateChanged` on the system bus. Without NetworkManager,
//! the poller's retry schedule alone brings the folder up to date.
//!
//! And whether there is a network at all ([`NetworkPresence`]): while there is none, a program that
//! opens a file not on this computer is refused at once, and not kept for the time a connection
//! may take. Gone is the network only when NetworkManager says that nothing is connected and the
//! kernel has no route to everywhere: something NetworkManager does not manage may connect
//! the machine. Whatever else it says, and where it is not there, the cloud is asked: a server
//! may be in this very network, with no way to the internet. Even while the network seems gone,
//! the cloud is asked one short question before a program is refused
//! ([`NetworkPresence::is_out_of_reach`]): a route to that one server says nothing of the rest.
//!
//! **Tested without the rest**, with a NetworkManager the test holds:
// test: coming_back_online_asks_for_a_cycle_once
// test: the_network_is_gone_while_nothing_is_connected_and_no_longer_than_networkmanager_is_there
// test: a_route_to_everywhere_is_found_in_the_kernels_tables
// test: the_network_is_gone_only_where_there_is_no_route_either
// test: the_cloud_is_out_of_reach_only_where_one_short_question_finds_no_answer

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zbus::export::ordered_stream::{join, OrderedStreamExt};
use zbus::names::UniqueName;

use crate::conditions::Accounts;

/// How long what the cloud answered to a short question is kept, while NetworkManager says
/// nothing new.
const ANSWER_KEPT: Duration = Duration::from_secs(10);

/// `NM_STATE_CONNECTED_GLOBAL`.
const CONNECTED_GLOBAL: u32 = 70;

/// `NM_STATE_ASLEEP` (networking is turned off, or the machine goes to sleep) and
/// `NM_STATE_DISCONNECTED`: no connection, and none on its way.
const ASLEEP: u32 = 10;
const DISCONNECTED: u32 = 20;

#[zbus::proxy(
    interface = "org.freedesktop.NetworkManager",
    default_service = "org.freedesktop.NetworkManager",
    default_path = "/org/freedesktop/NetworkManager"
)]
trait NetworkManager {
    #[zbus(signal)]
    fn state_changed(&self, state: u32) -> zbus::Result<()>;
}

/// Whether the machine has a network at all, as one account's folder asks it. Cheap to clone; every
/// clone says the same.
#[derive(Debug, Clone)]
pub struct NetworkPresence {
    is_said_gone: Arc<AtomicBool>,
    has_default_route: fn() -> bool,
    /// When the cloud was last asked whether it can be reached while the network seemed gone, and
    /// whether it answered. Held across the question: one at a time.
    reached: Arc<Mutex<Option<(Instant, bool)>>>,
}

impl Default for NetworkPresence {
    fn default() -> Self {
        Self::new()
    }
}

impl NetworkPresence {
    /// There is a network until it is said to be gone.
    pub fn new() -> Self {
        Self::with_routes(read_default_route)
    }

    /// One that asks `has_default_route` for the routes.
    pub(crate) fn with_routes(has_default_route: fn() -> bool) -> Self {
        Self { is_said_gone: Arc::default(), has_default_route, reached: Arc::default() }
    }

    /// What NetworkManager says now: that nothing is connected, or anything else. Something new:
    /// what the cloud answered before is asked again.
    pub(crate) fn set_said_gone(&self, is_said_gone: bool) {
        if self.is_said_gone.swap(is_said_gone, Ordering::Relaxed) != is_said_gone {
            *crate::panic::lock(&self.reached) = None;
        }
    }

    #[cfg(test)]
    pub(crate) fn is_said_gone(&self) -> bool {
        self.is_said_gone.load(Ordering::Relaxed)
    }

    /// Whether there is no network: the routes are read only while NetworkManager says so.
    pub(crate) fn is_gone(&self) -> bool {
        self.is_said_gone.load(Ordering::Relaxed) && !(self.has_default_route)()
    }

    /// Whether the cloud cannot be reached: the network seems gone ([`is_gone`](Self::is_gone)),
    /// and `asks_cloud`, a short question to the cloud, found no answer, now or less than ten
    /// seconds ago. A server may be reached by a route NetworkManager does not manage. Blocking:
    /// one question at a time, and who comes meanwhile waits for its answer.
    pub(crate) fn is_out_of_reach(&self, asks_cloud: impl FnOnce() -> bool) -> bool {
        if !self.is_gone() {
            return false;
        }
        let mut reached = crate::panic::lock(&self.reached);
        if let Some((asked_at, is_reached)) = *reached {
            if asked_at.elapsed() < ANSWER_KEPT {
                return !is_reached;
            }
        }
        let is_reached = asks_cloud();
        *reached = Some((Instant::now(), is_reached));
        !is_reached
    }
}

/// Whether the kernel's tables of routes (`/proc/net/route`, `/proc/net/ipv6_route`) hold one to
/// everywhere, through anything but the loopback. Pure.
fn holds_default_route(ipv4: &str, ipv6: &str) -> bool {
    let is_everywhere_4 = |line: &str| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        matches!(fields[..], [interface, "00000000", _, _, _, _, _, "00000000", ..] if interface != "lo")
    };
    // The kernel always has one that leads nowhere, on the loopback.
    let is_everywhere_6 = |line: &str| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        matches!(fields[..], [to, "00", .., interface] if interface != "lo" && to.bytes().all(|digit| digit == b'0'))
    };
    ipv4.lines().any(is_everywhere_4) || ipv6.lines().any(is_everywhere_6)
}

/// [`holds_default_route`] of the kernel's tables now. Tables that cannot be read are no proof that
/// there is none.
fn read_default_route() -> bool {
    let Ok(ipv4) = std::fs::read_to_string("/proc/net/route") else { return true };
    // Not there where IPv6 is turned off.
    let ipv6 = std::fs::read_to_string("/proc/net/ipv6_route").unwrap_or_default();
    holds_default_route(&ipv4, &ipv6)
}

/// Asks every account's folder for a cycle each time the machine is
/// online again, and tells every account when the network is gone and when it is not any more:
/// one watcher for the daemon, whose registry knows every account.
/// For the life of the daemon; never in a test (it is the system bus).
pub async fn watch(accounts: Arc<impl Accounts>) {
    let told = Arc::clone(&accounts);
    let refresh_all = move || accounts.refresh_now();
    match zbus::Connection::system().await {
        Ok(connection) => watch_on(&connection, refresh_all, move |is_gone| told.set_network_gone(is_gone)).await,
        Err(e) => tracing::info!("no system bus ({e}); a lost network is noticed by retrying"),
    }
}

/// What a change of who NetworkManager is says of its state: nothing.
fn to_unknown(_owner: Option<UniqueName<'_>>) -> Option<u32> {
    None
}

/// Calls `on_connected` each time the state becomes "connected" from
/// anything else; and `tell_gone` with whether nothing is connected, at the start and at
/// each change. That ends with NetworkManager: nobody would say that the network is back.
pub(crate) async fn watch_on(connection: &zbus::Connection, on_connected: impl Fn(), tell_gone: impl Fn(bool)) {
    let proxy = match NetworkManagerProxy::new(connection).await {
        Ok(proxy) => proxy,
        Err(e) => {
            return tracing::info!(
                "NetworkManager is not reachable ({e}); a lost network is noticed by retrying"
            )
        }
    };
    let changes = match proxy.receive_state_changed().await {
        Ok(changes) => changes,
        Err(e) => {
            return tracing::info!(
                "cannot follow NetworkManager ({e}); a lost network is noticed by retrying"
            )
        }
    };
    let owners = match proxy.inner().receive_owner_changed().await {
        Ok(owners) => owners,
        Err(e) => return tracing::info!("cannot follow who NetworkManager is ({e}); a lost network is noticed by retrying"),
    };
    let mut said_gone = None;
    let mut say = |state: Option<u32>| {
        let is_gone = matches!(state, Some(ASLEEP | DISCONNECTED));
        if said_gone.replace(is_gone) != Some(is_gone) {
            tell_gone(is_gone);
        }
    };
    // Read after subscribing: a change since is in the stream, and is said after this.
    say(proxy.inner().get_property::<u32>("State").await.ok());
    // The state before the first signal is taken as unknown rather than
    // read: a read after subscribing could return a "connected" whose signal
    // is already in the stream, and that return would be missed. NetworkManager
    // signals only a change, so an unknown start costs no extra cycle.
    let mut last = None;
    // `None`: NetworkManager went, or another one came, which says its state when it changes. Heard
    // in the order the bus sent them: its last word may be that nothing is connected.
    let states = changes.filter_map(|signal| signal.args().ok().map(|args| Some(*args.state())));
    let mut heard = join(states, owners.map(to_unknown));
    while let Some(state) = heard.next().await {
        say(state);
        let Some(now) = state else { continue };
        if now == CONNECTED_GLOBAL && last != Some(CONNECTED_GLOBAL) {
            on_connected();
        }
        last = Some(now);
    }
    say(None);
    tracing::info!("NetworkManager's signals ended; a lost network is noticed by retrying");
}

#[cfg(test)]
mod tests;
