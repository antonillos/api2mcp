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
