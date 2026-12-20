//! `Accounts.SignIn`, `Accounts.SignInWithDeviceCode`, `Accounts.SignInToService` and
//! `Accounts.SignInToServer` over a
//! private test bus: a sign-in for a new account belongs to no account, and the account is
//! made, named by its email, only once it has succeeded; a sign-in that did not succeed never
//! made anything. Microsoft, Google and Nextcloud are wiremock; the secret store is in memory.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use futures_util::StreamExt;
use k1drive_dbus::accounts::{AccountProxy, AccountsProxy, SignInFinishedStream};
use k1drive_dbus::sign_in::{ALREADY_ADDED, CANCELLED, FAILED, SIGNED_IN};
use k1drive_dbus::testing::TestBus;
use k1drive_dbus::ACCOUNTS_PATH;
use k1drived::account::secret::SecretId;
use k1drived::account::testing::SecretMemoryStore;
use k1drived::config::Paths;
use serde_json::json;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};
use zbus::OwnedObjectPath;

/// What a `SignInFinished` said: the sign-in's number, the outcome, the message, the account.
type Finished = (u32, String, String, String);

/// The daemon with no account, a client of it that hears every `SignInFinished`, and
/// Microsoft played by wiremock: the code `good-code` signs `test@outlook.com` in, drive `D1`.
struct Setup {
    daemon: k1drived::daemon::startup::Daemon,
    client: zbus::Connection,
    manager: AccountsProxy<'static>,
    finished: SignInFinishedStream,
    secret_store: Arc<SecretMemoryStore>,
    server: MockServer,
    dir: tempfile::TempDir,
    _bus: TestBus,
}

async fn setup(sign_in_timeout: Duration) -> Setup {
    let bus = TestBus::start();
    let server = MockServer::start().await;
    mock_microsoft(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let secret_store = Arc::new(SecretMemoryStore::default());
    let daemon = start_daemon(&bus, dir.path(), endpoints(&server), secret_store.clone(), sign_in_timeout).await;
    let client = bus.connect().await;
    let manager = AccountsProxy::builder(&client).cache_properties(zbus::proxy::CacheProperties::No).build().await.unwrap();
    let finished = manager.receive_sign_in_finished().await.unwrap();
    Setup { daemon, client, manager, finished, secret_store, server, dir, _bus: bus }
}

/// Another Microsoft account: the code `code` signs it in, with `email` (or none) and `drive`.
async fn mock_identity(server: &MockServer, code: &str, token: &str, email: Option<&str>, drive: &str) {
    Mock::given(method("POST"))
        .and(path(TOKEN_PATH))
        .and(body_string_contains("grant_type=authorization_code"))
        .and(body_string_contains(format!("code={code}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"token_type": "Bearer", "access_token": token, "expires_in": 3600, "refresh_token": format!("R-{token}")}),
        ))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me"))
        .and(header("authorization", format!("Bearer {token}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"displayName": "Somebody", "mail": email})))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/drive"))
        .and(header("authorization", format!("Bearer {token}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": drive, "quota": {"used": 1u64, "total": 2u64}})))
        .mount(server)
        .await;
}

impl Setup {
    /// The next `SignInFinished`.
    async fn next_finished(&mut self) -> Finished {
        let signal = tokio::time::timeout(Duration::from_secs(20), self.finished.next())
            .await
            .expect("no SignInFinished came")
            .expect("the signal stream ended");
        let said = signal.args().unwrap();
        (said.sign_in, said.outcome.clone(), said.message.clone(), said.account.to_string())
    }

    /// No further `SignInFinished` comes.
    async fn no_more_finished(&mut self) {
        let more = tokio::time::timeout(Duration::from_millis(300), self.finished.next()).await;
        assert!(more.is_err(), "a second SignInFinished: {:?}", more.unwrap().map(|s| format!("{:?}", s.args())));
    }

    async fn account(&self, path: &str) -> AccountProxy<'static> {
        AccountProxy::builder(&self.client)
            .path(path.to_owned())
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await
            .unwrap()
    }

    fn config_text(&self) -> String {
        std::fs::read_to_string(Paths::in_dir(self.dir.path()).config_file).unwrap_or_default()
    }

    /// A `SignIn` played to its end in the browser with `answer`: how it ended, without
    /// its number, which is the one `SignIn` answered.
    async fn sign_in_with(&mut self, answer: &str) -> (String, String, String) {
        let (sign_in, url) = self.manager.sign_in("", "", "read-only").await.unwrap();
        assert_eq!(simulate_browser(&url, answer).await.status(), 200);
        let (ended, outcome, message, account) = self.next_finished().await;
        assert_eq!(ended, sign_in);
        (outcome, message, account)
    }

    /// The daemon has `accounts` accounts and nothing else: in `List`, in `config.toml`,
    /// in the state directory, in the secret store, on the bus and among the folders. So a
    /// sign-in that is under way, or did not succeed, has made nothing.
    async fn there_are(&self, accounts: usize) {
        assert_eq!(self.manager.list().await.unwrap().len(), accounts, "List");
        let config = self.config_text();
        assert_eq!(config.matches("[[accounts]]").count(), accounts, "{config}");
        let dirs: Vec<_> = std::fs::read_dir(Paths::in_dir(self.dir.path()).state_dir.join("accounts"))
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        assert_eq!(dirs.len(), accounts, "the state directory: {dirs:?}");
        assert_eq!(self.secret_store.count(), accounts, "the stored tokens");
        let objects = introspect(&self.client, ACCOUNTS_PATH).await;
        assert_eq!(objects.matches("<node name=").count(), accounts, "the objects on the bus: {objects}");
        assert_eq!(self.daemon.manager.accounts().len(), accounts);
        assert_eq!(self.daemon.manager.registry().accounts().len(), accounts, "the folders");
    }
}

/// The scope a sign-in address asks for.
fn scope_of(url: &str) -> String {
    let url = url::Url::parse(url).unwrap();
    url.query_pairs().find(|(key, _)| key == "scope").map(|(_, scope)| scope.into_owned()).unwrap_or_default()
}

fn id_of(path: &str) -> k1drived::config::AccountId {
    k1drived::config::AccountId::new(path.rsplit('/').next().unwrap())
}

/// A `SignIn` that succeeds: nothing exists for it until the browser has answered; then
/// the account is in `List` under its email, signed in, with one `signed-in` naming its
/// path.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_that_succeeds_makes_the_account_under_its_email() {
    let mut s = setup(Duration::from_secs(10)).await;
    // Everything `Accounts` says, in the order it is said.
    let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).path(ACCOUNTS_PATH).build().unwrap();
    let mut said = zbus::MessageStream::for_match_rule(rule, &s.client, None).await.unwrap();
    let (sign_in, url) = s.manager.sign_in("", "", "read-only").await.unwrap();
    assert!(url.contains("prompt=select_account"), "Microsoft's account picker: {url}");
    assert_eq!(scope_of(&url), "Files.Read User.Read offline_access", "the scope of the mode chosen");

    // Under way: nothing of it anywhere.
    s.there_are(0).await;

    let page = simulate_browser(&url, "code=good-code").await.text().await.unwrap();
    assert!(page.contains("<p>Signed in as test@outlook.com.</p>"), "the browser reads how it ended: {page}");
    let (ended, outcome, message, path) = s.next_finished().await;
    assert_eq!((ended, outcome.as_str(), message.as_str()), (sign_in, SIGNED_IN, "test@outlook.com"));
    // Listed, signed in, under its final label, by the time the signal is read.
    let listed: Vec<String> = s.manager.list().await.unwrap().iter().map(|p| p.to_string()).collect();
    assert_eq!(listed, [path.clone()]);
    // And `List` said so before `SignInFinished` did.
    let mut is_listed_first = false;
    loop {
        let message = tokio::time::timeout(Duration::from_secs(5), said.next()).await.unwrap().unwrap().unwrap();
        match message.header().member().map(|member| member.as_str().to_owned()).as_deref() {
            Some("SignInFinished") => break,
            Some("PropertiesChanged") => {
                let (_, changed, _): (String, std::collections::HashMap<String, zbus::OwnedVariant>, Vec<String>) = message.body().deserialize().unwrap();
                is_listed_first |= changed.contains_key("List");
            }
            _ => {}
        }
    }
    assert!(is_listed_first, "List before SignInFinished");
    let account = s.account(&path).await;
    assert_eq!(account.label().await.unwrap(), "test@outlook.com");
    assert_eq!(account.state().await.unwrap(), "signed-in");
    assert_eq!(account.mode().await.unwrap(), "read-only");
    let config = s.config_text();
    // The drive's id as a drive id is made: its letters in lower case.
    assert!(config.contains("label = \"test@outlook.com\"") && config.contains("drive_id = \"d1\""), "{config}");
    assert!(config.contains("login_hint = \"test@outlook.com\"") && !config.contains("draft"), "{config}");
    assert!(config.contains("mode = \"read-only\""), "{config}");
    assert_eq!(s.secret_store.current(&SecretId::AccountToken(id_of(&path))).as_deref(), Some("RT1"));
    s.there_are(1).await;
    s.no_more_finished().await;

    // It is an account like any other: it is removed.
    s.manager.remove(&OwnedObjectPath::try_from(path).unwrap().as_ref()).await.unwrap();
    s.there_are(0).await;
    s.no_more_finished().await;
}

