//! `--device-code` against the daemon over a private bus, Microsoft played by wiremock: every
//! sign-in of `k1drivectl` — `account add`, `login`, `account mode read-write` and `account
//! app-registration` — prints the code and the address to enter it at, waits, and ends as the
//! sign-in does: signed in, the code expired, the sign-in declined, Ctrl+C, or no code given.

mod common;

use std::io::Read;
use std::time::Duration;

use common::{err_text, out_text, run};
use k1drive_dbus::testing::TestBus;
use serde_json::json;
use wiremock::matchers::{body_string_contains, method, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ADDRESS: &str = "https://microsoft.com/devicelogin";

/// Microsoft gives the code `FQK3ZJ9PL`, at any tenant, polled with no wait between polls and
/// working for 15 minutes.
async fn mock_device_code(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path_regex(r"^/[^/]+/oauth2/v2\.0/devicecode$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "device_code": "DC", "user_code": "FQK3ZJ9PL", "verification_uri": ADDRESS, "expires_in": 900, "interval": 0
        })))
        .mount(server)
        .await;
}

/// The next `times` polls are answered `answer`: an error of RFC 8628 §3.5, or `None` for
/// the tokens of `AT1`, whose account is `ann@outlook.com` on drive `D1`.
async fn mock_poll(server: &MockServer, answer: Option<&str>, times: u64) {
    let response = match answer {
        Some(error) => ResponseTemplate::new(400).set_body_json(json!({"error": error})).set_delay(Duration::from_millis(20)),
        None => ResponseTemplate::new(200)
            .set_body_json(json!({"token_type": "Bearer", "access_token": "AT1", "expires_in": 3600, "refresh_token": "R-AT1"})),
    };
    Mock::given(method("POST"))
        .and(path_regex(r"^/[^/]+/oauth2/v2\.0/token$"))
        .and(body_string_contains("device_code=DC"))
        .respond_with(response)
        .up_to_n_times(times)
        .mount(server)
        .await;
}

/// Runs `args` in a blocking task, and returns its output.
async fn run_blocking(bus: &TestBus, args: &[&str]) -> std::process::Output {
    let (address, args) = (bus.address().to_owned(), args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
    tokio::task::spawn_blocking(move || run(&address, &args.iter().map(String::as_str).collect::<Vec<_>>())).await.unwrap()
}

/// Each command takes `--device-code`: it prints what the sign-in is for, the code, and the
/// address on a line of its own, and says what came of it once the person signed in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_sign_in_takes_a_device_code() {
    let bus = TestBus::start();
    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    common::mock_identity(&server, "unused", "AT1", "ann@outlook.com", "D1").await;
    mock_device_code(&server).await;
    mock_poll(&server, Some("authorization_pending"), 2).await;
    mock_poll(&server, None, u64::MAX).await;
    let daemon = common::start_daemon_signing_in(&bus, dir.path(), &server).await;
    let told = |to: &str| {
        format!("{to}, open this address on any device, enter the code FQK3ZJ9PL, and sign in. The code works for 15 minutes:\n\n  {ADDRESS}\n\n")
    };

    let out = run_blocking(&bus, &["account", "add", "--mode", "read-only", "--device-code"]).await;
    assert!(out.status.success(), "{out:?}");
    let said = out_text(&out);
    assert!(said.starts_with(&told("To add the account")), "{said}");
    assert!(said.ends_with("Signed in. The account is called ann@outlook.com (`k1drivectl account rename 'ann@outlook.com' <label>` renames it).\n"), "{said}");
    assert_eq!(daemon.manager.accounts().len(), 1);

    assert!(run_blocking(&bus, &["logout"]).await.status.success());
    let out = run_blocking(&bus, &["login", "--device-code"]).await;
    assert!(out.status.success(), "{out:?}");
    let said = out_text(&out);
    assert!(said.starts_with(&told("To sign ann@outlook.com in")) && said.contains("Signed in to ann@outlook.com"), "{said}");

    let out = run_blocking(&bus, &["account", "mode", "read-write", "--device-code"]).await;
    assert!(out.status.success(), "{out:?}");
    let said = out_text(&out);
    assert!(said.starts_with(&told("To allow K1Drive to change the files of ann@outlook.com in OneDrive")), "{said}");
    assert!(said.ends_with("Read-write: the folder's files can be changed.\n"), "{said}");

    let client_id = "0f8fad5b-d9cb-469f-a165-70867728950e";
    let out = run_blocking(&bus, &["account", "app-registration", "--client-id", client_id, "--device-code"]).await;
    assert!(out.status.success(), "{out:?}");
    let said = out_text(&out);
    assert!(said.starts_with(&told("To sign ann@outlook.com in with the new app registration")), "{said}");
    assert!(said.ends_with("Signed in with the new app registration.\n"), "{said}");

    // Without a change, `--device-code` is refused before anything starts.
    let out = run_blocking(&bus, &["account", "app-registration", "--device-code"]).await;
    assert_eq!(out.status.code(), Some(2), "{out:?}");
}

