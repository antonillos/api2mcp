mod import;
mod protocol;

use clap::Parser;
use reqwest::{Client, Url, header::HeaderValue, redirect};
use serde_json::Value;
use std::{path::PathBuf, time::Duration};

#[derive(Parser)]
struct Args {
    /// Serve Streamable HTTP on loopback instead of stdio
    #[arg(long, requires = "mcp_token_env")]
    listen: Option<std::net::SocketAddr>,
    /// Environment variable containing the incoming MCP bearer token
    #[arg(long, requires = "listen")]
    mcp_token_env: Option<String>,
    /// Trusted OpenAPI document or Postman collection
    file: PathBuf,
    /// Exact operation ID or Postman request name (repeatable)
    #[arg(long, required = true)]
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

fn credential(args: &Args) -> Result<Option<HeaderValue>, &'static str> {
    let token = if let Some(service) = &args.keychain {
        if !cfg!(target_os = "macos") {
            return Err("Keychain requires macOS");
        }
        let output = std::process::Command::new("/usr/bin/security")
            .args([
                "find-generic-password",
                "-s",
                service,
                "-a",
                args.account.as_ref().unwrap(),
                "-w",
            ])
            .output()
            .map_err(|_| "Keychain unavailable")?;
        if !output.status.success() {
            return Err("Keychain lookup failed");
        }
        String::from_utf8(output.stdout)
            .map_err(|_| "Invalid token")?
            .trim_end_matches('\n')
            .to_owned()
    } else if let Some(name) = &args.token_env {
        std::env::var(name).map_err(|_| "Token variable unavailable")?
    } else {
        return Ok(None);
    };
    if token.is_empty() || token.contains(char::is_whitespace) {
        return Err("Invalid bearer token");
    }
    let mut value =
        HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| "Invalid bearer token")?;
    value.set_sensitive(true);
    Ok(Some(value))
}

struct Server {
    tools: Vec<import::Operation>,
    client: Client,
    auth: Option<HeaderValue>,
}

impl Server {
    async fn call(&self, op: &import::Operation, args: &Value) -> Result<String, &'static str> {
        let input = args.as_object().ok_or("Expected an object")?;
        let mut url: Url = op.base.clone();
        let mut segments = url.path_segments_mut().map_err(|_| "Invalid URL")?;
        segments.pop_if_empty();
        for part in op.path.trim_start_matches('/').split('/') {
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
            segments.push(segment);
        }
        drop(segments);
        for (key, value) in input {
            if !op.schema["properties"][key].is_object() {
                return Err("Unexpected argument");
            }
            if op.query.contains(key) {
                url.query_pairs_mut()
                    .append_pair(key, value.as_str().ok_or("Expected query string")?);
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
        let mut request = self.client.request(op.method.clone(), url);
        if let Some(body) = input.get("body") {
            request = request.json(body);
        }
        if let Some(auth) = &self.auth {
            request = request.header("Authorization", auth.clone());
        }
        let mut response = request.send().await.map_err(|_| "HTTP request failed")?;
        if !response.status().is_success() {
            return Err("API returned a non-success status");
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| "Invalid API response")? {
            if bytes.len() + chunk.len() > 1_048_576 {
                return Err("Response exceeds 1 MiB");
            }
            bytes.extend_from_slice(&chunk);
        }
        let mut result = String::from_utf8(bytes).map_err(|_| "Invalid API response")?;
        if let Some(auth) = &self.auth {
            result = result.replace(&auth.to_str().unwrap()[7..], "[REDACTED]");
        }
        Ok(result)
    }
}

#[tokio::main]
async fn main() -> Result<(), &'static str> {
    let args = Args::parse();
    let data = std::fs::read(&args.file).map_err(|_| "Cannot read definition")?;
    let doc: Value = serde_yaml_ng::from_slice(&data).map_err(|_| "Invalid definition")?;
    let tools = import::load(&doc, &args)?;
    let auth = credential(&args)?;
    if auth.is_some()
        && tools
            .iter()
            .any(|t| t.base.scheme() != "https" || t.base.origin() != tools[0].base.origin())
    {
        return Err("Authenticated tools require a single HTTPS origin");
    }
    let client = Client::builder()
        .redirect(redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| "Cannot initialize HTTP client")?;
    protocol::serve(
        Server {
            tools,
            client,
            auth,
        },
        &args,
    )
    .await
}
