use crate::{Args, Server, approvals::Source};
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
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(serde::Serialize, schemars::JsonSchema)]
struct Approval {
    /// Choose how to handle this REST request
    decision: Decision,
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[schemars(inline)]
enum Decision {
    Cancel,
    Confirm,
    #[serde(rename = "Confirm always")]
    Always,
}

// Accept one-shot replies from hosts that still use the original boolean form.
#[derive(serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum FormAnswer {
    Choice { decision: Decision },
    Legacy(Once),
}

impl<'de> serde::Deserialize<'de> for Approval {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        FormAnswer::deserialize(deserializer).map(Self::from)
    }
}

impl From<FormAnswer> for Approval {
    fn from(answer: FormAnswer) -> Self {
        let decision = match answer {
            FormAnswer::Choice { decision } => decision,
            FormAnswer::Legacy(Once { confirm: true }) => Decision::Confirm,
            FormAnswer::Legacy(Once { confirm: false }) => Decision::Cancel,
        };
        Self { decision }
    }
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Once {
    /// Confirm this REST request
    confirm: bool,
}
rmcp::elicit_safe!(Once);
rmcp::elicit_safe!(Approval);

pub(crate) fn failure(error: &str) -> CallToolResult {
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
    action: PendingAction,
}

enum PendingAction {
    Request {
        operation: usize,
        request: reqwest::Request,
    },
    Doctor(String),
}

struct Api {
    server: Arc<Server>,
    pending_requests: Mutex<HashMap<String, Pending>>,
    confirmation_tool: String,
    structured: bool,
    source: Source,
    doctor: Option<Arc<crate::doctor::Activation>>,
}

impl Api {
    fn new(server: Arc<Server>, structured: bool, source: Source) -> Self {
        let mut name = "confirm_request".to_owned();
        while server.tools.iter().any(|op| op.name == name) {
            name.push('_');
        }
        Self {
            server,
            pending_requests: Mutex::default(),
            confirmation_tool: name,
            structured,
            source,
            doctor: None,
        }
    }

    fn pending(
        &self,
        operation: usize,
        request: reqwest::Request,
    ) -> Result<CallToolResult, &'static str> {
        let message = confirmation_prompt(&self.server.tools[operation], &request);
        let allow_always = !self.server.tools[operation].require_each_call;
        self.pending_action(
            PendingAction::Request { operation, request },
            message,
            allow_always,
        )
    }

