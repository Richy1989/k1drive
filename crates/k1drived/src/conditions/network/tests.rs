use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use k1drive_dbus::testing::TestBus;
use zbus::object_server::SignalEmitter;

struct FakeNetworkManager {
    state: u32,
}

#[zbus::interface(name = "org.freedesktop.NetworkManager")]
impl FakeNetworkManager {
    #[zbus(property)]
    fn state(&self) -> u32 {
        self.state
    }

    /// NetworkManager's `StateChanged`, under another Rust name: the
    /// property's own `state_changed` (its `PropertiesChanged`) takes that.
    #[zbus(signal, name = "StateChanged")]
    async fn announce_state(emitter: &SignalEmitter<'_>, state: u32) -> zbus::Result<()>;
}

#[tokio::test]
async fn coming_back_online_asks_for_a_cycle_once() {
    let bus = TestBus::start();
    let server = bus
        .builder()
        .name("org.freedesktop.NetworkManager")
        .serve_at("/org/freedesktop/NetworkManager", FakeNetworkManager { state: 20 })
        .build()
        .await
        .unwrap();
    let client = bus.connect().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    tokio::spawn(async move {
        super::watch_on(&client, move || {
            counted.fetch_add(1, Ordering::SeqCst);
        }, |_| {})
        .await
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let iface = server
        .object_server()
        .interface::<_, FakeNetworkManager>("/org/freedesktop/NetworkManager")
        .await
        .unwrap();
    for state in [20, 70, 70, 20, 70] {
        FakeNetworkManager::announce_state(iface.signal_emitter(), state).await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(calls.load(Ordering::SeqCst), 2, "each return to connected counts once");
}

/// What is told of the network while NetworkManager says `states`, its first before the watch.
async fn told_of(first: u32, states: &[u32], leaves: bool) -> Vec<bool> {
    let bus = TestBus::start();
    let path = "/org/freedesktop/NetworkManager";
    let server = bus.builder().name("org.freedesktop.NetworkManager").serve_at(path, FakeNetworkManager { state: first }).build().await.unwrap();
    let client = bus.connect().await;
    let told = Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = Arc::clone(&told);
    let watching = tokio::spawn(async move { super::watch_on(&client, || {}, move |is_gone| kept.lock().unwrap().push(is_gone)).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let iface = server.object_server().interface::<_, FakeNetworkManager>(path).await.unwrap();
    for state in states {
        FakeNetworkManager::announce_state(iface.signal_emitter(), *state).await.unwrap();
    }
    if leaves {
        assert!(server.release_name("org.freedesktop.NetworkManager").await.unwrap());
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    watching.abort();
    let told = told.lock().unwrap().clone();
    told
}

#[tokio::test]
async fn the_network_is_gone_while_nothing_is_connected_and_no_longer_than_networkmanager_is_there() {
    // Disconnecting, connecting, and connected to this site alone are no "gone".
    assert_eq!(told_of(70, &[30, 20, 40, 50, 60, 70], false).await, [false, true, false]);
    assert_eq!(told_of(20, &[], false).await, [true], "it was gone at the start");
    assert_eq!(told_of(70, &[10], false).await, [false, true], "asleep, or its networking turned off");
    assert_eq!(told_of(70, &[20], true).await, [false, true, false], "nobody is there to say that it is back");
}

#[test]
fn a_route_to_everywhere_is_found_in_the_kernels_tables() {
    let head = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n";
    let local = "eth0\t0000A8C0\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\t0\t0\nwg0\t0100400A\t00000000\t0005\t0\t0\t0\tFFFFFFFF\t0\t0\t0\n";
    let everywhere = "eth0\t00000000\t0100A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n";
    let zeros = "0".repeat(32);
    let unreachable = format!("{zeros} 00 {zeros} 00 {zeros} ffffffff 00000001 00000000 00200200       lo\n");
    let link = format!("fe80{} 40 {zeros} 00 {zeros} 00000400 00000001 00000000 00000001     eth0\n", "0".repeat(28));
    let everywhere_6 = format!("{zeros} 00 {zeros} 00 fe80{} 00000400 00000001 00000000 00000003     eth0\n", "0".repeat(28));
    assert!(!super::holds_default_route("", ""));
    assert!(!super::holds_default_route(&format!("{head}{local}"), &format!("{unreachable}{link}")));
    assert!(super::holds_default_route(&format!("{head}{local}{everywhere}"), &unreachable));
    assert!(super::holds_default_route(head, &format!("{link}{everywhere_6}{unreachable}")));
}

#[test]
fn the_network_is_gone_only_where_there_is_no_route_either() {
    // Something NetworkManager does not manage may connect the machine.
    for (is_said_gone, has_route, is_gone) in [(true, false, true), (true, true, false), (false, false, false), (false, true, false)] {
        let presence = super::NetworkPresence::with_routes(if has_route { || true } else { || false });
        presence.clone().set_said_gone(is_said_gone);
        assert_eq!(presence.is_gone(), is_gone, "said {is_said_gone}, a route {has_route}");
    }
}

/// While the network seems gone, the cloud is asked once, and its answer kept until NetworkManager
/// says something new; while it does not seem gone, the cloud is not asked here at all.
#[test]
fn the_cloud_is_out_of_reach_only_where_one_short_question_finds_no_answer() {
    let presence = super::NetworkPresence::with_routes(|| false);
    let asked = AtomicUsize::new(0);
    let ask = |answers: bool| {
        let asked = &asked;
        move || {
            asked.fetch_add(1, Ordering::SeqCst);
            answers
        }
    };
    assert!(!presence.is_out_of_reach(ask(false)), "the network does not seem gone");
    presence.set_said_gone(true);
    assert!(presence.is_out_of_reach(ask(false)));
    assert!(presence.is_out_of_reach(ask(true)), "the answer is kept");
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    // NetworkManager says something new, and a server answers by a route it does not manage.
    presence.set_said_gone(false);
    presence.set_said_gone(true);
    assert!(!presence.is_out_of_reach(ask(true)));
    assert!(!presence.clone().is_out_of_reach(ask(false)), "every clone keeps the same answer");
    assert_eq!(asked.load(Ordering::SeqCst), 2);
}
