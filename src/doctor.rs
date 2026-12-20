use crate::{
    Server,
    import::{self, Operation},
};
use rmcp::model::{CallToolResult, Tool};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Instant};

pub struct Activation {
    path: PathBuf,
    base: String,
    environment: String,
}

impl Activation {
    pub fn from_args(args: &crate::Args, server: &Server) -> Option<Self> {
        if server.tools.iter().any(|op| {
            op.name == "configure_doctor"
                || (op.name == "doctor" && op.doctor_environment.is_none())
        }) {
            return None;
        }
        let path = args.config.as_ref()?.canonicalize().ok()?;
        let catalog = crate::catalog::Catalog::read(&path).ok()?;
        let base = catalog.doctor_base().ok()?.to_owned();
        Some(Self {
            path,
            base,
            environment: catalog.doctor_environment(args.profile.as_deref()),
        })
    }

    fn catalog(&self) -> Result<crate::catalog::Catalog, &'static str> {
        let catalog = crate::catalog::Catalog::read(&self.path)?;
        if catalog.doctor_base()? != self.base {
            return Err("Catalog base URL changed. Restart the MCP server.");
        }
        Ok(catalog)
    }

    pub fn configure(&self, path: String) -> Result<(), &'static str> {
        let lock_path = self.path.with_extension("doctor.lock");
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(lock_path)
            .map_err(|_| "Cannot open catalog activation lock")?;
        lock.try_lock()
            .map_err(|_| "Another catalog activation is in progress")?;
        let mut catalog = self.catalog()?;
        if catalog.doctor_path().is_some() {
            return Err("Doctor is already configured");
        }
        catalog.set_doctor_path(path)?;
        catalog.save(&self.path, false)
    }

    pub fn validate_path(&self, path: &str) -> Result<(), &'static str> {
        if self.catalog()?.doctor_path().is_some() {
            return Err("Doctor is already configured");
        }
        build_operation(&self.base, path).map(|_| ())
    }

    pub async fn run(&self, server: &Server, args: &Value) -> CallToolResult {
        let catalog = match self.catalog() {
            Ok(catalog) => catalog,
            Err(error) => return crate::protocol::failure(error),
        };
        let Some(path) = catalog.doctor_path() else {
            return CallToolResult::structured(json!({
                "ok":false,"environment":self.environment,"result":"not_configured",
                "status":null,"elapsed_ms":null,"action":"Ask the user to configure a health path."
            }));
        };
        let source = &server.tools[..server.tools.len().min(1)];
        let op = match operation(&self.base, path, &self.environment, source) {
            Ok(op) => op,
            Err(error) => return crate::protocol::failure(error),
        };
        run(server, &op, &self.environment, args).await
    }
}

pub fn configuration_tool() -> Tool {
    Tool::new("configure_doctor", "Enable the catalog health probe with user confirmation. Does not send a request.",
        Arc::new(json!({"type":"object","required":["path"],"additionalProperties":false,
            "properties":{"path":{"type":"string","description":"Documented health path under the catalog base URL"},"structured":{"type":"boolean","description":"Accepted for compatibility. Doctor activation always uses structured confirmation"}}}).as_object().unwrap().clone()))
}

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

pub fn tool() -> Tool {
    let mut tool = Tool::new(
        "doctor",
        "Only on user request, send one health GET. Summarize the result and action briefly. Explain the existing result on follow-up without repeating the request.",
        Arc::new(
            json!({"type":"object","additionalProperties":false})
                .as_object()
                .unwrap()
                .clone(),
        ),
    );
    tool.output_schema = Some(Arc::new(
        json!({
            "type":"object","required":["ok","environment","result","status","elapsed_ms","action"],
            "properties":{"ok":{"type":"boolean"},"environment":{"type":"string"},
            "result":{"type":"string"},"status":{"type":["integer","null"]},
            "elapsed_ms":{"type":["integer","null"]},"action":{"type":"string"}}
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
