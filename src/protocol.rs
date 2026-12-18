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

fn failure(error: &str, status: Option<u16>) -> CallToolResult {
    CallToolResult::structured_error(json!({"ok":false,"status":status,"error":error}))
}
use std::sync::Arc;
use subtle::ConstantTimeEq;

#[derive(Clone)]
struct Api(Arc<Server>);

async fn confirmed(
    context: &RequestContext<RoleServer>,
    op: &crate::import::Operation,
    request: &reqwest::Request,
) -> bool {
    let prompt = format!(
        "Allow {} to send {} to {}{}?",
        op.name,
        op.method,
        request.url().origin().ascii_serialization(),
        request.url().path()
    );
    let decision = context
        .peer
        .elicit_with_timeout::<Approval>(prompt, Some(std::time::Duration::from_secs(60)))
        .await;
    matches!(decision, Ok(Some(Approval { confirm: true })))
}

impl ServerHandler for Api {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(
            self.0
                .tools
                .iter()
                .map(|op| {
                    let mut tool = Tool::new(
                        op.name.clone(),
                        format!("{} {}", op.method, op.path),
                        Arc::new(op.schema.as_object().unwrap().clone()),
                    );
                    tool.output_schema = Some(Arc::new(serde_json::Map::from_iter([
                        ("type".into(), json!("object")),
                        ("required".into(), json!(["ok", "status"])),
                        (
                            "properties".into(),
                            json!({
                                "ok":{"type":"boolean"},
                                "status":{"type":["integer","null"]},
                                "data":{},
                                "error":{"type":"string"}
                            }),
                        ),
                    ])));
                    tool
                })
                .collect(),
        ))
    }

    async fn call_tool(
        &self,
        params: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let op = self
            .0
            .tools
            .iter()
            .find(|op| op.name == params.name)
            .ok_or_else(|| ErrorData::invalid_params("Unknown tool", None))?;
        let args = Value::Object(params.arguments.unwrap_or_default());
        let request = match self.0.prepare(op, &args) {
            Ok(request) => request,
            Err(error) => return Ok(failure(error, None).into()),
        };
        if op.confirm && !confirmed(&context, op, &request).await {
            return Ok(failure("Request not confirmed", None).into());
        }
        Ok(tool_response(self.0.execute(op, request).await).into())
    }
}

fn tool_response(result: Result<(reqwest::StatusCode, Value), &'static str>) -> CallToolResult {
    match result {
        Ok((status, data)) if status.is_success() => {
            CallToolResult::structured(json!({"ok":true,"status":status.as_u16(),"data":data}))
        }
        Ok((status, _)) => failure("API returned a non-success status", Some(status.as_u16())),
        Err(error) => failure(error, None),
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
    let api = Api(Arc::new(server));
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
        move || Ok(api.clone()),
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
