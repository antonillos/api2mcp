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
use serde_json::Value;
use std::sync::Arc;
use subtle::ConstantTimeEq;

#[derive(Clone)]
struct Api(Arc<Server>);

impl ServerHandler for Api {
    fn get_info(&self) -> ServerInfo {
        ServerInfo::new(ServerCapabilities::builder().enable_tools().build())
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
                    Tool::new(
                        op.name.clone(),
                        format!("{} {}", op.method, op.path),
                        Arc::new(op.schema.as_object().unwrap().clone()),
                    )
                })
                .collect(),
        ))
    }

    async fn call_tool(
        &self,
        params: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let op = self
            .0
            .tools
            .iter()
            .find(|op| op.name == params.name)
            .ok_or_else(|| ErrorData::invalid_params("Unknown tool", None))?;
        let args = Value::Object(params.arguments.unwrap_or_default());
        Ok(match self.0.call(op, &args).await {
            Ok(text) => CallToolResult::success(vec![Content::text(text)]),
            Err(error) => CallToolResult::error(vec![Content::text(error)]),
        })
    }
}

pub async fn serve(server: Server, args: &Args) -> Result<(), &'static str> {
    let api = Api(Arc::new(server));
    let Some(address) = args.listen else {
        api.serve(stdio())
            .await
            .map_err(|_| "MCP initialization failed")?
            .waiting()
            .await
            .map_err(|_| "MCP transport failed")?;
        return Ok(());
    };
    if !address.ip().is_loopback() {
        return Err("Use a loopback address behind an HTTPS proxy");
    }
    let token =
        std::env::var(args.mcp_token_env.as_ref().unwrap()).map_err(|_| "MCP token unavailable")?;
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("Invalid MCP token");
    }
    let expected = Arc::new(format!("Bearer {token}"));
    let service = StreamableHttpService::new(
        move || Ok(api.clone()),
        LocalSessionManager::default().into(),
        StreamableHttpServerConfig::default()
            .with_stateful_mode(false)
            .with_json_response(true),
    );
    let app = Router::new()
        .nest_service("/mcp", service)
        .layer(middleware::from_fn(move |request: Request, next: Next| {
            let expected = expected.clone();
            async move {
                if request.headers().contains_key("origin") {
                    return Err(StatusCode::FORBIDDEN);
                }
                let mut headers = request.headers().get_all("authorization").iter();
                if headers
                    .next()
                    .is_none_or(|value| !bool::from(value.as_bytes().ct_eq(expected.as_bytes())))
                    || headers.next().is_some()
                {
                    return Err(StatusCode::UNAUTHORIZED);
                }
                Ok::<Response, StatusCode>(next.run(request).await)
            }
        }));
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .map_err(|_| "Cannot bind MCP listener")?;
    eprintln!(
        "Listening on http://{}/mcp",
        listener
            .local_addr()
            .map_err(|_| "Cannot read listener address")?
    );
    axum::serve(listener, app)
        .await
        .map_err(|_| "HTTP server failed")
}