/// A code that expires, or a sign-in the person declines: the command fails with why, and
/// nothing is added. Microsoft giving no code: refused before anything starts, in its words.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_with_a_device_code_that_ends_without_tokens_adds_nothing() {
    let bus = TestBus::start();
    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    mock_device_code(&server).await;
    let daemon = common::start_daemon_signing_in(&bus, dir.path(), &server).await;
    for (answer, why) in [
        ("expired_token", "Error: the account was not added: The code expired before the sign-in was finished."),
        ("authorization_declined", "Error: the account was not added: The sign-in was declined."),
    ] {
        mock_poll(&server, Some(answer), 1).await;
        let out = run_blocking(&bus, &["account", "add", "--mode", "read-only", "--device-code"]).await;
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out_text(&out).contains("enter the code FQK3ZJ9PL"), "{out:?}");
        assert_eq!(err_text(&out).trim(), why, "{out:?}");
        assert!(daemon.manager.accounts().is_empty());
    }

    let bus = TestBus::start();
    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path_regex(r"^/[^/]+/oauth2/v2\.0/devicecode$"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "error": "invalid_client", "error_description": "AADSTS70002: The client application must be marked as 'mobile.'"
        })))
        .mount(&server)
        .await;
    let daemon = common::start_daemon_signing_in(&bus, dir.path(), &server).await;
    let out = run_blocking(&bus, &["account", "add", "--mode", "read-only", "--device-code"]).await;
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out_text(&out).is_empty(), "no code is printed: {out:?}");
    let told = err_text(&out);
    assert!(told.contains("no account was added: Microsoft gave no sign-in code: invalid_client: AADSTS70002"), "{told}");
    assert!(daemon.manager.accounts().is_empty());
}

/// Ctrl+C while the command waits cancels the sign-in: it says so, and nothing is added.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ctrl_c_cancels_a_sign_in_with_a_device_code() {
    let bus = TestBus::start();
    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    mock_device_code(&server).await;
    mock_poll(&server, Some("authorization_pending"), u64::MAX).await;
    let daemon = common::start_daemon_signing_in(&bus, dir.path(), &server).await;

    let address = bus.address().to_owned();
    let out = tokio::task::spawn_blocking(move || {
        let common::SigningIn { mut child, mut stdout, mut printed, address } =
            common::start_signing_in(&address, &["account", "add", "--mode", "read-only", "--device-code"]);
        assert_eq!(address.as_deref(), Some(ADDRESS), "{printed}");
        // The command listens for Ctrl+C once it has printed the address.
        std::thread::sleep(Duration::from_millis(500));
        let pid = child.0.as_ref().unwrap().id().to_string();
        assert!(std::process::Command::new("kill").args(["-INT", &pid]).status().unwrap().success());
        stdout.read_to_string(&mut printed).unwrap();
        let mut out = child.0.take().unwrap().wait_with_output().unwrap();
        out.stdout = printed.into_bytes();
        out
    })
    .await
    .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(err_text(&out).trim(), "Error: cancelled", "{out:?}");
    assert!(daemon.manager.accounts().is_empty());
}