/// A sign-in the browser refuses, one that is cancelled and one a newer `SignIn` ends each
/// say how they ended, and nothing was ever made. `CancelSignIn` says whether it
/// cancelled: with a number that is not under way it changes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_and_a_cancelled_sign_in_make_nothing() {
    let mut s = setup(Duration::from_secs(10)).await;

    let (outcome, message, account) = s.sign_in_with("error=access_denied").await;
    assert_eq!((outcome.as_str(), message.as_str(), account.as_str()), (FAILED, "Access was denied in the browser.", "/"));
    s.there_are(0).await;

    let (sign_in, url) = s.manager.sign_in("", "", "read-only").await.unwrap();
    // Not this one's number: one that ended, and one that never was.
    assert!(!s.manager.cancel_sign_in(sign_in - 1).await.unwrap());
    assert!(!s.manager.cancel_sign_in(sign_in + 7).await.unwrap());
    s.no_more_finished().await;
    assert!(s.manager.cancel_sign_in(sign_in).await.unwrap(), "under way: this call ended it");
    assert_eq!(s.next_finished().await, (sign_in, CANCELLED.to_owned(), String::new(), "/".to_owned()));
    // Cancelled already: nothing more is said, and what the browser answers now is dropped.
    assert!(!s.manager.cancel_sign_in(sign_in).await.unwrap());
    let _ = reqwest::get(redirect_of(&url, "code=good-code")).await;
    s.no_more_finished().await;
    s.there_are(0).await;

    // A newer sign-in ends the one under way.
    let (sign_in, _url) = s.manager.sign_in("", "", "read-only").await.unwrap();
    let (newer, _url) = s.manager.sign_in("", "", "read-only").await.unwrap();
    assert_eq!(s.next_finished().await, (sign_in, CANCELLED.to_owned(), String::new(), "/".to_owned()));
    assert!(s.manager.cancel_sign_in(newer).await.unwrap());
    assert_eq!(s.next_finished().await, (newer, CANCELLED.to_owned(), String::new(), "/".to_owned()));
    s.there_are(0).await;
    s.no_more_finished().await;
}

