use konedrive_proxy::http_client::HttpClient;

use super::*;

/// Microsoft that takes the request for a device code and never answers it: the attempt gives
/// up within [`CODE_REQUEST_LIMIT`], before the client that asked has stopped waiting, and
/// says so.
#[tokio::test(start_paused = true)]
async fn a_device_code_that_does_not_come_gives_up_before_the_client_does() {
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = url::Url::parse(&format!("http://{}/", silent.local_addr().unwrap())).unwrap();
    let endpoints = ServiceEndpoints::at(&base);
    let oauth = oauth_client(HttpClient::direct(), CloudService::OneDrive, &endpoints, &AppRegistration::KOneDrive, "Files.Read");

    let started = tokio::time::Instant::now();
    let refused = DeviceCodeAttempt::request(oauth).await.err();
    assert_eq!(refused, Some(SignInFailure::DeviceCodeNotIssued { detail: "no answer within 10 seconds".into() }));
    assert!(started.elapsed() < ANSWER_LIMIT, "{:?}", started.elapsed());
}
