use super::*;
use reqwest::{Client, redirect};
use std::time::Duration;

fn probe(base: &str) -> Operation {
    let source = import::operation("get", "GET", base, "/item").unwrap();
    operation(base, "/status", "PRE", &[source]).unwrap()
}

#[test]
fn rejects_unsafe_paths_and_collisions() {
    let base = "https://example.test/api";
    for path in [
        "status",
        "//external",
        "/../escape",
        "/%2e%2e",
        "/status?q",
        "/{id}",
        "/a#x",
        "/a\\b",
    ] {
        let source = import::operation("get", "GET", base, "/item").unwrap();
        assert!(operation(base, path, "PRE", &[source]).is_err());
    }
    assert!(operation(base, "/status", "PRE", &[probe(base)]).is_err());
    assert_eq!(tool(&probe(base)).name, "doctor");
}

fn server(timeout: Duration) -> Server {
    Server {
        tools: vec![],
        client: Client::builder()
            .no_proxy()
            .redirect(redirect::Policy::none())
            .timeout(timeout)
            .build()
            .unwrap(),
    }
}

#[tokio::test]
async fn checks_only_fixed_route_and_redacts_response() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/api", listener.local_addr().unwrap());
    let mut source = import::operation("get", "GET", &base, "/item").unwrap();
    source.auth = Some("Bearer test-secret".parse().unwrap());
    let op = operation(&base, "/status", "PRE", &[source]).unwrap();
    let app = axum::Router::new().route(
        "/api/status",
        axum::routing::get(|headers: axum::http::HeaderMap| async move {
            assert_eq!(headers["authorization"], "Bearer test-secret");
            (axum::http::StatusCode::UNAUTHORIZED, "private-body")
        }),
    );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let api = server(Duration::from_secs(3));
    let invalid = run(&api, &op, "PRE", &json!({"body":"x"})).await;
    assert_eq!(invalid.is_error, Some(true));
    let result = run(&api, &op, "PRE", &json!({}))
        .await
        .structured_content
        .unwrap();
    assert_eq!(result["status"], 401);
    assert_eq!(result["result"], "http_error");
    assert_eq!(result["environment"], "PRE");
    assert!(result["elapsed_ms"].is_u64());
    for secret in ["private-body", "test-secret", "127.0.0.1"] {
        assert!(!result.to_string().contains(secret));
    }
}

#[tokio::test]
async fn distinguishes_timeout_and_refused_connection() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let op = probe(&format!("http://{}", listener.local_addr().unwrap()));
    let api = server(Duration::from_millis(100));
    let result = check(&api.client, api.prepare(&op, &json!({})).unwrap(), "PRE")
        .await
        .structured_content
        .unwrap();
    assert_eq!(result["result"], "timeout");
    assert!(result["status"].is_null());
    drop(listener);
    let result = check(&api.client, api.prepare(&op, &json!({})).unwrap(), "PRE")
        .await
        .structured_content
        .unwrap();
    assert_eq!(result["result"], "connection_failed");
}

#[test]
fn distinguishes_health_and_access_outcomes() {
    assert_eq!(http_result(200).0, "ok");
    assert!(http_result(403).1.contains("permissions"));
    assert!(http_result(503).1.contains("gateway"));
    assert!(http_result(302).1.contains("endpoint"));
}