/// The address the browser is sent back to for the sign-in of `authorize_url`, with `answer`.
fn redirect_of(authorize_url: &str, answer: &str) -> String {
    let url = url::Url::parse(authorize_url).unwrap();
    let get = |name: &str| url.query_pairs().find(|(k, _)| k == name).unwrap().1.into_owned();
    format!("{}/?{answer}&state={}", get("redirect_uri").replace("localhost", "127.0.0.1"), get("state"))
}

/// A sign-in nobody finishes ends at the timeout as `failed`, and nothing was made.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_that_times_out_makes_nothing() {
    let mut s = setup(Duration::from_millis(300)).await;
    let (sign_in, _url) = s.manager.sign_in("", "", "read-only").await.unwrap();
    let (ended, outcome, message, account) = s.next_finished().await;
    assert_eq!((ended, outcome.as_str(), account.as_str()), (sign_in, FAILED, "/"));
    assert!(message.starts_with("Timed out waiting for the browser"), "{message}");
    s.there_are(0).await;
    s.no_more_finished().await;
}

/// A drive another account has is `already-added`, naming that account; the label of an
/// account whose email is another account's label, and of one with no email.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_drive_decides_whether_an_account_is_added_and_the_email_names_it() {
    let mut s = setup(Duration::from_secs(10)).await;
    let (outcome, _, first) = s.sign_in_with("code=good-code").await;
    assert_eq!(outcome, SIGNED_IN);

    // The same Microsoft account again: the account that has the drive, and nothing made.
    let (sign_in, url) = s.manager.sign_in("", "", "read-only").await.unwrap();
    let page = simulate_browser(&url, "code=good-code").await.text().await.unwrap();
    assert!(page.contains("<p>This Microsoft account is already connected as &#39;test@outlook.com&#39;.</p>"), "{page}");
    let (ended, outcome, message, account) = s.next_finished().await;
    assert_eq!(ended, sign_in);
    assert_eq!((outcome.as_str(), message.as_str(), account.as_str()), (ALREADY_ADDED, "test@outlook.com", first.as_str()));
    s.there_are(1).await;

    // Another account whose email is, whatever the case, the label of an account that is
    // not that drive: the name decides nothing, and the label is the next free one.
    s.daemon.manager.add("ANN@live.com", &s.daemon.connection).await.unwrap();
    mock_identity(&s.server, "ann-code", "AT2", Some("ann@live.com"), "D2").await;
    let (outcome, message, second) = s.sign_in_with("code=ann-code").await;
    assert_eq!((outcome.as_str(), message.as_str()), (SIGNED_IN, "ann@live.com 2"));
    assert_eq!(s.account(&second).await.label().await.unwrap(), "ann@live.com 2");

    // No email: `Personal`.
    mock_identity(&s.server, "nameless-code", "AT3", None, "D3").await;
    let (outcome, message, third) = s.sign_in_with("code=nameless-code").await;
    assert_eq!((outcome.as_str(), message.as_str()), (SIGNED_IN, "Personal"));
    assert_eq!(s.manager.list().await.unwrap().last().map(|p| p.to_string()), Some(third));
    s.no_more_finished().await;
}

/// One sign-in at a time: a second `SignIn` ends the first as `cancelled`, and each
/// client is told of its own number.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_sign_in_ends_the_first_as_cancelled() {
    let mut s = setup(Duration::from_secs(10)).await;
    let other = s._bus.connect().await;
    let other = AccountsProxy::builder(&other).cache_properties(zbus::proxy::CacheProperties::No).build().await.unwrap();
    let (first, first_url) = s.manager.sign_in("", "", "read-only").await.unwrap();
    let (second, url) = other.sign_in("", "", "read-only").await.unwrap();
    assert_ne!(first, second, "a number is given once");
    assert_eq!(s.next_finished().await, (first, CANCELLED.to_owned(), String::new(), "/".to_owned()));
    s.there_are(0).await;

    // The first one's browser answers too late: nothing comes of it. The second is the
    // one that signs in, and its outcome carries its own number.
    let _ = reqwest::get(redirect_of(&first_url, "code=good-code")).await;
    assert_eq!(simulate_browser(&url, "code=good-code").await.status(), 200);
    let (ended, outcome, _, account) = s.next_finished().await;
    assert_eq!((ended, outcome.as_str()), (second, SIGNED_IN));
    assert_eq!(s.manager.list().await.unwrap().iter().map(|p| p.to_string()).collect::<Vec<_>>(), [account]);
    s.there_are(1).await;
    s.no_more_finished().await;
}

/// A refused call ends nothing: a `SignIn` that is refused, here for a `config.toml` that
/// cannot be read or a tenant that cannot be one, leaves the sign-in under way as it was.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_call_leaves_the_sign_in_under_way() {
    let mut s = setup(Duration::from_secs(10)).await;
    let (first, url) = s.manager.sign_in("", "", "read-only").await.unwrap();
    let config = Paths::in_dir(s.dir.path()).config_file;
    std::fs::write(&config, b"this is not = = toml").unwrap();
    assert!(s.manager.sign_in("", "", "read-only").await.is_err(), "refused before the browser is opened");
    assert!(s.manager.sign_in(CLIENT_ID, "a/b", "read-only").await.is_err());
    s.no_more_finished().await;

    // The first one is still the one under way: it signs in once the file can be read.
    std::fs::remove_file(&config).unwrap();
    assert_eq!(simulate_browser(&url, "code=good-code").await.status(), 200);
    let (ended, outcome, _, _) = s.next_finished().await;
    assert_eq!((ended, outcome.as_str()), (first, SIGNED_IN));
    s.there_are(1).await;
    s.no_more_finished().await;
}

