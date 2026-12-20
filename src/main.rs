mod agent;
mod approvals;
mod catalog;
mod catalog_cli;
mod config;
#[cfg(test)]
mod credential_tests;
mod import;
mod protocol;
mod storage;

use clap::Parser;
use reqwest::{Client, Url, redirect};
use serde_json::Value;
use std::{path::PathBuf, time::Duration};

#[derive(Parser)]
#[command(
    name = "api2mcp",
    version = concat!(env!("CARGO_PKG_VERSION"), " (", env!("API2MCP_BUILD_DATE"), ")")
)]
struct Cli {
    #[command(subcommand)]
    command: catalog_cli::Command,
}

#[derive(Parser, Default)]
struct Args {
    /// Restrict this server to a named catalog profile
    #[arg(long, requires = "config")]
    profile: Option<String>,
    /// Serve Streamable HTTP on loopback instead of stdio
    #[arg(long, requires = "mcp_token_env")]
    listen: Option<std::net::SocketAddr>,
    /// Environment variable containing the incoming MCP bearer token
    #[arg(long, requires = "listen")]
    mcp_token_env: Option<String>,
    /// Trusted OpenAPI document or Postman collection
    #[arg(required_unless_present = "config")]
    file: Option<PathBuf>,
    /// YAML or JSON file listing named APIs
    #[arg(long, conflicts_with_all = ["file","allow","base_url","token_env","keychain","account"])]
    config: Option<PathBuf>,
    /// Exact operation ID or Postman request name (repeatable)
    #[arg(long, required_unless_present = "config")]
    allow: Vec<String>,
    #[arg(long)]
    base_url: Option<String>,
    /// Environment variable containing a bearer token
    #[arg(long)]
    token_env: Option<String>,
    /// Generic password service in macOS Keychain
    #[arg(long, requires = "account")]
    keychain: Option<String>,
    #[arg(long, requires = "keychain")]
    account: Option<String>,
}

struct Server {
    tools: Vec<import::Operation>,
    client: Client,
}

fn request_url(
    op: &import::Operation,
    input: &serde_json::Map<String, Value>,
) -> Result<Url, &'static str> {
    let mut url: Url = op.base.clone();
    if !op.path.is_empty() {
        let mut segments = url.path_segments_mut().map_err(|_| "Invalid URL")?;
        segments.pop_if_empty();
        for part in op.path.trim_start_matches('/').split('/') {
            segments.push(path_segment(part, input)?);
        }
    }
    apply_parameters(op, input, &mut url)?;
    Ok(url)
}

fn apply_parameters(
    op: &import::Operation,
    input: &serde_json::Map<String, Value>,
    url: &mut Url,
) -> Result<(), &'static str> {
    for (key, value) in input {
        if !op.schema["properties"][key].is_object() {
            return Err("Unexpected argument");
        }
        if op.query.contains(key) {
            validate_query_value(&op.schema["properties"][key], value)?;
            append_query_value(url, key, value)?;
        }
    }
    if op.schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .any(|k| !input.contains_key(k.as_str().unwrap()))
    {
        return Err("Missing required argument");
    }
    apply_query_defaults(op, input, url);
    Ok(())
}

fn validate_query_value(schema: &Value, value: &Value) -> Result<(), &'static str> {
    if schema["type"] == "array" {
        if !value.is_array() {
            return Err("Expected query array");
        }
    } else if !value.is_string() {
        return Err("Expected query string");
    }
    Ok(())
}

fn apply_query_defaults(
    op: &import::Operation,
    input: &serde_json::Map<String, Value>,
    url: &mut Url,
) {
    for key in op.query.iter().filter(|key| !input.contains_key(*key)) {
        if let Some(default) = op.schema["properties"][key].get("default") {
            let _ = append_query_value(url, key, default);
        }
    }
}

fn append_query_value(url: &mut Url, key: &str, value: &Value) -> Result<(), &'static str> {
    if let Some(values) = value.as_array() {
        for value in values {
            url.query_pairs_mut()
                .append_pair(key, value.as_str().ok_or("Expected query string")?);
        }
    } else {
        url.query_pairs_mut()
            .append_pair(key, value.as_str().ok_or("Expected query string")?);
    }
    Ok(())
}

