use konedrive_dbus::testing::TestBus;

use super::*;
use crate::proxy_setting::{ProxyAddress, ProxyLogin};
use crate::testing::TestPortal;

fn url(text: &str) -> Url {
    Url::parse(text).unwrap()
}

fn through(text: &str) -> HostProxy {
    HostProxy::Through(ProxyAddress::parse(text).unwrap().into())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_host_gets_what_the_portal_says_for_it() {
    let bus = TestBus::start();
    let portal = TestPortal::default()
        .answering("https://graph.example:443/", &["http://proxy.example:3128", "direct://"])
        .answering("https://files.example:443/", &["direct://"]);
    let _served = portal.serve(bus.address()).await;
    let resolver = ProxyResolver::new(ProxySetting::System, Some(bus.connect().await), ProxyEnvironment::default());

    assert_eq!(resolver.proxy_for(&url("https://graph.example/v1.0/me/drive?$select=id")).await, through("http://proxy.example:3128"));
    assert_eq!(resolver.proxy_for(&url("https://files.example/download?tempauth=secret")).await, HostProxy::Direct);
    // Neither a path nor a query reaches the portal.
    assert_eq!(portal.asked(), ["https://graph.example:443/", "https://files.example:443/"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_is_kept_and_forgotten_at_a_change() {
    let bus = TestBus::start();
    let portal = TestPortal::default().answering("https://graph.example:443/", &["socks5://proxy.example:1080"]);
    let _served = portal.serve(bus.address()).await;
    let resolver = ProxyResolver::new(ProxySetting::System, Some(bus.connect().await), ProxyEnvironment::default());
    let graph = url("https://graph.example/a");

    assert_eq!(resolver.proxy_for(&graph).await, through("socks5://proxy.example:1080"));
    assert_eq!(resolver.proxy_for(&url("https://graph.example/b")).await, through("socks5://proxy.example:1080"));
    assert_eq!(portal.asked().len(), 1, "the answer is kept");

    assert!(resolver.set_setting(ProxySetting::NoProxy));
    assert!(resolver.set_setting(ProxySetting::System));
    assert_eq!(resolver.proxy_for(&graph).await, through("socks5://proxy.example:1080"));
    assert_eq!(portal.asked().len(), 2, "a change forgets what the system said");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_asked_for_before_a_change_is_not_kept() {
    let bus = TestBus::start();
    let portal = TestPortal::default().answering("https://graph.example:443/", &["socks5://proxy.example:1080"]).held();
    let _served = portal.serve(bus.address()).await;
    let resolver = ProxyResolver::new(ProxySetting::System, Some(bus.connect().await), ProxyEnvironment::default());
    let graph = url("https://graph.example/a");
    let asking = tokio::spawn({
        let (resolver, graph) = (Arc::clone(&resolver), graph.clone());
        async move { resolver.proxy_for(&graph).await }
    });
    while portal.asked().is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // The choice changes and comes back while the portal is being asked.
    assert!(resolver.set_setting(ProxySetting::NoProxy));
    assert!(resolver.set_setting(ProxySetting::System));
    portal.open();
    assert_eq!(asking.await.unwrap(), through("socks5://proxy.example:1080"), "the request asked goes on its answer");
    assert_eq!(resolver.proxy_for(&graph).await, through("socks5://proxy.example:1080"));
    assert_eq!(portal.asked().len(), 2, "the answer asked for under the earlier choice was not kept");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_no_portal_the_environment_answers() {
    let bus = TestBus::start();
    let environment = ProxyEnvironment { https: "http://env.example:8080".into(), no: "files.example".into(), ..Default::default() };
    let on_a_bus = ProxyResolver::new(ProxySetting::System, Some(bus.connect().await), environment.clone());
    assert_eq!(on_a_bus.proxy_for(&url("https://graph.example/")).await, through("http://env.example:8080"));
    assert_eq!(on_a_bus.proxy_for(&url("https://a.files.example/")).await, HostProxy::Direct);

    let without_a_bus = ProxyResolver::new(ProxySetting::System, None, environment);
    assert_eq!(without_a_bus.proxy_for(&url("https://graph.example/")).await, through("http://env.example:8080"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_proxy_and_manual_never_ask_the_system() {
    let bus = TestBus::start();
    let portal = TestPortal::default().answering("https://graph.example:443/", &["http://proxy.example:3128"]);
    let _served = portal.serve(bus.address()).await;
    let environment = ProxyEnvironment { all: "http://env.example:8080".into(), ..Default::default() };
    let resolver = ProxyResolver::new(ProxySetting::NoProxy, Some(bus.connect().await), environment);

    assert_eq!(resolver.proxy_for(&url("https://graph.example/")).await, HostProxy::Direct);
    let manual = ProxyServer { address: ProxyAddress::parse("https://mine.example:443").unwrap(), login: Some(ProxyLogin::new("ann", "secret")) };
    resolver.set_setting(ProxySetting::Manual(manual.clone()));
    assert_eq!(resolver.proxy_for(&url("https://graph.example/")).await, HostProxy::Through(manual));
    assert!(portal.asked().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unusable_system_proxy_is_gone_around() {
    let bus = TestBus::start();
    let portal = TestPortal::default()
        .answering("https://graph.example:443/", &["socks4://old.example:1080"])
        .answering("https://files.example:443/", &["http://ann:secret@proxy.example:3128"]);
    let _served = portal.serve(bus.address()).await;
    let resolver = ProxyResolver::new(ProxySetting::System, Some(bus.connect().await), ProxyEnvironment::default());
    assert_eq!(resolver.proxy_for(&url("https://graph.example/")).await, HostProxy::Direct);
    // One with a login is not gone around: it is used with it.
    let logged_in = ProxyServer { address: ProxyAddress::parse("http://proxy.example:3128").unwrap(), login: Some(ProxyLogin::new("ann", "secret")) };
    assert_eq!(resolver.proxy_for(&url("https://files.example/")).await, HostProxy::Through(logged_in));
}

#[tokio::test]
async fn a_change_is_told_to_whoever_follows_it() {
    let resolver = ProxyResolver::direct();
    let mut changes = resolver.changes();
    assert!(!resolver.set_setting(ProxySetting::NoProxy), "the choice already");
    assert!(!changes.has_changed().unwrap());
    assert!(resolver.set_setting(ProxySetting::System));
    assert!(changes.has_changed().unwrap());
    assert_eq!(*changes.borrow_and_update(), ProxySetting::System);
    assert_eq!(resolver.setting(), ProxySetting::System);
}
