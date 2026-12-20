use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

#[derive(Debug, PartialEq, Deserialize)]
struct Page {
    value: Vec<Entry>,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Entry {
    size: u64,
    #[serde(default)]
    kind: Option<Kind>,
}

#[derive(Debug, PartialEq, Deserialize)]
enum Kind {
    File,
}

/// `body` read as a [`Page`].
async fn read(body: &str) -> Result<Page, String> {
    let server = MockServer::start().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_raw(body, "application/json")).mount(&server).await;
    let response = reqwest::Client::new().get(server.uri()).send().await.unwrap();
    read_json(response).await.map_err(|error| error.to_string())
}

#[tokio::test]
async fn a_value_that_does_not_fit_is_told_with_its_field_and_place() {
    assert_eq!(read(r#"{"value": [{"size": 1}]}"#).await, Ok(Page { value: vec![Entry { size: 1, kind: None }] }));
    assert_eq!(
        read(r#"{"value": [{"size": 1}, {"size": -13572}]}"#).await.unwrap_err(),
        "value[1].size: invalid value: integer `-13572`, expected u64 at line 1 column 39"
    );
    for (size, told) in [("null", "invalid type: null"), ("true", "invalid type: boolean `true`"), ("1.5", "invalid type: floating point `1.5`"), ("[1]", "invalid type: sequence"), (r#"{"a": 1}"#, "invalid type: map")] {
        let error = read(&format!(r#"{{"value": [{{"size": {size}}}]}}"#)).await.unwrap_err();
        assert!(error.starts_with(&format!("value[0].size: {told}, expected u64 at line 1 column ")), "{error}");
    }
    assert!(read(r#""secret""#).await.unwrap_err().starts_with("invalid type: string of 6 characters, expected struct Page at line 1 column "));
    assert_eq!(read(r#"{"value": [{}]}"#).await.unwrap_err(), "value[0]: missing field `size` at line 1 column 13");
}

/// A string may be a link with a token in it, and may hold the very words the rest is told by.
#[tokio::test]
async fn a_string_that_does_not_fit_is_told_by_its_length_alone() {
    let of_length = |length: usize| format!("value[0].size: invalid type: string of {length} characters, expected u64 at line 1 column ");
    for string in ["many", "", "https://example.com/a?tempauth=secret", "secret\", expected secret at line 1 column 2", "secret\\", "\u{200b}secret\n\u{1f600}é"] {
        let body = serde_json::json!({ "value": [{ "size": string }] }).to_string();
        let error = read(&body).await.unwrap_err();
        assert!(error.starts_with(&of_length(string.chars().count())), "{string:?}: {error}");
        assert!(!error.contains("secret"), "{error}");
    }
    let error = read(r#"{"value": [{"size": 1, "kind": "secret, expected secret"}]}"#).await.unwrap_err();
    assert!(error.starts_with("value[0].kind: a value that does not fit at line 1 column "), "{error}");
}

/// Without the path of the field: its names are the text's own, and one may be a link with a token.
#[tokio::test]
async fn what_is_no_json_is_told_with_its_place_alone() {
    assert_eq!(read("<html>Sign in to this network</html>").await.unwrap_err(), "expected value at line 1 column 1");
    assert_eq!(read(r#"{"value": []} x"#).await.unwrap_err(), "trailing characters at line 1 column 15");
    assert_eq!(read(r#"{"https://host/?token=secret": [x]}"#).await.unwrap_err(), "expected value at line 1 column 33");
    assert_eq!(read(r#"{"value": [{"https://host/?token=secret": "#).await.unwrap_err(), "EOF while parsing a value at line 1 column 42");
}

#[tokio::test]
async fn a_body_cut_short_is_told_with_its_cause_and_without_the_address() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut connection, _) = listener.accept().await.unwrap();
        let _ = connection.read(&mut [0; 4096]).await.unwrap();
        connection.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 500\r\n\r\n{\"value\": [").await.unwrap();
    });
    let response = reqwest::Client::new().get(format!("http://{address}/feed?token=secret")).send().await.unwrap();
    let told = read_json::<Page>(response).await.unwrap_err().to_string();
    server.await.unwrap();
    let cause = told.strip_prefix("error decoding response body: ").unwrap_or_else(|| panic!("no cause: {told}"));
    assert!(cause.contains("end of file before message length reached"), "{told}");
    assert!(!told.contains("secret") && !told.contains(&address.to_string()), "{told}");
}
