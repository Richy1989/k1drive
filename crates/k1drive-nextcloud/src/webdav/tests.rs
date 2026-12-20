use std::sync::atomic::{AtomicU32, Ordering};

use wiremock::ResponseTemplate;

use super::*;
use crate::fake_nextcloud::{FakeNextcloud, PASSWORD, SECRET};

#[derive(Default)]
struct Password {
    refusals: AtomicU32,
}

#[async_trait::async_trait]
impl TokenSource for Password {
    async fn access_token(&self) -> Result<String, AuthError> {
        Ok(SECRET.into())
    }

    async fn reject(&self, token: &str) {
        assert_eq!(token, SECRET);
        self.refusals.fetch_add(1, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn a_refused_password_is_sent_once() {
    let fake = FakeNextcloud::start().await;
    fake.change(|files| files.fail_with(Some(ResponseTemplate::new(401))));
    let password = Arc::new(Password::default());
    let client = WebDavClient::new(fake.client().server().clone(), Arc::clone(&password) as Arc<dyn TokenSource>, &HttpClient::direct());
    assert!(matches!(client.read_user().await, Err(CloudError::SignedOut)));
    assert_eq!(fake.requests().await, ["GET nc/ocs/v2.php/cloud/user"]);
    assert_eq!(password.refusals.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn the_signed_in_user_is_read_from_every_form_of_the_answer() {
    let fake = FakeNextcloud::start().await;
    for (fields, name, used, limit) in [
        (r#""displayname":"Me","display-name":"Me","quota":{"used":5,"quota":10}"#, "Me", 5, Some(10)),
        (r#""displayname":"Me","quota":{"used":5.0e3,"quota":-3}"#, "Me", 5000, None),
        (r#""display-name":"Me","email":"a@example.org","quota":{"used":0,"quota":0}"#, "Me", 0, Some(0)),
        (r#""email":null"#, "me", 0, None),
    ] {
        let body = format!(r#"{{"ocs":{{"data":{{"id":"me",{fields}}}}}}}"#);
        fake.change(|files| files.fail_with(Some(ResponseTemplate::new(200).set_body_string(body))));
        let user = fake.client().read_user().await.unwrap();
        assert_eq!((user.id.as_str(), user.display_name.as_str(), user.used, user.limit), ("me", name, used, limit), "{fields}");
    }
}

#[tokio::test]
async fn each_answer_of_the_server_is_its_cloud_error() {
    let fake = FakeNextcloud::start().await;
    let client = fake.client();
    client.read_user().await.unwrap();
    let said = r#"<?xml version="1.0"?><d:error xmlns:d="DAV:" xmlns:s="http://sabredav.org/ns"><s:message>Not like this</s:message></d:error>"#;
    type Is = fn(&CloudError) -> bool;
    let cases: [(u16, Is); 10] = [
        (400, |e| matches!(e, CloudError::Refused(message) if message == "status 400")),
        (403, |e| matches!(e, CloudError::Forbidden)),
        (404, |e| matches!(e, CloudError::NotFound)),
        (412, |e| matches!(e, CloudError::ItemChanged)),
        (423, |e| matches!(e, CloudError::Locked)),
        (429, |e| matches!(e, CloudError::Throttled { retry_after: Some(wait) } if wait.as_secs() == 7)),
        (503, |e| matches!(e, CloudError::Transient(_))),
        (507, |e| matches!(e, CloudError::NoSpace)),
        // A success, but no listing: a page of a proxy in between.
        (200, |e| matches!(e, CloudError::Transient(_))),
        (207, |e| matches!(e, CloudError::Transient(_))),
    ];
    for (status, is_expected) in cases {
        fake.change(|files| files.fail_with(Some(ResponseTemplate::new(status).insert_header("retry-after", "7").set_body_string(said))));
        let error = client.read_entry("").await.unwrap_err();
        assert!(is_expected(&error), "{status}: {error:?}");
        assert!(!format!("{error:?}").contains(PASSWORD));
    }
}

#[tokio::test]
async fn a_redirect_is_refused_and_not_followed() {
    let (fake, other) = (FakeNextcloud::start().await, FakeNextcloud::start().await);
    let elsewhere = other.client().server().as_url().to_string();
    fake.change(|files| files.fail_with(Some(ResponseTemplate::new(301).insert_header("location", elsewhere))));
    assert!(matches!(fake.client().read_user().await, Err(CloudError::Failed(_))));
    assert_eq!(other.requests().await, Vec::<String>::new());
}

#[tokio::test]
async fn a_content_is_read_whole_and_in_part() {
    let fake = FakeNextcloud::start().await;
    fake.change(|files| files.file("a #1%.txt", "0123456789"));
    let client = fake.client();
    for (from, end, expected) in [(0, None, "0123456789"), (3, None, "3456789"), (3, Some(5), "34"), (8, Some(50), "89"), (4, Some(4), "")] {
        let mut download = client.download("a #1%.txt", from, end).await.unwrap();
        let mut text = String::new();
        download.stream.read_to_string(&mut text).await.unwrap();
        assert_eq!((download.served_from, text.as_str()), (from, expected), "{from}..{end:?}");
    }
    // A server that ignores the range sends the whole.
    fake.change(|files| files.fail_with(Some(ResponseTemplate::new(200).insert_header("etag", "\"x\"").set_body_string("0123456789"))));
    let mut download = client.download("a #1%.txt", 3, Some(5)).await.unwrap();
    let mut text = String::new();
    download.stream.read_to_string(&mut text).await.unwrap();
    assert_eq!((download.served_from, text.as_str()), (3, "34"));
}

#[tokio::test]
async fn a_content_is_not_waited_for_as_long_as_a_listing() {
    let fake = FakeNextcloud::start().await;
    fake.change(|files| files.file("one", "1"));
    let client = fake.client();
    // The connection is there before the clock is the test's, which then runs to the limit at once.
    client.read_entry("one").await.unwrap();
    fake.change(|files| files.fail_with(Some(ResponseTemplate::new(500).set_delay(Duration::from_secs(3)))));
    tokio::time::pause();
    let said = |error: Option<CloudError>| error.map(|error| error.to_string()).unwrap_or_default();
    let answers = [
        (said(client.download("one", 0, None).await.err()), "60 s"),
        (said(client.read_entry("one").await.err()), "60 s"),
        (said(client.list_folder("").await.err()), "120 s"),
    ];
    for (said, limit) in answers {
        assert!(said.contains(&format!("did not answer in {limit}")), "{limit}: {said}");
    }
}

/// A password that goes to this computer unencrypted goes nowhere else.
#[tokio::test]
async fn a_server_on_this_computer_is_asked_through_no_proxy() {
    use k1drive_proxy::proxy_resolver::ProxyResolver;
    use k1drive_proxy::proxy_setting::{ProxyServer, ProxySetting};
    let (fake, proxy) = (FakeNextcloud::start().await, wiremock::MockServer::start().await);
    let resolver = ProxyResolver::direct();
    resolver.set_setting(ProxySetting::Manual(ProxyServer::parse(&proxy.uri(), "", "", None).unwrap()));
    let http = HttpClient::new(&resolver, "test");
    let client = WebDavClient::new(fake.client().server().clone(), Arc::new(Password::default()), &http);
    client.read_user().await.unwrap();
    let _ = crate::sign_in::LoginFlow::begin(client.server(), &http).await;
    assert_eq!(proxy.received_requests().await.unwrap().len(), 0);
}

#[tokio::test]
async fn a_sign_in_the_server_sends_back_is_in_no_error() {
    let fake = FakeNextcloud::start().await;
    let client = fake.client();
    for (status, told) in [(400, "bWU6eA=="), (400, PASSWORD), (500, PASSWORD), (405, PASSWORD), (400, "Authorization: Basic bWU6eA=="), (500, "not taken: basic bWU6eA==")] {
        let said = format!(r#"<?xml version="1.0"?><d:error xmlns:d="DAV:" xmlns:s="http://sabredav.org/ns"><s:message>Got {told}</s:message></d:error>"#);
        fake.change(|files| files.fail_with(Some(ResponseTemplate::new(status).set_body_string(said))));
        let error = client.read_entry("").await.unwrap_err();
        let shown = format!("{error:?} {error}");
        assert!(!shown.contains(told) && shown.contains(&format!("status {status}")), "{shown}");
    }
}

#[test]
fn a_reflected_value_is_not_in_a_profile_error() {
    let body = br#"{"ocs":{"data":{"id":"me","quota":{"used":"reflected-value"}}}}"#;
    let error = decode_user(body).err().unwrap();
    assert!(!format!("{error:?} {error}").contains("reflected-value"));
}

#[tokio::test]
async fn verifying_an_upload_requires_exactly_the_advertised_bytes() {
    for size in [2, 4] {
        assert!(matches!(writes::hash_exact(&b"abc"[..], size).await, Err(CloudError::Transient(_))));
    }
    assert_eq!(writes::hash_exact(&b"abc"[..], 3).await.unwrap(), "a9993e364706816aba3e25717850c26c9cd0d89d");
}

/// Two values of a field are two answers: a tag or a hash said twice, or two tags under the two
/// names, are none.
#[tokio::test]
async fn a_tag_or_hash_said_twice_in_a_write_answer_is_none() {
    const SHA1: &str = "a9993e364706816aba3e25717850c26c9cd0d89d";
    let fake = FakeNextcloud::start().await;
    let client = fake.client();
    let answer = || ResponseTemplate::new(201).insert_header("x-hash-sha1", SHA1);
    let cases = [
        (answer().insert_header("oc-etag", "\"a\"").insert_header("etag", "\"a\""), Some("a"), Some(SHA1)),
        (answer().insert_header("oc-etag", "\"a\"").append_header("oc-etag", "\"b\""), None, Some(SHA1)),
        (answer().insert_header("oc-etag", "\"a\"").insert_header("etag", "\"b\""), None, Some(SHA1)),
        (answer().insert_header("oc-etag", "W/\"a\""), None, Some(SHA1)),
        (answer().insert_header("oc-etag", "\"a\"").append_header("x-hash-sha1", "b".repeat(40)), Some("a"), None),
    ];
    for (at, (answer, etag, sha1)) in cases.into_iter().enumerate() {
        // Asked who the person is first: that is answered.
        fake.on_request(move |files, method, _| files.fail_with((method == "PUT").then(|| answer.clone())));
        let taken = client.put_file("new", writes::Place::Free, None, writes::ContentFacts { mtime: 1, sha1: SHA1 }).await.unwrap();
        assert_eq!(taken, writes::TakenContent { item: None, etag: etag.map(str::to_owned), sha1: sha1.map(str::to_owned) }, "case {at}");
    }
}

#[test]
fn a_receipt_is_read_as_the_id_it_names() {
    for (text, id) in [("00000042ocabc123", Some("42")), ("123456789ocabc", Some("123456789")), (" 00000042 ", Some("42")), ("00000042", Some("42"))] {
        assert_eq!(writes::read_receipt(text).as_deref(), id, "{text}");
    }
    for text in ["42ocabc", "ocabc", "", "00000000ocabc", "00000042-oc", "0000004 2oc"] {
        assert_eq!(writes::read_receipt(text), None, "{text}");
    }
}