fn path_segment<'a>(
    part: &'a str,
    input: &'a serde_json::Map<String, Value>,
) -> Result<&'a str, &'static str> {
    let segment = if part.starts_with('{') {
        input
            .get(&part[1..part.len() - 1])
            .and_then(Value::as_str)
            .ok_or("Missing path value")?
    } else {
        part
    };
    if matches!(segment, "." | "..") || (part.starts_with('{') && segment.is_empty()) {
        return Err("Invalid path segment");
    }
    Ok(segment)
}

async fn read_body(mut response: reqwest::Response) -> Result<String, &'static str> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "Invalid API response")? {
        if bytes.len() + chunk.len() > 1_048_576 {
            return Err("Response exceeds 1 MiB");
        }
        bytes.extend_from_slice(&chunk);
    }

    String::from_utf8(bytes).map_err(|_| "Invalid API response")
}

impl Server {
    fn prepare(
        &self,
        op: &import::Operation,
        args: &Value,
    ) -> Result<reqwest::Request, &'static str> {
        let input = args.as_object().ok_or("Expected an object")?;
        let url = request_url(op, input)?;
        let mut request = self
            .client
            .request(op.method.clone(), url)
            .headers(op.headers.clone());
        if let Some(body) = input.get("body") {
            request = request.json(body);
        }
        if let Some(auth) = &op.auth {
            request = request.header("Authorization", auth.clone());
        }
        request.build().map_err(|_| "Invalid HTTP request")
    }

    async fn execute(
        &self,
        request: reqwest::Request,
    ) -> Result<(reqwest::StatusCode, Result<String, &'static str>), &'static str> {
        let auth = request
            .headers()
            .get(reqwest::header::AUTHORIZATION)
            .cloned();
        let response = self
            .client
            .execute(request)
            .await
            .map_err(|_| "HTTP request failed")?;
        let status = response.status();
        let body = read_body(response)
            .await
            .map(|body| redact_response_body(body, auth.as_ref()));
        Ok((status, body))
    }
}

async fn refresh_keychain(
    request: &mut reqwest::Request,
    keychain: &config::KeychainCredential,
    lookup: impl FnOnce(&str, &str) -> Result<String, &'static str> + Send + 'static,
) -> Result<(), &'static str> {
    let keychain = keychain.clone();
    let auth = tokio::task::spawn_blocking(move || {
        config::bearer_header(&lookup(&keychain.service, &keychain.account)?)
    })
    .await
    .map_err(|_| "Keychain unavailable")??;
    request
        .headers_mut()
        .insert(reqwest::header::AUTHORIZATION, auth);
    Ok(())
}

fn redact_response_body(body: String, auth: Option<&reqwest::header::HeaderValue>) -> String {
    let token = auth
        .and_then(|header| header.to_str().ok())
        .and_then(|header| header.strip_prefix("Bearer "));
    match token {
        Some(token) => body.replace(token, "[REDACTED]"),
        None => body,
    }
}

#[tokio::main]
async fn main() -> Result<std::process::ExitCode, String> {
    let argv = command_arguments();
    let args = match Cli::parse_from(argv).command {
        catalog_cli::Command::Serve(args) => args,
        command => return catalog_cli::run(command),
    };
    let tools = config::load(&args)?;
    let client = Client::builder()
        .redirect(redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| "Cannot initialize HTTP client")?;
    protocol::serve(Server { tools, client }, &args).await?;
    Ok(std::process::ExitCode::SUCCESS)
}

fn command_arguments() -> Vec<std::ffi::OsString> {
    let mut argv: Vec<_> = std::env::args_os().collect();
    if let Some(first) = argv.get(1)
        && !matches!(
            first.to_str(),
            Some(
                "agent"
                    | "approvals"
                    | "import"
                    | "update"
                    | "configure"
                    | "list"
                    | "validate"
                    | "serve"
                    | "help"
                    | "--help"
                    | "--version"
                    | "-V"
                    | "-h"
            )
        )
    {
        argv.insert(1, "serve".into());
    }
    argv
}
