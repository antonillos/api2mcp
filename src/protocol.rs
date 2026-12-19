use crate::{Args, Server};
use axum::{
    Router,
    extract::Request,
    http::StatusCode,
    middleware::{self, Next},
    response::Response,
};
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt,
    model::*,
    service::RequestContext,
    transport::{
        stdio,
        streamable_http_server::{
            StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
        },
    },
};
use serde_json::{Value, json};

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
struct Approval {
    /// Confirm this REST request
    confirm: bool,
}
rmcp::elicit_safe!(Approval);

fn failure(error: &str) -> CallToolResult {
    error_result(error, None, None)
}

fn error_result(error: &str, status: Option<u16>, elapsed_ms: Option<u64>) -> CallToolResult {
    CallToolResult::structured_error(
        json!({"ok":false,"status":status,"elapsed_ms":elapsed_ms,"error":error}),
    )
}
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;

const CONFIRMATION_TTL: Duration = Duration::from_secs(60);
const MAX_PENDING: usize = 32;

struct Pending {
    expires: Instant,
    operation: usize,
    request: reqwest::Request,
}

struct Api(Arc<Server>, Mutex<HashMap<String, Pending>>, String, bool);

impl Api {
    fn new(server: Arc<Server>, structured: bool) -> Self {
        let mut name = "confirm_request".to_owned();
        while server.tools.iter().any(|op| op.name == name) {
            name.push('_');
        }
        Self(server, Mutex::default(), name, structured)
    }

    fn pending(
        &self,
        operation: usize,
        request: reqwest::Request,
    ) -> Result<CallToolResult, &'static str> {
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| "Cannot create confirmation")?;
        let token = u128::from_be_bytes(random);
        let token = format!("{token:032x}");
        let mut pending = self.1.lock().map_err(|_| "Cannot create confirmation")?;
        let now = Instant::now();
        pending.retain(|_, entry| entry.expires > now);
        if pending.len() >= MAX_PENDING || pending.contains_key(&token) {
            return Err("Cannot create confirmation");
        }
        let result = CallToolResult::structured(json!({
            "ok": false,
            "status": null,
            "elapsed_ms": null,
            "confirmation": {
                "message": confirmation_prompt(&self.0.tools[operation], &request),
                "tool": self.2,
                "token": token,
                "expiresInSeconds": CONFIRMATION_TTL.as_secs()
            }
        }));
        pending.insert(
            token,
            Pending {
                expires: now + CONFIRMATION_TTL,
                operation,
                request,
            },
        );
        Ok(result)
    }

    async fn resolve(&self, arguments: Value) -> CallToolResult {
        let Ok(answer) = serde_json::from_value::<ConfirmationAnswer>(arguments) else {
            return failure("Invalid confirmation arguments");
        };
        let entry = self
            .1
            .lock()
            .ok()
            .and_then(|mut pending| pending.remove(&answer.token));
        let Some(entry) = entry.filter(|entry| answer.confirm && entry.expires > Instant::now())
        else {
            return failure("Request not confirmed");
        };
        self.execute(&self.0.tools[entry.operation], entry.request)
            .await
    }

    async fn execute(
        &self,
        op: &crate::import::Operation,
        request: reqwest::Request,
    ) -> CallToolResult {
        let start = Instant::now();
        let result = self.0.execute(op, request).await;
        let elapsed_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        tool_response(result, elapsed_ms)
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfirmationAnswer {
    token: String,
    confirm: bool,
}

fn confirmation_prompt(op: &crate::import::Operation, request: &reqwest::Request) -> String {
    format!(
        "Allow {} to send {} to {}{}?",
        op.name,
        op.method,
        request.url().origin().ascii_serialization(),
        request.url().path()
    )
}

impl ServerHandler for Api {
    fn get_info(&self) -> ServerConfig {
        let mut config = ServerConfig::new(ServerCapabilities::builder().enable_tools().build());
        let icon_data = include_str!("icon-96.base64").trim_end();
        config.server_info.icons = Some(vec![
            Icon::new(format!("data:image/png;base64,{icon_data}"))
                .with_mime_type("image/png")
                .with_sizes(vec!["96x96".to_owned()]),
        ]);
        config
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let mut tools: Vec<_> = self
            .0
            .tools
            .iter()
            .map(|op| {
                let mut tool = Tool::new(
                    op.name.clone(),
                    format!("{} {}", op.method, op.path),
                    Arc::new(op.schema.as_object().unwrap().clone()),
                );
                tool.output_schema = Some(output_schema());
                tool
            })
            .collect();
        if self.0.tools.iter().any(|op| op.confirm) {
            let mut confirmation = Tool::new(
                self.2.clone(),
                "Resolve a pending REST request. Ask the user first and pass their explicit decision.",
                Arc::new(
                    json!({
                        "type":"object",
                        "required":["token","confirm"],
                        "additionalProperties":false,
                        "properties":{"token":{"type":"string"},"confirm":{"type":"boolean"}}
                    })
                    .as_object()
                    .unwrap()
                    .clone(),
                ),
            );
            confirmation.output_schema = Some(output_schema());
            tools.push(confirmation);
        }
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        params: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let args = Value::Object(params.arguments.unwrap_or_default());
        if params.name == self.2 && self.0.tools.iter().any(|op| op.confirm) {
            return Ok(self.resolve(args).await.into());
        }
        let operation = self
            .0
            .tools
            .iter()
            .position(|op| op.name == params.name)
            .ok_or_else(|| ErrorData::invalid_params("Unknown tool", None))?;
        let op = &self.0.tools[operation];
        let request = match self.0.prepare(op, &args) {
            Ok(request) => request,
            Err(error) => return Ok(failure(error).into()),
        };
        if op.confirm && self.3 {
            return Ok(self
                .pending(operation, request)
                .unwrap_or_else(failure)
                .into());
        }
        if op.confirm {
            let prompt = confirmation_prompt(op, &request);
            match context
                .peer
                .elicit_with_timeout::<Approval>(prompt, Some(CONFIRMATION_TTL))
                .await
            {
                Ok(Some(Approval { confirm: true })) => {}
                Err(rmcp::service::ElicitationError::CapabilityNotSupported) => {
                    return Ok(self
                        .pending(operation, request)
                        .unwrap_or_else(failure)
                        .into());
                }
                _ => return Ok(failure("Request not confirmed").into()),
            }
        }
        Ok(self.execute(op, request).await.into())
    }
}

fn output_schema() -> Arc<serde_json::Map<String, Value>> {
    Arc::new(serde_json::Map::from_iter([
        ("type".into(), json!("object")),
        ("required".into(), json!(["ok", "status", "elapsed_ms"])),
        (
            "properties".into(),
            json!({
                "ok":{"type":"boolean"},
                "status":{"type":["integer","null"]},
                "elapsed_ms":{"type":["integer","null"],"minimum":0},
                "data":{},
                "error":{"type":"string"},
                "confirmation":{
                    "type":"object",
                    "required":["message","tool","token","expiresInSeconds"],
                    "properties":{
                        "message":{"type":"string"},
                        "tool":{"type":"string"},
                        "token":{"type":"string"},
                        "expiresInSeconds":{"type":"integer"}
                    }
                }
            }),
        ),
    ]))
}

fn tool_response(
    result: Result<(reqwest::StatusCode, Value), &'static str>,
    elapsed_ms: u64,
) -> CallToolResult {
    match result {
        Ok((status, data)) if status.is_success() => CallToolResult::structured(
            json!({"ok":true,"status":status.as_u16(),"elapsed_ms":elapsed_ms,"data":data}),
        ),
        Ok((StatusCode::UNAUTHORIZED, _)) => error_result(
            "API returned 401 Unauthorized. If your token has expired, renew it and restart the api2mcp server (or restart its MCP client).",
            Some(StatusCode::UNAUTHORIZED.as_u16()),
            Some(elapsed_ms),
        ),
        Ok((status, _)) => error_result(
            "API returned a non-success status",
            Some(status.as_u16()),
            Some(elapsed_ms),
        ),
        Err(error) => error_result(error, None, Some(elapsed_ms)),
    }
}

fn incoming_token(token: Result<String, std::env::VarError>) -> Result<String, &'static str> {
    let token = token.map_err(|_| "MCP token unavailable")?;
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("Invalid MCP token");
    }
    Ok(format!("Bearer {token}"))
}