/// A sign-in whose account cannot be written to `config.toml` is `failed`, and nothing is
/// left of what it began to make.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_whose_account_cannot_be_saved_makes_nothing() {
    let mut s = setup(Duration::from_secs(10)).await;
    let (sign_in, url) = s.manager.sign_in("", "", "read-only").await.unwrap();
    std::fs::write(Paths::in_dir(s.dir.path()).config_file, b"this is not = = toml").unwrap();
    assert_eq!(simulate_browser(&url, "code=good-code").await.status(), 200);
    let (ended, outcome, message, account) = s.next_finished().await;
    assert_eq!((ended, outcome.as_str(), account.as_str()), (sign_in, FAILED, "/"), "{message}");
    assert!(!message.is_empty());
    s.there_are(0).await;
    s.no_more_finished().await;
}

/// A token the secret store does not take: `failed`, and the entry, the directory and the
/// object the account was being made with are taken back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_whose_token_cannot_be_stored_makes_nothing() {
    let mut s = setup(Duration::from_secs(10)).await;
    s.secret_store.set_locked(true);
    let (outcome, message, account) = s.sign_in_with("code=good-code").await;
    assert_eq!((outcome.as_str(), account.as_str()), (FAILED, "/"), "{message}");
    s.there_are(0).await;
    s.no_more_finished().await;
}

/// A development build serves `io.github.kartas39.K1Drive.DevTools` as its XML says, and its `AddAccount`
/// adds a signed-out account; a release build serves none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dev_tools_are_a_development_builds() {
    let s = setup(Duration::from_secs(5)).await;
    let live = introspect(&s.client, ACCOUNTS_PATH).await;
    #[cfg(not(feature = "dev-tools"))]
    assert!(!live.contains(k1drive_dbus::DEV_TOOLS_INTERFACE_NAME), "{live}");
    #[cfg(feature = "dev-tools")]
    {
        const XML: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../dbus/io.github.kartas39.K1Drive.DevTools.xml"));
        let name = k1drive_dbus::DEV_TOOLS_INTERFACE_NAME;
        assert_eq!(signature_lines(&live, name), signature_lines(XML, name));
        let tools = k1drive_dbus::accounts::DevToolsProxy::new(&s.client).await.unwrap();
        let added = tools.add_account("Local").await.unwrap();
        assert_eq!(s.manager.list().await.unwrap(), [added.clone()]);
        assert_eq!(s.account(added.as_str()).await.state().await.unwrap(), "signed-out");
        assert_eq!(s.account(added.as_str()).await.label().await.unwrap(), "Local");
    }
}

/// A sign-in with an app registration of one's own: its address is the tenant's, with its
/// client ID, and the account it makes keeps both, in `config.toml` and as `ClientId` and
/// `Tenant`. Its token is exchanged at the tenant's own endpoint.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_with_an_own_registration_makes_an_account_that_keeps_it() {
    let mut s = setup(Duration::from_secs(10)).await;
    Mock::given(method("POST"))
        .and(path("/contoso.onmicrosoft.com/oauth2/v2.0/token"))
        .and(body_string_contains(format!("client_id={CLIENT_ID}")))
        .and(body_string_contains("code=work-code"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"token_type": "Bearer", "access_token": "AT1", "expires_in": 3600, "refresh_token": "RT-work"}),
        ))
        .expect(1)
        .mount(&s.server)
        .await;
    let (sign_in, url) = s.manager.sign_in(CLIENT_ID, " contoso.onmicrosoft.com ", "read-only").await.unwrap();
    let parsed = url::Url::parse(&url).unwrap();
    assert_eq!(parsed.path(), "/contoso.onmicrosoft.com/oauth2/v2.0/authorize");
    assert!(parsed.query_pairs().any(|(k, v)| k == "client_id" && v == CLIENT_ID), "{url}");
    assert_eq!(simulate_browser(&url, "code=work-code").await.status(), 200);
    let (ended, outcome, _, account) = s.next_finished().await;
    assert_eq!((ended, outcome.as_str()), (sign_in, SIGNED_IN));

    let config = s.daemon.manager.config().snapshot();
    let [entry] = config.accounts.as_slice() else { panic!("one account: {config:?}") };
    let written = std::fs::read_to_string(Paths::in_dir(s.dir.path()).config_file).unwrap();
    assert!(written.contains(&format!("client_id = \"{CLIENT_ID}\"")) && written.contains("tenant = \"contoso.onmicrosoft.com\""), "{written}");
    assert_eq!(entry.app_registration().own_client_id(), CLIENT_ID);
    let proxy = AccountProxy::builder(&s.client).path(account).build().await.unwrap();
    assert_eq!(proxy.client_id().await.unwrap(), CLIENT_ID);
    assert_eq!(proxy.tenant().await.unwrap(), "contoso.onmicrosoft.com");
}

