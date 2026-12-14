use konedrive_dbus::testing::TestBus;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;
use crate::proxy_setting::{ProxyLogin, ProxyServer, ProxySetting};
use crate::system_proxy::ProxyEnvironment;
use crate::testing::{TestHttpProxy, TestPortal, TestSocksProxy};

async fn server_saying_hello() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/hello")).respond_with(ResponseTemplate::new(200).set_body_string("hi")).mount(&server).await;
    server
}

fn hello(server: &MockServer) -> Url {
    Url::parse(&format!("{}/hello", server.uri())).unwrap()
}

/// `url`'s body, through `client`.
async fn get(client: &HttpClient, url: &Url) -> String {
    let response = client.client_for(url).await.unwrap().get(url.clone()).send().await.unwrap();
    assert_eq!(response.status(), 200);
    response.text().await.unwrap()
}

#[tokio::test]
async fn a_request_goes_through_a_manual_http_proxy() {
    let server = server_saying_hello().await;
    let proxy = TestHttpProxy::start().await;
    let resolver = ProxyResolver::new(ProxySetting::Manual(proxy.address().into()), None, ProxyEnvironment::default());
    let client = HttpClient::new(&resolver, "konedrive-test");

    assert_eq!(get(&client, &hello(&server)).await, "hi");
    assert_eq!(proxy.seen(), [format!("GET {}", hello(&server))]);
}

#[tokio::test]
async fn an_https_url_is_tunnelled_with_connect() {
    // The tunnel leads to a server that speaks no TLS: the request fails, after the proxy was
    // asked for the tunnel, and nothing went direct.
    let server = MockServer::start().await;
    let proxy = TestHttpProxy::start().await;
    let resolver = ProxyResolver::new(ProxySetting::Manual(proxy.address().into()), None, ProxyEnvironment::default());
    let client = HttpClient::new(&resolver, "konedrive-test");
    let port = server.address().port();
    let url = Url::parse(&format!("https://127.0.0.1:{port}/hello")).unwrap();

    assert!(client.client_for(&url).await.unwrap().get(url.clone()).send().await.is_err());
    assert_eq!(proxy.seen(), [format!("CONNECT 127.0.0.1:{port}")]);
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_request_goes_through_a_socks5_proxy() {
    let server = server_saying_hello().await;
    let proxy = TestSocksProxy::start().await;
    let resolver = ProxyResolver::new(ProxySetting::Manual(proxy.address().into()), None, ProxyEnvironment::default());
    let client = HttpClient::new(&resolver, "konedrive-test");

    assert_eq!(get(&client, &hello(&server)).await, "hi");
    assert_eq!(proxy.seen(), [format!("127.0.0.1:{}", server.address().port())]);
}

#[tokio::test]
async fn a_proxy_that_asks_for_a_login_is_given_it() {
    let server = server_saying_hello().await;
    // Characters a URL's userinfo holds encoded, and one that looks encoded already: each
    // goes as it is.
    const PASSWORD: &str = "se:c@r%3At ü";
    let http = TestHttpProxy::asking("ann", PASSWORD).await;
    let socks = TestSocksProxy::asking("ann", PASSWORD).await;
    let login = Some(ProxyLogin::new("ann", PASSWORD));
    for proxy in [ProxyServer { address: http.address(), login: login.clone() }, ProxyServer { address: socks.address(), login }] {
        let client = HttpClient::new(&ProxyResolver::new(ProxySetting::Manual(proxy), None, ProxyEnvironment::default()), "konedrive-test");
        assert_eq!(get(&client, &hello(&server)).await, "hi");
    }
    assert_eq!(http.seen(), [format!("GET {}", hello(&server))]);
    assert_eq!(socks.seen(), [format!("127.0.0.1:{}", server.address().port())]);

    // The tunnel for an `https://` URL is asked for with the login too.
    let port = server.address().port();
    let url = Url::parse(&format!("https://127.0.0.1:{port}/hello")).unwrap();
    let client = HttpClient::new(
        &ProxyResolver::new(ProxySetting::Manual(ProxyServer { address: http.address(), login: Some(ProxyLogin::new("ann", PASSWORD)) }), None, ProxyEnvironment::default()),
        "konedrive-test",
    );
    assert!(client.client_for(&url).await.unwrap().get(url.clone()).send().await.is_err(), "no TLS behind the tunnel");
    assert_eq!(http.seen().last().unwrap(), &format!("CONNECT 127.0.0.1:{port}"));

    // Without it, both refuse.
    let client = HttpClient::new(&ProxyResolver::new(ProxySetting::Manual(http.address().into()), None, ProxyEnvironment::default()), "konedrive-test");
    let refused = client.client_for(&hello(&server)).await.unwrap().get(hello(&server)).send().await.unwrap();
    assert_eq!(refused.status(), 407);
    let client = HttpClient::new(&ProxyResolver::new(ProxySetting::Manual(socks.address().into()), None, ProxyEnvironment::default()), "konedrive-test");
    assert!(client.client_for(&hello(&server)).await.unwrap().get(hello(&server)).send().await.is_err());
    assert_eq!(socks.seen().last().unwrap(), "refused");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn under_the_systems_settings_each_host_goes_its_own_way() {
    let proxied = server_saying_hello().await;
    let direct = server_saying_hello().await;
    // With the login the system keeps for it, as GNOME's settings give it.
    let proxy = TestHttpProxy::asking("ann", "secret").await;
    let bus = TestBus::start();
    let with_login = proxy.address().to_string().replace("http://", "http://ann:secret@");
    let portal = TestPortal::default().answering(&format!("{}/", proxied.uri()), &[&with_login]);
    let _served = portal.serve(bus.address()).await;
    let resolver = ProxyResolver::new(ProxySetting::System, Some(bus.connect().await), ProxyEnvironment::default());
    let client = HttpClient::new(&resolver, "konedrive-test");

    assert_eq!(get(&client, &hello(&proxied)).await, "hi");
    assert_eq!(get(&client, &hello(&direct)).await, "hi");
    assert_eq!(proxy.seen(), [format!("GET {}", hello(&proxied))]);
    assert_eq!(portal.asked(), [format!("{}/", proxied.uri()), format!("{}/", direct.uri())]);
}

#[tokio::test]
async fn a_change_of_the_setting_takes_the_next_request_the_new_way() {
    let server = server_saying_hello().await;
    let proxy = TestHttpProxy::start().await;
    let resolver = ProxyResolver::direct();
    let client = HttpClient::new(&resolver, "konedrive-test");

    assert_eq!(get(&client, &hello(&server)).await, "hi");
    assert!(proxy.seen().is_empty());

    resolver.set_setting(ProxySetting::Manual(proxy.address().into()));
    assert_eq!(get(&client, &hello(&server)).await, "hi");
    assert_eq!(proxy.seen().len(), 1, "the connection kept from before is not used");

    resolver.set_setting(ProxySetting::NoProxy);
    assert_eq!(get(&client, &hello(&server)).await, "hi");
    assert_eq!(proxy.seen().len(), 1);
}

/// A redirect comes back to the caller, to the same host too.
#[tokio::test]
async fn a_redirect_comes_back_as_it_is() {
    let server = server_saying_hello().await;
    Mock::given(path("/here"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "/hello"))
        .mount(&server)
        .await;
    let here = Url::parse(&format!("{}/here", server.uri())).unwrap();
    let answer = HttpClient::direct().client_for(&here).await.unwrap().get(here.clone()).send().await.unwrap();
    assert_eq!((answer.status(), answer.headers()["location"].to_str().unwrap()), (reqwest::StatusCode::FOUND, "/hello"));
}