fn authorize(headers: &axum::http::HeaderMap, expected: &[u8]) -> Result<(), StatusCode> {
    if headers.contains_key("origin") {
        return Err(StatusCode::FORBIDDEN);
    }
    let mut supplied = headers.get_all("authorization").iter();
    let value = supplied.next().ok_or(StatusCode::UNAUTHORIZED)?;
    if supplied.next().is_some() || !bool::from(value.as_bytes().ct_eq(expected)) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(())
}

pub async fn serve(server: Server, args: &Args) -> Result<(), &'static str> {
    let structured = std::env::var("API2MCP_CONFIRMATION").as_deref() == Ok("structured");
    let api = Api::new(Arc::new(server), structured);
    if let Some(address) = args.listen {
        return serve_http(api, address, args.mcp_token_env.as_deref().unwrap()).await;
    }
    api.serve(stdio())
        .await
        .map_err(|_| "MCP initialization failed")?
        .waiting()
        .await
        .map_err(|_| "MCP transport failed")?;
    Ok(())
}

fn http_router(api: Api, expected: String) -> Router {
    let expected = Arc::new(expected);
    let service = StreamableHttpService::new(
        move || Ok(Api::new(api.0.clone(), api.3)),
        LocalSessionManager::default().into(),
        StreamableHttpServerConfig::default().with_json_response(false),
    );
    Router::new()
        .nest_service("/mcp", service)
        .layer(middleware::from_fn(move |request: Request, next: Next| {
            let expected = expected.clone();
            async move {
                authorize(request.headers(), expected.as_bytes())?;
                Ok::<Response, StatusCode>(next.run(request).await)
            }
        }))
}

async fn serve_http(
    api: Api,
    address: std::net::SocketAddr,
    token_env: &str,
) -> Result<(), &'static str> {
    if !address.ip().is_loopback() {
        return Err("Use a loopback address behind an HTTPS proxy");
    }
    let expected = incoming_token(std::env::var(token_env))?;
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .map_err(|_| "Cannot bind MCP listener")?;
    eprintln!(
        "Listening on http://{}/mcp",
        listener
            .local_addr()
            .map_err(|_| "Cannot read listener address")?
    );
    axum::serve(listener, http_router(api, expected))
        .await
        .map_err(|_| "HTTP server failed")
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;
