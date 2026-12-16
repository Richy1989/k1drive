//! Google's guards, each shown to refuse (`docs/design/google-drive.md` §9.4): against wiremock
//! standing in for the Drive API, and on the guard itself. Nothing here reaches Google.

use clap::Parser;
use konedrived::config::{Config, DriveId};
use reqwest::header::{self, HeaderMap, HeaderValue};
use reqwest::Method;
use serde_json::{json, Value};
use url::Url;
use wiremock::matchers::{body_partial_json, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::guard::{redact_thumbnail, GoogleGuard, FOLDER};
use super::sign_in::{read_registration, AppRegistration};
use super::{run, Options};
use crate::args::Args;
use crate::guard::{Caps, MIB, TOP};
use crate::harness::Ended;
use crate::proxy::{Forward, Gate, Request, Target};

const DRIVE: &str = "ROOT";

fn options(server: &MockServer, allowed: &[&str]) -> Options {
    Options {
        upstream: Url::parse(&format!("{}/", server.uri())).unwrap(),
        token: "RW".into(),
        test_drive: DriveId::new(DRIVE).unwrap(),
        config: Config { write_test_drive_ids: allowed.iter().filter_map(|id| DriveId::new(*id)).collect(), ..Config::default() },
        caps: Caps::default(),
        run_id: "run-1".into(),
        large: false,
        sign_in: None,
    }
}

fn ok(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

/// A test account: My Drive `ROOT`, 1 MiB in use, two items.
async fn mount_preflight(server: &MockServer, root: &str, usage: u64) {
    Mock::given(method("GET")).and(path("/drive/v3/files/root")).respond_with(ok(json!({ "id": root }))).mount(server).await;
    Mock::given(method("GET")).and(path("/drive/v3/about")).respond_with(ok(json!({ "storageQuota": { "usage": usage.to_string() } }))).mount(server).await;
    Mock::given(method("GET")).and(path("/drive/v3/files")).and(query_param("q", "trashed = false")).respond_with(ok(json!({ "files": [{ "id": "a" }, { "id": "b" }] }))).mount(server).await;
    Mock::given(method("GET")).and(path("/drive/v3/changes/startPageToken")).respond_with(ok(json!({ "startPageToken": "7" }))).mount(server).await;
}

fn writes(requests: &[wiremock::Request]) -> Vec<String> {
    requests.iter().filter(|r| r.method.as_str() != "GET").map(|r| format!("{} {}", r.method, r.url.path())).collect()
}

async fn refused(options: Options) -> String {
    match run(options).await {
        Ended::Refused(why) => why,
        Ended::Ran(report) => panic!("the run went ahead: {report:?}"),
    }
}

#[tokio::test]
async fn a_google_run_is_refused_unless_the_drive_is_allowed_and_looks_like_a_test_account() {
    let server = MockServer::start().await;
    mount_preflight(&server, DRIVE, MIB).await;
    assert!(refused(options(&server, &[])).await.contains("write_test_drive_ids"));
    assert_eq!(server.received_requests().await.unwrap().len(), 1, "refused after the root's read alone");

    let server = MockServer::start().await;
    mount_preflight(&server, "ANOTHER", MIB).await;
    assert!(refused(options(&server, &[DRIVE])).await.contains("ANOTHER"), "the drive the token reaches is named");

    let server = MockServer::start().await;
    mount_preflight(&server, DRIVE, 2 << 30).await;
    assert!(refused(options(&server, &[DRIVE])).await.contains("MiB in use"));
    assert!(writes(&server.received_requests().await.unwrap()).is_empty());
}

#[tokio::test]
async fn the_run_folder_is_made_in_its_top_folder_and_deleted_for_good() {
    let server = MockServer::start().await;
    mount_preflight(&server, DRIVE, MIB).await;
    Mock::given(method("POST")).and(path("/drive/v3/files")).and(body_partial_json(json!({ "name": TOP, "parents": [DRIVE] })))
        .respond_with(ok(json!({ "id": "TOP", "name": TOP, "mimeType": FOLDER, "parents": [DRIVE] })))
        .mount(&server).await;
    Mock::given(method("POST")).and(path("/drive/v3/files")).and(body_partial_json(json!({ "name": "run-1", "parents": ["TOP"] })))
        .respond_with(ok(json!({ "id": "RUN", "name": "run-1", "mimeType": FOLDER, "parents": ["TOP"] })))
        .mount(&server).await;
    let top_query = format!("name = '{TOP}' and '{DRIVE}' in parents and mimeType = '{FOLDER}' and trashed = false");
    Mock::given(method("GET")).and(path("/drive/v3/files")).and(query_param("q", top_query.as_str())).respond_with(ok(json!({ "files": [] }))).mount(&server).await;
    Mock::given(method("DELETE")).and(path("/drive/v3/files/RUN")).respond_with(ResponseTemplate::new(204)).mount(&server).await;
    let Ended::Ran(report) = run(options(&server, &[DRIVE])).await else { panic!("refused") };
    assert_eq!(report.refused, None, "every request the checks sent was inside");
    assert_eq!(report.checks.last().map(|(_, outcome)| outcome.word()), Some("PASS"), "{:?}", report.checks.last());
    let writes = writes(&server.received_requests().await.unwrap());
    assert_eq!(writes.first().map(String::as_str), Some("POST /drive/v3/files"));
    assert_eq!(writes.last().map(String::as_str), Some("DELETE /drive/v3/files/RUN"));
    assert!(writes.iter().filter(|write| write.starts_with("DELETE")).count() == 1, "{writes:?}");
}

/// A guard armed, with the run folder `RUN` in `TOP` and the item `IN` inside it.
fn armed() -> GoogleGuard {
    let guard = GoogleGuard::new(Caps::default(), "run-1".into());
    guard.learn(&Method::GET, Some("drive/v3/files/root"), 200, &json!({ "id": "ROOT" }));
    guard.learn(&Method::GET, Some("drive/v3/files"), 200, &json!({ "files": [{ "id": "TOP", "name": TOP, "mimeType": FOLDER, "parents": ["ROOT"] }, { "id": "OUT", "name": "o", "parents": ["ROOT"] }] }));
    guard.arm();
    guard.learn(&Method::POST, Some("drive/v3/files"), 200, &json!({ "id": "RUN", "name": "run-1", "mimeType": FOLDER, "parents": ["TOP"] }));
    guard.learn(&Method::POST, Some("drive/v3/files"), 200, &json!({ "id": "IN", "name": "in.txt", "parents": ["RUN"] }));
    guard.learn(&Method::GET, Some("drive/v3/files/generateIds"), 200, &json!({ "ids": ["G1"] }));
    guard
}

fn request<'a>(method: &'a Method, rel: &'a str, query: Option<&'a str>, body: &'a Value, headers: HeaderMap) -> Request<'a> {
    let body: &'a [u8] = Box::leak(serde_json::to_vec(body).unwrap().into_boxed_slice());
    Request { method, target: Target::Api { rel, query }, body, headers: Box::leak(Box::new(headers)) }
}

fn admitted(guard: &GoogleGuard, method: &Method, rel: &str, query: Option<&str>, body: Value) -> bool {
    guard.admit(&request(method, rel, query, &body, HeaderMap::new())).is_ok()
}

#[test]
fn the_google_guard_admits_only_writes_inside_the_run_folder() {
    let inside = json!({ "name": "new.txt", "parents": ["RUN"] });
    assert!(admitted(&armed(), &Method::POST, "drive/v3/files", None, inside.clone()));
    assert!(admitted(&armed(), &Method::POST, "drive/v3/files", None, json!({ "name": "d", "mimeType": FOLDER, "parents": ["IN"], "id": "G1" })));
    for (what, method, rel, query, body) in [
        ("a parent outside", Method::POST, "drive/v3/files", None, json!({ "name": "x", "parents": ["OUT"] })),
        ("two parents", Method::POST, "drive/v3/files", None, json!({ "name": "x", "parents": ["RUN", "OUT"] })),
        ("an id not generated here", Method::POST, "drive/v3/files", None, json!({ "name": "x", "parents": ["RUN"], "id": "ELSE" })),
        ("a key a create here never sends", Method::POST, "drive/v3/files", None, json!({ "name": "x", "parents": ["RUN"], "writersCanShare": true })),
        ("a change of an item outside", Method::PATCH, "drive/v3/files/OUT", None, json!({ "name": "x" })),
        ("a move out of the run folder", Method::PATCH, "drive/v3/files/IN", Some("addParents=OUT&removeParents=RUN"), json!({})),
        ("a change of the run folder", Method::PATCH, "drive/v3/files/RUN", None, json!({ "trashed": true })),
        ("a delete outside", Method::DELETE, "drive/v3/files/OUT", None, json!(null)),
        ("a copy", Method::POST, "drive/v3/files/IN/copy", None, json!({ "parents": ["RUN"] })),
        ("a permission", Method::POST, "drive/v3/files/IN/permissions", None, json!({ "role": "reader", "type": "anyone" })),
    ] {
        assert!(!admitted(&armed(), &method, rel, query, body), "{what} was admitted");
    }
    let guard = armed();
    assert!(!admitted(&guard, &Method::PATCH, "drive/v3/files/IN", Some("addParents=IN2&removeParents=RUN"), json!({})), "a parent not learnt");
    assert!(!admitted(&guard, &Method::POST, "drive/v3/files", None, inside.clone()), "nothing after a refusal");

    let guard = armed();
    guard.begin_cleanup();
    assert!(!admitted(&guard, &Method::DELETE, "drive/v3/files/IN", None, json!(null)));
    assert!(admitted(&guard, &Method::DELETE, "drive/v3/files/RUN", None, json!(null)), "the cleanup's own delete");

    let preflight = GoogleGuard::new(Caps::default(), "run-1".into());
    assert!(admitted(&preflight, &Method::GET, "drive/v3/about", None, json!(null)));
    assert!(!admitted(&preflight, &Method::POST, "drive/v3/files", None, json!({ "name": TOP, "mimeType": FOLDER, "parents": ["ROOT"] })));
}

#[test]
fn a_session_is_kept_by_the_proxy_and_its_parts_must_fit_it() {
    let guard = armed();
    let mut opening = HeaderMap::new();
    opening.insert("x-upload-content-length", HeaderValue::from_static("10"));
    let metadata = json!({ "name": "big.bin", "parents": ["RUN"] });
    assert!(guard.admit(&request(&Method::POST, "upload/drive/v3/files", Some("uploadType=resumable"), &metadata, opening.clone())).is_ok());
    let mut over = HeaderMap::new();
    over.insert("x-upload-content-length", HeaderValue::from_str(&(65 * MIB).to_string()).unwrap());
    assert!(armed().admit(&request(&Method::POST, "upload/drive/v3/files", Some("uploadType=resumable"), &metadata, over)).is_err(), "over the cap per file");
    assert!(armed().admit(&request(&Method::POST, "upload/drive/v3/files", Some("uploadType=resumable"), &metadata, HeaderMap::new())).is_err(), "no size declared");

    let server_session = "https://www.googleapis.com/upload/drive/v3/files?uploadType=resumable&upload_id=U";
    let mut answer = HeaderMap::new();
    answer.insert(header::LOCATION, HeaderValue::from_static(server_session));
    let upstream = Url::parse("https://www.googleapis.com/").unwrap();
    let links = crate::proxy::Links::for_tests("http://127.0.0.1:1", &upstream);
    guard.rewrite(&links, &request(&Method::POST, "upload/drive/v3/files", Some("uploadType=resumable"), &metadata, opening), 200, &mut answer, None);
    assert_eq!(answer.get(header::LOCATION).unwrap(), "http://127.0.0.1:1/upload/s1");

    let part = |range: &'static str, body: &'static [u8]| {
        let mut headers = HeaderMap::new();
        headers.insert(header::CONTENT_RANGE, HeaderValue::from_static(range));
        Request { method: &Method::PUT, target: Target::Upload { key: "s1" }, body, headers: Box::leak(Box::new(headers)) }
    };
    assert_eq!(guard.admit(&part("bytes 0-3/10", b"abcd")), Ok(Forward::Upload(server_session.into())));
    assert_eq!(guard.admit(&part("bytes */10", b"")), Ok(Forward::Upload(server_session.into())), "where it stands");
    assert!(guard.admit(&part("bytes 4-9/20", b"efghij")).is_err(), "another size than declared");
    assert_eq!(redact_thumbnail("https://lh3.googleusercontent.com/abc=s220"), "redacted://lh3.googleusercontent.com/…=s220");
}

#[test]
fn a_content_sent_whole_is_read_for_its_metadata() {
    let body = b"--b1\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{\"name\":\"a.txt\",\"parents\":[\"OUT\"]}\r\n--b1\r\nContent-Type: application/octet-stream\r\n\r\nabc\r\n--b1--\r\n";
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("multipart/related; boundary=b1"));
    let sent = |body: &'static [u8]| Request { method: &Method::POST, target: Target::Api { rel: "upload/drive/v3/files", query: Some("uploadType=multipart") }, body, headers: Box::leak(Box::new(headers.clone())) };
    assert!(armed().admit(&sent(body)).unwrap_err().contains("parent"), "its parent is outside");
    let inside: &'static [u8] = Box::leak(String::from_utf8_lossy(body).replace("OUT", "RUN").into_bytes().into_boxed_slice());
    assert!(armed().admit(&sent(inside)).is_ok());
}

#[test]
fn googles_flags_are_required_for_google() {
    let all = [("--google-test-drive", "R"), ("--google-client", "client.json"), ("--google-token", "refresh.token"), ("--daemon-config", "config.toml")];
    let argv = |skip: Option<&str>| {
        let mut argv = vec!["konedrive-write-test", "--service", "google-drive"];
        for (flag, value) in all.iter().filter(|(flag, _)| Some(*flag) != skip) {
            argv.extend([*flag, *value]);
        }
        argv
    };
    assert!(Args::try_parse_from(argv(None)).is_ok());
    for (flag, _) in all {
        assert!(Args::try_parse_from(argv(Some(flag))).is_err(), "runs without {flag}");
    }
}

#[test]
fn the_registration_is_read_from_the_private_file_google_downloads() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("client.json");
    std::fs::write(&file, json!({ "installed": { "client_id": "C.apps.googleusercontent.com", "client_secret": "S" } }).to_string()).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(read_registration(&file).unwrap_err().contains("0600"));
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(read_registration(&file).unwrap(), AppRegistration { client_id: "C.apps.googleusercontent.com".into(), client_secret: "S".into() });
    std::fs::write(&file, json!({ "web": { "client_id": "C", "client_secret": "S" } }).to_string()).unwrap();
    assert!(read_registration(&file).unwrap_err().contains("Desktop app"));
}