/// What is not an app registration is refused `InvalidArgs`, with what is wrong, and starts
/// nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sign_in_refuses_what_is_not_a_registration() {
    let mut s = setup(Duration::from_secs(10)).await;
    for (client_id, tenant, said) in [
        ("abc", "", k1drived::config::INVALID_CLIENT_ID),
        (CLIENT_ID, "a/b", k1drived::config::INVALID_TENANT),
        ("", "consumers", k1drived::config::TENANT_WITHOUT_CLIENT_ID),
    ] {
        let refused = s.manager.sign_in(client_id, tenant, "read-only").await.unwrap_err();
        assert_eq!(name_and_message(&refused), (Some(INVALID_ARGS.to_owned()), Some(said)), "{client_id:?} {tenant:?}: {refused:?}");
    }
    let refused = s.manager.sign_in("", "", "two-way").await.unwrap_err();
    assert_eq!(name_and_message(&refused), (Some(INVALID_ARGS.to_owned()), Some("\"two-way\" is not a mode: read-only or read-write")), "a mode that is none: {refused:?}");
    s.no_more_finished().await;
    s.there_are(0).await;
}

/// Two-way sync chosen: the sign-in asks for `Files.ReadWrite`, with Microsoft's account
/// picker, and the account is made read-write in `config.toml` and runs so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_chosen_read_write_makes_a_read_write_account() {
    let mut s = setup(Duration::from_secs(10)).await;
    let (sign_in, url) = s.manager.sign_in("", "", "read-write").await.unwrap();
    assert!(url.contains("prompt=select_account"), "a new account is any account: {url}");
    assert_eq!(scope_of(&url), "Files.ReadWrite User.Read offline_access");
    assert_eq!(simulate_browser(&url, "code=good-code").await.status(), 200);
    let (ended, outcome, _, path) = s.next_finished().await;
    assert_eq!((ended, outcome.as_str()), (sign_in, SIGNED_IN));
    assert!(s.config_text().contains("mode = \"read-write\""), "{}", s.config_text());
    let account = s.account(&path).await;
    assert_eq!(account.mode().await.unwrap(), "read-write");
    assert_eq!(account.last_error().await.unwrap(), "");
}

/// Two-way sync chosen, and Microsoft grants no `Files.ReadWrite`: the account is made with
/// the mode chosen, runs read-only, and `LastError` says why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_chosen_read_write_that_grants_no_writes_runs_read_only() {
    let mut s = setup(Duration::from_secs(10)).await;
    Mock::given(method("POST"))
        .and(path(TOKEN_PATH))
        .and(body_string_contains("code=read-code"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "token_type": "Bearer", "access_token": "AT1", "expires_in": 3600, "refresh_token": "RT1",
            "scope": "Files.Read User.Read offline_access"
        })))
        .mount(&s.server)
        .await;
    let (_, url) = s.manager.sign_in("", "", "read-write").await.unwrap();
    assert_eq!(simulate_browser(&url, "code=read-code").await.status(), 200);
    let (_, outcome, _, path) = s.next_finished().await;
    assert_eq!(outcome, SIGNED_IN);
    assert!(s.config_text().contains("mode = \"read-write\""), "{}", s.config_text());
    let account = s.account(&path).await;
    assert_eq!(account.mode().await.unwrap(), "read-only");
    let error = account.last_error().await.unwrap();
    assert!(error.contains("does not allow K1Drive to change files in OneDrive"), "{error}");
}

/// A `SignInWithDeviceCode` that succeeds: the code, its address and its expiry are answered,
/// the polls go on while nobody has signed in, and the account is made as `SignIn` makes it,
/// with the scope of the mode chosen.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_with_a_device_code_makes_the_account_once_the_person_signed_in() {
    let mut s = setup(Duration::from_secs(10)).await;
    mock_device_code(&s.server, 900).await;
    mock_device_code_poll(&s.server, Some("authorization_pending"), 3).await;
    mock_device_code_poll(&s.server, None, 1).await;
    let (sign_in, code, address, expires_in) = s.manager.sign_in_with_device_code("", "", "read-write").await.unwrap();
    assert_eq!((code.as_str(), address.as_str(), expires_in), (USER_CODE, "https://microsoft.com/devicelogin", 900));
    let (ended, outcome, message, path) = s.next_finished().await;
    assert_eq!((ended, outcome.as_str(), message.as_str()), (sign_in, SIGNED_IN, "test@outlook.com"));
    let asked = s.server.received_requests().await.unwrap();
    let asked = asked.iter().find(|request| request.url.path() == DEVICE_CODE_PATH).expect("a code was asked for");
    assert!(String::from_utf8_lossy(&asked.body).contains("scope=Files.ReadWrite+User.Read+offline_access"), "the scope of the mode chosen");
    let account = s.account(&path).await;
    assert_eq!(account.state().await.unwrap(), "signed-in");
    assert!(s.config_text().contains("mode = \"read-write\""), "{}", s.config_text());
    assert_eq!(s.secret_store.current(&SecretId::AccountToken(id_of(&path))).as_deref(), Some("RT1"));
    s.there_are(1).await;
    s.no_more_finished().await;
}

/// The person declines, Microsoft says the code expired or does not know it: `failed`, with
/// why, and nothing made.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_with_a_device_code_ends_as_microsoft_says() {
    let mut s = setup(Duration::from_secs(10)).await;
    mock_device_code(&s.server, 900).await;
    for (answer, why) in [
        ("authorization_declined", "The sign-in was declined."),
        ("expired_token", "The code expired before the sign-in was finished."),
        ("bad_verification_code", "Microsoft reported an error: bad_verification_code: said"),
    ] {
        mock_device_code_poll(&s.server, Some("authorization_pending"), 1).await;
        mock_device_code_poll(&s.server, Some(answer), 1).await;
        let (sign_in, ..) = s.manager.sign_in_with_device_code("", "", "read-only").await.unwrap();
        assert_eq!(s.next_finished().await, (sign_in, FAILED.to_owned(), why.to_owned(), "/".to_owned()));
        s.there_are(0).await;
    }
    s.no_more_finished().await;
}