    fn pending_action(
        &self,
        action: PendingAction,
        message: String,
        allow_always: bool,
    ) -> Result<CallToolResult, &'static str> {
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| "Cannot create confirmation")?;
        let token = format!("{:032x}", u128::from_be_bytes(random));
        let mut pending = self
            .pending_requests
            .lock()
            .map_err(|_| "Cannot create confirmation")?;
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
                "message": message,
                "allowAlways": allow_always,
                "tool": self.confirmation_tool,
                "token": token,
                "expiresInSeconds": CONFIRMATION_TTL.as_secs()
            }
        }));
        pending.insert(
            token,
            Pending {
                expires: now + CONFIRMATION_TTL,
                action,
            },
        );
        Ok(result)
    }

    async fn resolve(&self, arguments: Value) -> CallToolResult {
        let Ok(answer) = serde_json::from_value::<ConfirmationAnswer>(arguments) else {
            return failure("Invalid confirmation arguments");
        };
        let entry = self
            .pending_requests
            .lock()
            .ok()
            .and_then(|mut pending| pending.remove(&answer.token));
        let Some(entry) = entry.filter(|entry| answer.confirm && entry.expires > Instant::now())
        else {
            return failure("Request not confirmed");
        };
        match entry.action {
            PendingAction::Request { operation, request } => {
                self.approve(&self.server.tools[operation], request, answer.always)
                    .await
            }
            PendingAction::Doctor(path) => match self.doctor.as_ref().filter(|_| !answer.always) {
                Some(doctor) => save_doctor(doctor, path),
                None => failure("Doctor activation not confirmed"),
            },
        }
    }

    async fn approve(
        &self,
        op: &crate::import::Operation,
        request: reqwest::Request,
        always: bool,
    ) -> CallToolResult {
        if always {
            if op.require_each_call {
                return failure("This operation requires confirmation on every call");
            }
            if let Err(error) = self.source.grant(op).save() {
                return failure(error);
            }
        }
        self.execute(op, request).await
    }

    async fn call_doctor_tool(
        &self,
        name: &str,
        args: &Value,
        context: &RequestContext<RoleServer>,
    ) -> Option<CallToolResult> {
        let doctor = self.doctor.as_ref()?;
        match name {
            "configure_doctor" => Some(configure_doctor(self, doctor, args, context).await),
            "doctor" => Some(doctor.run(&self.server, args).await),
            _ => None,
        }
    }

    fn has_confirmation_tool(&self) -> bool {
        self.doctor.is_some() || self.server.tools.iter().any(|op| op.confirm)
    }

    fn needs_confirmation(&self, op: &crate::import::Operation) -> bool {
        op.confirm && (op.require_each_call || !self.source.grant(op).saved())
    }

    async fn confirm(
        &self,
        operation: usize,
        request: reqwest::Request,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let op = &self.server.tools[operation];
        if self.structured {
            return self.pending(operation, request).unwrap_or_else(failure);
        }
        let prompt = confirmation_prompt(op, &request);
        let answer = if op.require_each_call {
            context
                .peer
                .elicit_with_timeout::<Once>(prompt, Some(CONFIRMATION_TTL))
                .await
                .map(|answer| answer.map(|once| Approval::from(FormAnswer::Legacy(once))))
        } else {
            context
                .peer
                .elicit_with_timeout::<Approval>(prompt, Some(CONFIRMATION_TTL))
                .await
        };
        match answer {
            Ok(Some(Approval {
                decision: Decision::Confirm,
            })) => self.execute(op, request).await,
            Ok(Some(Approval {
                decision: Decision::Always,
            })) => self.approve(op, request, true).await,
            Err(rmcp::service::ElicitationError::CapabilityNotSupported) => {
                self.pending(operation, request).unwrap_or_else(failure)
            }
            _ => failure("Request not confirmed"),
        }
    }

    async fn execute(
        &self,
        op: &crate::import::Operation,
        request: reqwest::Request,
    ) -> CallToolResult {
        let start = Instant::now();
        let result = self.server.execute(op, request).await;
        let elapsed_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        tool_response(result, elapsed_ms)
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfirmationAnswer {
    token: String,
    confirm: bool,
    #[serde(default)]
    always: bool,
}

fn confirmation_prompt(op: &crate::import::Operation, request: &reqwest::Request) -> String {
    let mut prompt = format!(
        "Allow {} to send {} to {}{}?",
        op.name,
        op.method,
        request.url().origin().ascii_serialization(),
        request.url().path()
    );
    if !op.require_each_call {
        prompt.push_str(&format!(" Confirm always also permits future calls with any arguments for this catalog and profile (base {}, route {:?}).", op.base, op.path));
    }
    prompt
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
            .server
            .tools
            .iter()
            .map(|op| {
                let mut tool = Tool::new(
                    op.name.clone(),
                    format!("{} {}", op.method, op.path),
                    Arc::new(op.schema.as_object().unwrap().clone()),
                );
                if op.doctor_environment.is_some() {
                    return crate::doctor::tool();
                }
                tool.output_schema = Some(output_schema());
                tool
            })
            .collect();
        if self.doctor.is_some() {
            if !tools.iter().any(|tool| tool.name == "doctor") {
                tools.push(crate::doctor::tool());
            }
            tools.push(crate::doctor::configuration_tool());
        }
        if self.has_confirmation_tool() {
            let mut confirmation = Tool::new(
                self.confirmation_tool.clone(),
                "Resolve a pending request or doctor activation. Ask the user first and pass their explicit decision.",
                Arc::new(
                    json!({
                        "type":"object",
                        "required":["token","confirm"],
                        "additionalProperties":false,
                        "properties":{"token":{"type":"string"},"confirm":{"type":"boolean"},
                        "always":{"type":"boolean","default":false,"description":"Only with confirm=true, allowAlways=true and explicit user selection of Confirm always"}}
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
        if params.name == self.confirmation_tool && self.has_confirmation_tool() {
            return Ok(self.resolve(args).await.into());
        }
        if let Some(result) = self.call_doctor_tool(&params.name, &args, &context).await {
            return Ok(result.into());
        }
        let operation = self
            .server
            .tools
            .iter()
            .position(|op| op.name == params.name)
            .ok_or_else(|| ErrorData::invalid_params("Unknown tool", None))?;
        let op = &self.server.tools[operation];
        if let Some(environment) = &op.doctor_environment {
            return Ok(crate::doctor::run(&self.server, op, environment, &args)
                .await
                .into());
        }
        let request = match self.server.prepare(op, &args) {
            Ok(request) => request,
            Err(error) => return Ok(failure(error).into()),
        };
        if !self.needs_confirmation(op) {
            return Ok(self.execute(op, request).await.into());
        }
        Ok(self.confirm(operation, request, context).await.into())
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DoctorConfiguration {
    path: String,
    #[serde(default)]
    structured: bool,
}

async fn configure_doctor(
    api: &Api,
    doctor: &crate::doctor::Activation,
    args: &Value,
    context: &RequestContext<RoleServer>,
) -> CallToolResult {
    let Ok(DoctorConfiguration { path, structured }) = DoctorConfiguration::deserialize(args)
    else {
        return failure("Expected a health path and optional structured flag");
    };
    if let Err(error) = doctor.validate_path(&path) {
        return failure(error);
    }
    let prompt = format!("Enable doctor for future health requests to {path} in this catalog?");
    if api.structured || structured {
        return api
            .pending_action(PendingAction::Doctor(path), prompt, false)
            .unwrap_or_else(failure);
    }
    match context
        .peer
        .elicit_with_timeout::<Once>(prompt.clone(), Some(CONFIRMATION_TTL))
        .await
    {
        Ok(Some(Once { confirm: true })) => save_doctor(doctor, path),
        Err(rmcp::service::ElicitationError::CapabilityNotSupported) => api
            .pending_action(PendingAction::Doctor(path), prompt, false)
            .unwrap_or_else(failure),
        _ => failure("Doctor activation not confirmed"),
    }
}

fn save_doctor(doctor: &crate::doctor::Activation, path: String) -> CallToolResult {
    doctor.configure(path).map_or_else(failure, |()| {
        CallToolResult::structured(json!({"ok":true,"result":"configured"}))
    })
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
                        "allowAlways":{"type":"boolean"},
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
    let doctor = crate::doctor::Activation::from_args(args, &server).map(Arc::new);
    let mut api = Api::new(Arc::new(server), structured, Source::new(args)?);
    api.doctor = doctor;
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
        move || {
            let mut session = Api::new(api.server.clone(), api.structured, api.source.clone());
            session.doctor = api.doctor.clone();
            Ok(session)
        },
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
