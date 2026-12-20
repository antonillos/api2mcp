use super::{authorize, incoming_token};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use std::env::VarError;

#[test]
fn rejects_missing_or_invalid_tokens() {
    assert_eq!(
        incoming_token(Err(VarError::NotPresent)),
        Err("MCP token unavailable")
    );
    for token in ["", "two words", "a\nb", "café"] {
        assert_eq!(
            incoming_token(Ok(token.to_owned())),
            Err("Invalid MCP token")
        );
    }
    assert_eq!(
        incoming_token(Ok("test-token".to_owned())).unwrap(),
        "Bearer test-token"
    );
}

#[test]
fn requires_a_single_matching_bearer_header_and_no_origin() {
    let expected = b"Bearer test-token";
    let matching = HeaderValue::from_static("Bearer test-token");
    let mut headers = HeaderMap::new();
    assert_eq!(authorize(&headers, expected), Err(StatusCode::UNAUTHORIZED));
    headers.insert(
        "authorization",
        HeaderValue::from_static("Bearer wrong-token"),
    );
    assert_eq!(authorize(&headers, expected), Err(StatusCode::UNAUTHORIZED));
    headers.insert("authorization", matching.clone());
    assert_eq!(authorize(&headers, expected), Ok(()));
    headers.append("authorization", matching);
    assert_eq!(authorize(&headers, expected), Err(StatusCode::UNAUTHORIZED));
    headers.insert("origin", HeaderValue::from_static("https://example.test"));
    assert_eq!(authorize(&headers, expected), Err(StatusCode::FORBIDDEN));
}

#[test]
fn unauthorized_response_returns_upstream_body_without_a_local_error_message() {
    let body = r#"{ "message": "upstream detail" }"#;
    let result = super::tool_response(Ok((StatusCode::UNAUTHORIZED, Ok(body.into()))), 12);
    assert_eq!(result.is_error, Some(true));
    let response = serde_json::to_value(result).unwrap();
    assert_eq!(response["content"][0]["text"], body);
    assert_eq!(
        response["_meta"],
        serde_json::json!({"status":401,"elapsed_ms":12})
    );
    assert_eq!(
        response["structuredContent"],
        serde_json::json!({"message":"upstream detail"})
    );
}

#[test]
fn confirmation_policy_prompt_and_approval_scope_follow_the_selected_environment() {
    use clap::Parser;
    use serde_json::json;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("catalog.json");
    std::fs::write(
        directory.path().join("operations.json"),
        json!({"openapi":"3.0.0","paths":{
            "/pets":{"get":{"operationId":"listPets"},"delete":{"operationId":"deletePets"}},
            "/health":{"get":{"operationId":"health"}}
        }})
        .to_string(),
    )
    .unwrap();
    let env = |confirmation| {
        json!({
            "url": "https://pets.example.test", "allow": ["listPets", "deletePets", "health"],
            "confirmation": confirmation
        })
    };
    std::fs::write(
        &path,
        json!({
            "name": "pets", "spec": "operations.json",
            "environments": {"staging": env("auto"), "production": env("required")},
            "tools": {
                "listPets": {"method":"GET", "path":"/pets", "enabled":true, "confirmation":"once"},
                "deletePets": {"method":"DELETE", "path":"/pets", "enabled":true},
                "health": {"method":"GET", "path":"/health", "enabled":true, "confirmation":"required"}
            }
        }).to_string(),
    )
    .unwrap();
    let args = crate::Args::parse_from(["api2mcp", "--config", path.to_str().unwrap()]);
    let tools = crate::config::load(&args).unwrap();
    let tool = |name| tools.iter().find(|op| op.name == name).unwrap();

    let staging_read = tool("staging.listPets");
    assert!(staging_read.confirm && !staging_read.require_each_call);
    let production_read = tool("production.listPets");
    assert!(production_read.confirm && production_read.require_each_call);
    let staging_required = tool("staging.health");
    assert!(staging_required.confirm && staging_required.require_each_call);
    let staging_delete = tool("staging.deletePets");
    assert!(staging_delete.confirm && !staging_delete.require_each_call);
    let production_delete = tool("production.deletePets");
    assert!(production_delete.confirm && production_delete.require_each_call);

    let source = super::Source::new(&args).unwrap();
    assert!(source.grant(staging_delete) != source.grant(production_delete));
    let request = reqwest::Client::new()
        .delete("https://pets.example.test/pets?secret=hidden")
        .header("Authorization", "Bearer hidden")
        .body("hidden")
        .build()
        .unwrap();
    let staging_prompt = super::confirmation_prompt(staging_delete, &request);
    let production_prompt = super::confirmation_prompt(production_delete, &request);
    assert!(staging_prompt.starts_with(
        "Environment: staging. Allow staging.deletePets to send DELETE to https://pets.example.test/pets?"
    ));
    assert!(staging_prompt.contains("Confirm always"));
    assert_eq!(
        production_prompt,
        "Environment: production. Allow production.deletePets to send DELETE to https://pets.example.test/pets?"
    );
    for prompt in [staging_prompt, production_prompt] {
        assert!(!prompt.contains("hidden"));
    }
}