/// A code nobody signs in with ends the sign-in once it expires, whatever the polls are
/// answered: `failed`, and nothing made.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_device_code_nobody_signs_in_with_ends_when_it_expires() {
    let mut s = setup(Duration::from_secs(10)).await;
    mock_device_code(&s.server, 1).await;
    mock_device_code_poll(&s.server, Some("authorization_pending"), u64::MAX).await;
    let (sign_in, ..) = s.manager.sign_in_with_device_code("", "", "read-only").await.unwrap();
    let expired = "The code expired before the sign-in was finished.".to_owned();
    assert_eq!(s.next_finished().await, (sign_in, FAILED.to_owned(), expired, "/".to_owned()));
    s.there_are(0).await;
}

/// A sign-in with a device code is cancelled as any other, and is one at a time with them:
/// `CancelSignIn` ends it, and a `SignIn` ends one under way, and the other way round.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_with_a_device_code_is_cancelled_and_is_one_at_a_time() {
    let mut s = setup(Duration::from_secs(10)).await;
    mock_device_code(&s.server, 900).await;
    mock_device_code_poll(&s.server, Some("authorization_pending"), u64::MAX).await;
    let cancelled = |number: u32| (number, CANCELLED.to_owned(), String::new(), "/".to_owned());

    let (sign_in, ..) = s.manager.sign_in_with_device_code("", "", "read-only").await.unwrap();
    assert!(s.manager.cancel_sign_in(sign_in).await.unwrap());
    assert_eq!(s.next_finished().await, cancelled(sign_in));

    let (with_code, ..) = s.manager.sign_in_with_device_code("", "", "read-only").await.unwrap();
    let (in_browser, _url) = s.manager.sign_in("", "", "read-only").await.unwrap();
    assert_eq!(s.next_finished().await, cancelled(with_code));
    let (with_code, ..) = s.manager.sign_in_with_device_code("", "", "read-only").await.unwrap();
    assert_eq!(s.next_finished().await, cancelled(in_browser));
    assert!(s.manager.cancel_sign_in(with_code).await.unwrap());
    assert_eq!(s.next_finished().await, cancelled(with_code));
    s.there_are(0).await;
    s.no_more_finished().await;
}

/// A registration that does not allow public client flows gives no code: refused `Failed`,
/// with Microsoft's words, and the sign-in under way goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_device_code_microsoft_does_not_give_is_refused() {
    let mut s = setup(Duration::from_secs(10)).await;
    Mock::given(method("POST"))
        .and(path(DEVICE_CODE_PATH))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "error": "invalid_client", "error_description": "AADSTS70002: The client application must be marked as 'mobile.'"
        })))
        .mount(&s.server)
        .await;
    let (first, url) = s.manager.sign_in("", "", "read-only").await.unwrap();
    let refused = s.manager.sign_in_with_device_code("", "", "read-only").await.unwrap_err();
    let refused = refused.to_string();
    assert!(refused.contains("Failed") && refused.contains("Microsoft gave no sign-in code: invalid_client: AADSTS70002"), "{refused}");
    s.no_more_finished().await;
    assert_eq!(simulate_browser(&url, "code=good-code").await.status(), 200);
    let (ended, outcome, _, _) = s.next_finished().await;
    assert_eq!((ended, outcome.as_str()), (first, SIGNED_IN));
    s.no_more_finished().await;
}

/// The client ID of the tests' OAuth client of Google's.
const GOOGLE_CLIENT: &str = "1-a.apps.googleusercontent.com";

/// The secret of [`GOOGLE_CLIENT`], and the one it is changed to. The test looks for it where it
/// must not be, in an address with random base64url strings among others: it is long enough not to
/// come up there by chance, and has only characters an address keeps as they are.
const GOOGLE_CLIENT_SECRET: &str = "first-google-client-secret";
const SECOND_GOOGLE_CLIENT_SECRET: &str = "second-google-client-secret";

/// Google played by the same wiremock: `code` exchanged with the client secret `secret`
/// gives the refresh token `refresh_token` of `ann@gmail.com`, whose My Drive is `0AGroot`.
async fn mock_google(server: &MockServer, code: &str, secret: &str, refresh_token: &str) {
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains("grant_type=authorization_code"))
        .and(body_string_contains(format!("code={code}&")))
        .and(body_string_contains(format!("client_secret={secret}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "token_type": "Bearer", "access_token": "GAT", "expires_in": 3600, "refresh_token": refresh_token,
            "scope": "https://www.googleapis.com/auth/drive.readonly"
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/drive/v3/files/root"))
        .and(header("authorization", "Bearer GAT"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "0AGroot" })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/drive/v3/about"))
        .and(header("authorization", "Bearer GAT"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "user": { "displayName": "Ann", "emailAddress": "ann@gmail.com" },
            "storageQuota": { "limit": "16106127360", "usage": "1" }
        })))
        .mount(server)
        .await;
}

/// The name and the message of the answer `error` is.
fn name_and_message(error: &zbus::Error) -> (Option<String>, Option<&str>) {
    (k1drive_dbus::error_name(error).map(|name| name.to_string()), k1drive_dbus::error_message(error))
}

/// Whether `error` is the bus's `name`, saying `words`.
fn refused_as(error: &zbus::Error, name: &str, words: &str) -> bool {
    let (error_name, message) = name_and_message(error);
    error_name.as_deref() == Some(name) && message.is_some_and(|message| message.contains(words))
}

const INVALID_ARGS: &str = "org.freedesktop.DBus.Error.InvalidArgs";

