use super::*;

fn running(text: &str) -> BuildVersion {
    BuildVersion::parse(text).unwrap()
}

fn release(tag: &str) -> LatestRelease {
    LatestRelease { tag: tag.into(), page: format!("https://github.com/kartas39/k1drive/releases/tag/{tag}") }
}

/// The line `scripts/build-package-repository.sh` writes is read; one that names no release with
/// an https page is not.
#[test]
fn the_sites_answer_is_read() {
    let answer = concat!(r#"{"tag_name": "v0.3.0", "html_url": "https://github.com/kartas39/k1drive/releases/tag/v0.3.0"}"#, "\n");
    assert_eq!(read(answer.as_bytes()), Some(release("v0.3.0")));
    assert_eq!(read(br#"{"tag_name": "v0.3.0", "html_url": "http://example.com"}"#), None);
    assert_eq!(read(br#"{"message": "Not Found"}"#), None);
    assert_eq!(read(b"not json"), None);
}

/// `latest.json` at `packaging/repository/address`, over https, whatever the file's line ends with.
#[test]
fn the_latest_release_is_asked_at_the_package_site() {
    let address = latest_release_address().unwrap();
    let site = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../packaging/repository/address")).trim();
    assert_eq!(address.scheme(), "https");
    assert_eq!(address.as_str(), format!("{site}/latest.json"));
}

#[test]
fn only_a_newer_release_is_said() {
    let said = |version: &str| Some(NewerRelease { version: version.into(), page: release(&format!("v{version}")).page });
    assert_eq!(newer(running("0.2.4"), release("v0.2.5")), said("0.2.5"));
    assert_eq!(newer(running("0.2.5"), release("v0.2.5")), None);
    assert_eq!(newer(running("0.2.6"), release("v0.2.5")), None);
    // main between releases: above the release before it, below the next.
    assert_eq!(newer(running("0.3.99"), release("v0.3.1")), None);
    assert_eq!(newer(running("0.3.99"), release("v0.4.0")), said("0.4.0"));
    assert_eq!(newer(running("0.2.4"), release("nightly")), None);
}

/// The site is asked at once, and the newer release it names is said.
#[tokio::test]
async fn a_newer_release_found_is_said() {
    use wiremock::matchers::{method, path};
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(method("GET"))
        .and(path("/latest.json"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_string(
            r#"{"tag_name": "v0.2.5", "html_url": "https://github.com/kartas39/k1drive/releases/tag/v0.2.5"}"#,
        ))
        .mount(&server)
        .await;
    let url = Url::parse(&format!("{}/latest.json", server.uri())).unwrap();
    let (found, mut finding) = watch::channel(None);
    let check = tokio::spawn(run(url, HttpClient::direct(), running("0.2.4"), found));

    let said = tokio::time::timeout(Duration::from_secs(5), finding.wait_for(Option::is_some)).await.unwrap().unwrap().clone();
    assert_eq!(said, Some(NewerRelease { version: "0.2.5".into(), page: release("v0.2.5").page }));
    check.abort();
}
