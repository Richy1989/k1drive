use konedrive_proxy::http_client::HttpClient;
use serde_json::json;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use std::sync::Arc;

use url::Url;

use super::*;
use konedrive_oauth::token::StaticToken;

fn graph(server: &MockServer) -> DriveClient {
    DriveClient::new(Url::parse(&format!("{}/", server.uri())).unwrap(), Arc::new(StaticToken::new("T")), &HttpClient::direct())
}

async fn mock_me(server: &MockServer, status: u16, body: serde_json::Value) {
    Mock::given(method("GET"))
        .and(path("/me"))
        .and(header("authorization", "Bearer T"))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .mount(server)
        .await;
}

#[tokio::test]
async fn profile_prefers_mail() {
    let server = MockServer::start().await;
    mock_me(&server, 200, json!({"displayName": "Ann", "mail": "ann@example.com", "userPrincipalName": "upn@example.com"})).await;
    let profile = graph(&server).me().await.unwrap();
    assert_eq!(profile, Profile { display_name: "Ann".into(), email: "ann@example.com".into() });
}

#[tokio::test]
async fn profile_falls_back_to_user_principal_name() {
    let server = MockServer::start().await;
    mock_me(&server, 200, json!({"displayName": "Ann", "mail": null, "userPrincipalName": "ann@outlook.com"})).await;
    assert_eq!(graph(&server).me().await.unwrap().email, "ann@outlook.com");
}