/// `SignInToService` adds a Google Drive account: Google's account chooser at its own address
/// with the scope of the mode, the code exchanged with the client secret, and the account made
/// of `google-drive` with its client ID in `config.toml` and the secret in the secret store
/// beside its token, in no file and no URL. Its app registration changes with a secret, and
/// Microsoft's ways are refused for it. Removing it deletes both secrets.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_google_drive_account_is_added_with_its_own_client_and_secret() {
    let mut s = setup(Duration::from_secs(10)).await;
    mock_google(&s.server, "google-code", GOOGLE_CLIENT_SECRET, "GRT1").await;
    for (service, client_id, secret, words) in [
        ("dropbox", GOOGLE_CLIENT, GOOGLE_CLIENT_SECRET, "no cloud service"),
        ("onedrive", GOOGLE_CLIENT, GOOGLE_CLIENT_SECRET, "Accounts.SignIn"),
        ("google-drive", CLIENT_ID, GOOGLE_CLIENT_SECRET, "invalid client ID"),
        ("google-drive", GOOGLE_CLIENT, " ", "client secret is empty"),
    ] {
        let refused = s.manager.sign_in_to_service(service, client_id, secret, "read-only").await.unwrap_err();
        assert!(refused_as(&refused, INVALID_ARGS, words), "{service} {client_id} {secret:?}: {refused:?}");
    }
    s.no_more_finished().await;

    let (sign_in, url) = s.manager.sign_in_to_service("google-drive", GOOGLE_CLIENT, GOOGLE_CLIENT_SECRET, "read-only").await.unwrap();
    assert!(url.starts_with(&format!("{}/authorize?", s.server.uri())), "Google's address: {url}");
    assert!(url.contains("prompt=select_account") && url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A"), "{url}");
    assert!(!url.contains(GOOGLE_CLIENT_SECRET), "the secret is in no URL: {url}");
    assert_eq!(scope_of(&url), "https://www.googleapis.com/auth/drive.readonly");
    assert_eq!(simulate_browser(&url, "code=google-code").await.status(), 200);
    let (ended, outcome, message, path) = s.next_finished().await;
    assert_eq!((ended, outcome.as_str(), message.as_str()), (sign_in, SIGNED_IN, "ann@gmail.com"));
    let account = s.account(&path).await;
    assert_eq!(account.service().await.unwrap(), "google-drive");
    assert_eq!(account.client_id().await.unwrap(), GOOGLE_CLIENT);
    assert_eq!(account.tenant().await.unwrap(), "");
    let config = s.config_text();
    assert!(config.contains("service = \"google-drive\"") && config.contains(&format!("client_id = \"{GOOGLE_CLIENT}\"")), "{config}");
    assert!(!config.contains(GOOGLE_CLIENT_SECRET) && !config.contains("tenant"), "{config}");
    let id = id_of(&path);
    let secrets = |s: &Setup| {
        let (token, secret) = (SecretId::AccountToken(id.clone()), SecretId::AccountClientSecret(id.clone()));
        (s.secret_store.current(&token), s.secret_store.current(&secret))
    };
    assert_eq!(secrets(&s), (Some("GRT1".into()), Some(GOOGLE_CLIENT_SECRET.into())));

    // Microsoft's ways are refused, saying what to call.
    let refused = account.set_app_registration(CLIENT_ID, "").await.unwrap_err();
    assert!(refused_as(&refused, INVALID_ARGS, "SetAppRegistrationWithSecret"), "{refused:?}");
    let refused = account.set_mode_with_device_code("read-write", false).await.unwrap_err();
    assert!(refused_as(&refused, "io.github.kartas39.K1Drive.Error.Failed", "no sign-in with a device code"), "{refused:?}");

    // The same client with another secret signs in again, and the secret is the new one. The
    // change's caller sees it by AppRegistrationChanges alone: ClientId stays.
    let changes_before = account.app_registration_changes().await.unwrap();
    mock_google(&s.server, "google-code-2", SECOND_GOOGLE_CLIENT_SECRET, "GRT2").await;
    let url = account.set_app_registration_with_secret(GOOGLE_CLIENT, SECOND_GOOGLE_CLIENT_SECRET).await.unwrap();
    assert!(!url.is_empty(), "the client it has, signed in with again");
    assert_eq!(simulate_browser(&url, "code=google-code-2").await.status(), 200);
    eventually("the new secret", || async { secrets(&s) == (Some("GRT2".into()), Some(SECOND_GOOGLE_CLIENT_SECRET.into())) }).await;
    eventually("the change counted", || async { account.app_registration_changes().await.unwrap() == changes_before + 1 }).await;
    assert_eq!(account.client_id().await.unwrap(), GOOGLE_CLIENT);

    s.manager.remove(&OwnedObjectPath::try_from(path).unwrap().as_ref()).await.unwrap();
    s.there_are(0).await;
    assert_eq!(secrets(&s), (None, None), "both secrets go with the account");
    s.no_more_finished().await;
}

/// A Nextcloud server where `ann` approves a sign-in at the second asking, with `password`.
async fn mock_nextcloud(server: &MockServer, password: &str) {
    let uri = server.uri();
    Mock::given(method("POST"))
        .and(path("/index.php/login/v2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "poll": { "token": "ask-token", "endpoint": format!("{uri}/login/v2/poll") },
            "login": format!("{uri}/login/v2/flow/page")
        })))
        .mount(server)
        .await;
    let ask = || Mock::given(method("POST")).and(path("/login/v2/poll")).and(body_string_contains("token=ask-token"));
    ask().respond_with(ResponseTemplate::new(404)).up_to_n_times(1).with_priority(1).mount(server).await;
    ask().respond_with(ResponseTemplate::new(200).set_body_json(json!({ "server": uri, "loginName": "ann", "appPassword": password })))
        .up_to_n_times(1)
        .with_priority(2)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/ocs/v2.php/cloud/user"))
        .and(wiremock::matchers::basic_auth("ann", password))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "ocs": { "data": {
            "id": "ann", "displayname": "Ann", "email": null, "quota": { "used": 1, "quota": -3 }
        } } })))
        .mount(server)
        .await;
}

