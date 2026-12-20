use crate::{
    Server,
    import::{self, Operation},
};
use rmcp::model::{CallToolResult, Tool};
use serde_json::{Value, json};
use std::{sync::Arc, time::Instant};

pub fn operation(
    base: &str,
    path: &str,
    environment: &str,
    ops: &[Operation],
) -> Result<Operation, &'static str> {
    if ops.iter().any(|op| op.name == "doctor") {
        return Err("Reserved doctor tool name when doctor_path is configured");
    }
    let mut op = build_operation(base, path)?;
    let source = ops.first().ok_or("Doctor requires an enabled operation")?;
    if source.base.origin() != op.base.origin() {
        return Err("Doctor requires the same origin as the API");
    }
    op.auth = source.auth.clone();
    op.doctor_environment = Some(environment.to_owned());
    Ok(op)
}

pub fn build_operation(base: &str, path: &str) -> Result<Operation, &'static str> {
    let relative = path
        .strip_prefix('/')
        .ok_or("doctor_path must start with /")?;
    if !relative.split('/').all(valid_segment) {
        return Err("Invalid doctor_path");
    }
    import::operation("doctor", "GET", base, path)
}

fn valid_segment(segment: &str) -> bool {
    !matches!(segment, "" | "." | "..")
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
}

pub fn tool(op: &Operation) -> Tool {
    let mut tool = Tool::new(
        "doctor",
        "Only on user request, send one health GET. Summarize the result and action briefly. Explain the existing result on follow-up without repeating the request.",
        Arc::new(op.schema.as_object().unwrap().clone()),
    );
    tool.output_schema = Some(Arc::new(
        json!({
            "type":"object","required":["ok","environment","result","status","elapsed_ms","action"],
            "properties":{"ok":{"type":"boolean"},"environment":{"type":"string"},
            "result":{"type":"string"},"status":{"type":["integer","null"]},
            "elapsed_ms":{"type":"integer"},"action":{"type":"string"}}
        })
        .as_object()
        .unwrap()
        .clone(),
    ));
    tool
}

pub async fn run(
    server: &Server,
    op: &Operation,
    environment: &str,
    args: &Value,
) -> CallToolResult {
    if args != &json!({}) {
        return crate::protocol::failure("Doctor accepts no arguments");
    }
    let request = match server.prepare(op, args) {
        Ok(request) => request,
        Err(error) => return crate::protocol::failure(error),
    };
    let Ok(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(std::time::Duration::from_secs(30))
        .build()
    else {
        return crate::protocol::failure("Cannot initialize HTTP client");
    };
    check(&client, request, environment).await
}

async fn check(
    client: &reqwest::Client,
    request: reqwest::Request,
    environment: &str,
) -> CallToolResult {
    let start = Instant::now();
    let response = client.execute(request).await;
    let elapsed = start.elapsed().as_millis();
    let status = response.as_ref().ok().map(|r| r.status().as_u16());
    let (result, action) = match response {
        Ok(r) => http_result(r.status().as_u16()),
        Err(e) if e.is_timeout() => ("timeout", "Check VPN, proxy and service availability."),
        Err(e) if e.is_connect() => (
            "connection_failed",
            "Check VPN, DNS, proxy and TLS configuration.",
        ),
        Err(_) => ("request_failed", "Check the API connection configuration."),
    };
    CallToolResult::structured(
        json!({"ok":result=="ok","environment":environment,"result":result,"status":status,"elapsed_ms":elapsed,"action":action}),
    )
}

fn http_result(status: u16) -> (&'static str, &'static str) {
    let action = match status {
        200..=299 => {
            return (
                "ok",
                "Health endpoint responded. Check operation permissions separately.",
            );
        }
        401 => "Check credentials and restart the MCP server after renewal.",
        403 => "Check permissions for the health endpoint.",
        500..=599 => "Check service or gateway availability.",
        _ => "Check the configured health endpoint.",
    };
    ("http_error", action)
}

#[cfg(test)]
#[path = "doctor_tests.rs"]
mod tests;