/// `SignInToServer` adds a Nextcloud account: the server's own page to open, and once it is
/// approved there an account of `nextcloud` with the server's address in `config.toml` and the
/// password in the secret store alone. Its mode is switched with no sign-in. A password the
/// server refuses is deleted and signs the account out, and signing in again, at the same server,
/// is the same account.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_nextcloud_account_is_added_at_its_own_server() {
    let mut s = setup(Duration::from_secs(20)).await;
    let nextcloud = MockServer::start().await;
    let address = nextcloud.uri();
    for (service, address, words) in [
        ("google-drive", address.as_str(), "no cloud service with servers"),
        ("nextcloud", "http://cloud.example.org", "https://"),
        ("nextcloud", "", "not the address of a server"),
    ] {
        let refused = s.manager.sign_in_to_server(service, address, "read-only").await.unwrap_err();
        assert!(refused_as(&refused, INVALID_ARGS, words), "{service} {address:?}: {refused:?}");
    }
    let refused = s.manager.sign_in_to_server("nextcloud", &address, "read-only").await.unwrap_err();
    assert!(refused_as(&refused, "org.freedesktop.DBus.Error.Failed", "no Nextcloud at this address"), "{refused:?}");
    s.no_more_finished().await;
    s.there_are(0).await;

    mock_nextcloud(&nextcloud, "app-password-1").await;
    let (sign_in, url) = s.manager.sign_in_to_server("nextcloud", &address, "read-only").await.unwrap();
    assert_eq!(url, format!("{address}/login/v2/flow/page"));
    s.there_are(0).await;
    let (ended, outcome, message, path) = s.next_finished().await;
    let host = address.trim_start_matches("http://");
    assert_eq!((ended, outcome.as_str(), message), (sign_in, SIGNED_IN, format!("ann@{host}")));
    s.there_are(1).await;
    let config = s.config_text();
    assert!(config.contains("service = \"nextcloud\"") && config.contains(&format!("server = \"{address}/\"")), "{config}");
    assert!(!config.contains("app-password") && !config.contains("client_id"), "{config}");
    let slot = SecretId::AccountToken(id_of(&path));
    assert_eq!(s.secret_store.current(&slot), Some(format!("server={address}/\nann:app-password-1")));

    // Both ways of the mode, with nothing to open.
    let account = s.account(&path).await;
    assert_eq!((account.service().await.unwrap(), account.mode().await.unwrap()), ("nextcloud".into(), "read-only".into()));
    for mode in ["read-write", "read-only", "read-write"] {
        assert_eq!(account.set_mode(mode, false).await.unwrap(), "", "{mode}");
        assert_eq!((account.mode().await.unwrap(), account.last_error().await.unwrap()), (mode.to_owned(), String::new()));
        assert!(s.config_text().contains(&format!("mode = \"{mode}\"")));
    }
    let refused = account.set_app_registration(CLIENT_ID, "").await.unwrap_err();
    assert!(refused_as(&refused, INVALID_ARGS, "no app registration"), "{refused:?}");

    // The password is revoked at the server: it is sent once more, and never again.
    nextcloud.reset().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(401)).mount(&nextcloud).await;
    let _ = account.refresh_info().await;
    eventually("signed out", || async { account.state().await.unwrap() == "signed-out" }).await;
    assert_eq!(account.last_error().await.unwrap(), "Session expired. Sign in again.");
    assert_eq!(s.secret_store.current(&slot), None);

    nextcloud.reset().await;
    mock_nextcloud(&nextcloud, "app-password-2").await;
    assert_eq!(account.begin_sign_in().await.unwrap(), format!("{address}/login/v2/flow/page"));
    eventually("signed in again", || async { account.state().await.unwrap() == "signed-in" }).await;
    assert_eq!(s.secret_store.current(&slot), Some(format!("server={address}/\nann:app-password-2")));
    assert_eq!(account.mode().await.unwrap(), "read-write", "as config.toml keeps it");
    s.there_are(1).await;
}

/// The same user at the same server is one account, and a sign-in that is cancelled makes none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_nextcloud_user_is_added_once() {
    let mut s = setup(Duration::from_secs(20)).await;
    let nextcloud = MockServer::start().await;
    mock_nextcloud(&nextcloud, "p1").await;
    let (cancelled, _) = s.manager.sign_in_to_server("nextcloud", &nextcloud.uri(), "read-write").await.unwrap();
    assert!(s.manager.cancel_sign_in(cancelled).await.unwrap());
    assert_eq!(s.next_finished().await.1, CANCELLED);
    s.there_are(0).await;

    s.manager.sign_in_to_server("nextcloud", &nextcloud.uri(), "read-write").await.unwrap();
    let (_, outcome, _, first) = s.next_finished().await;
    assert_eq!(outcome, SIGNED_IN);
    assert_eq!(s.account(&first).await.mode().await.unwrap(), "read-write");
    nextcloud.reset().await;
    mock_nextcloud(&nextcloud, "p2").await;
    s.manager.sign_in_to_server("nextcloud", &nextcloud.uri(), "read-only").await.unwrap();
    let (_, outcome, _, other) = s.next_finished().await;
    assert_eq!((outcome.as_str(), other), (ALREADY_ADDED, first));
    s.there_are(1).await;
}
