mod definition;
mod definition_yaml;
mod int64_bounds;
#[cfg(test)]
mod openapi_tests;
mod postman;
mod postman_request;
mod postman_url;
mod reference;
use crate::config::ApiSpec;
pub(crate) use definition::parse_definition;
use reqwest::{Method, Url};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub struct Operation {
    pub name: String,
    pub environment: Option<String>,
    pub headers: reqwest::header::HeaderMap,
    pub auth: Option<reqwest::header::HeaderValue>,
    pub keychain: Option<crate::config::KeychainCredential>,
    pub confirm: bool,
    pub require_each_call: bool,
    pub method: Method,
    pub base: Url,
    pub path: String,
    pub query: Vec<String>,
    pub schema: Value,
}

type Result<T> = std::result::Result<T, &'static str>;

fn valid_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

pub(crate) fn base_url(base: &str) -> Result<Url> {
    let base = Url::parse(base).map_err(|_| "Expected absolute base URL")?;
    if !matches!(base.scheme(), "https" | "http")
        || !base.username().is_empty()
        || base.password().is_some()
        || base.query().is_some()
        || base.fragment().is_some()
    {
        return Err("Unsupported base URL");
    }
    Ok(base)
}

pub(crate) fn operation(name: &str, method: &str, base: &str, path: &str) -> Result<Operation> {
    if !valid_tool_name(name) {
        return Err("Invalid tool name");
    }
    let base = base_url(base)?;
    let method = method.to_ascii_uppercase();
    if !matches!(method.as_str(), "GET" | "POST" | "PUT" | "PATCH" | "DELETE") {
        return Err("Unsupported method");
    }
    Ok(Operation {
        name: name.into(),
        environment: None,
        headers: Default::default(),
        auth: None,
        keychain: None,
        confirm: method != "GET",
        require_each_call: false,
        method: method.parse().unwrap(),
        base,
        path: path.into(),
        query: vec![],
        schema: json!({"type":"object","properties":{},"required":[],"additionalProperties":false}),
    })
}

impl Operation {
    fn parameter(&mut self, key: &str, schema: Value, required: bool) -> Result<()> {
        if key.is_empty() || !self.schema["properties"][key].is_null() {
            return Err("Ambiguous argument");
        }
        self.schema["properties"][key] = schema;
        if required {
            self.schema["required"]
                .as_array_mut()
                .unwrap()
                .push(json!(key));
        }
        Ok(())
    }
}

struct Selection<'a> {
    existing: &'a std::collections::BTreeSet<&'a str>,
    allowed: Option<std::collections::HashSet<String>>,
    seen: std::collections::HashSet<String>,
    operations: Vec<Operation>,
    skipped: usize,
    requests: Option<usize>,
}

impl Selection<'_> {
    fn keeps_id(&self, name: &str) -> bool {
        self.existing.contains(name) || self.allowed.as_ref().is_some_and(|ids| ids.contains(name))
    }

    fn includes(&self, name: &str) -> bool {
        self.allowed.as_ref().is_none_or(|ids| ids.contains(name))
    }

    fn add(
        &mut self,
        name: &str,
        locator: std::fmt::Arguments<'_>,
        parse: impl FnOnce() -> Result<Operation>,
    ) -> Result<()> {
        if !self.seen.insert(name.to_owned()) {
            return Err("Unknown or ambiguous operation");
        }
        match parse() {
            Ok(op) => self.operations.push(op),
            Err(reason) if self.allowed.is_none() && !self.existing.contains(name) => {
                self.skipped += 1;
                eprintln!("Skipped operation {locator}: {reason}");
            }
            Err(reason) => return Err(reason),
        }
        Ok(())
    }
}

fn openapi(doc: &Value, args: &ApiSpec, tools: &mut Selection) -> Result<()> {
    let paths = doc["paths"]
        .as_object()
        .ok_or("Invalid OpenAPI paths: expected an object")?;
    for (index, (path, item)) in paths.iter().enumerate() {
        // An unresolved Path Item cannot be classified by operation ID.
        let item = reference::resolve(doc, item)?;
        openapi_path(doc, args, tools, path, item, index + 1)?;
    }
    Ok(())
}

fn openapi_path(
    doc: &Value,
    args: &ApiSpec,
    tools: &mut Selection,
    path: &str,
    item: &Value,
    path_number: usize,
) -> Result<()> {
    for (method, spec) in item
        .as_object()
        .ok_or("Invalid OpenAPI Path Item: expected an object")?
    {
        if let Some(name) = selected_operation_id(tools, method, spec)? {
            tools.add(
                name,
                format_args!("at path #{path_number} ({method})"),
                || openapi_operation(doc, args, path, item, method, spec, name),
            )?;
        }
    }
    Ok(())
}

fn openapi_operation(
    doc: &Value,
    args: &ApiSpec,
    path: &str,
    item: &Value,
    method: &str,
    spec: &Value,
    name: &str,
) -> Result<Operation> {
    let base = openapi_base(args, [spec, item, doc], path)?;
    let mut op = operation(name, method, base, path)?;
    openapi_path_parameters(&mut op, path)?;
    apply_openapi_parameters(doc, &mut op, item, spec)?;
    openapi_body(doc, &mut op, spec)?;
    Ok(op)
}

fn apply_openapi_parameters(
    doc: &Value,
    op: &mut Operation,
    item: &Value,
    spec: &Value,
) -> Result<()> {
    let mut parameters = openapi_parameters(doc, item)?;
    parameters.extend(openapi_parameters(doc, spec)?);
    for ((name, location), param) in parameters {
        openapi_parameter(op, name, location, param)?;
    }
    Ok(())
}

fn openapi_base<'a>(args: &'a ApiSpec, sources: [&'a Value; 3], path: &str) -> Result<&'a str> {
    let base = args
        .base_url
        .as_deref()
        .or_else(|| {
            sources
                .into_iter()
                .find_map(|s| s["servers"][0]["url"].as_str())
        })
        .ok_or("Missing OpenAPI servers URL")?;
    if base.contains('{') || !path.starts_with('/') || path.contains(['?', '#', '%']) {
        return Err("Unsupported OpenAPI URL template");
    }
    Ok(base)
}

fn openapi_path_parameters(op: &mut Operation, path: &str) -> Result<()> {
    for part in path.split('/').filter(|part| part.contains(['{', '}'])) {
        let key = part
            .strip_prefix('{')
            .and_then(|s| s.strip_suffix('}'))
            .ok_or("Invalid path template")?;
        if key.contains(['{', '}']) || key == "body" {
            return Err("Invalid path parameter");
        }
        op.parameter(key, json!({"type":"string"}), true)?;
    }
    Ok(())
}

type Parameters<'a> = BTreeMap<(&'a str, &'a str), &'a Value>;

fn openapi_parameters<'a>(doc: &'a Value, source: &'a Value) -> Result<Parameters<'a>> {
    let mut parameters = BTreeMap::new();
    let Some(params) = source.get("parameters") else {
        return Ok(parameters);
    };
    for param in params
        .as_array()
        .ok_or("Invalid OpenAPI parameters: expected an array")?
    {
        let param = reference::resolve(doc, param)?;
        if parameters.insert(parameter_key(param)?, param).is_some() {
            return Err("Duplicate OpenAPI parameter in the same list");
        }
    }
    Ok(parameters)
}

fn parameter_key(param: &Value) -> Result<(&str, &str)> {
    let name = param["name"]
        .as_str()
        .ok_or("Invalid OpenAPI Parameter.name: expected a string")?;
    let location = param["in"]
        .as_str()
        .ok_or("Invalid OpenAPI Parameter.in: expected a string")?;
    Ok((name, location))
}

fn openapi_parameter(op: &mut Operation, key: &str, location: &str, param: &Value) -> Result<()> {
    match location {
        "path" if !op.schema["properties"][key].is_null() => (),
        "query" if key != "body" => {
            op.parameter(key, json!({"type":"string"}), param["required"] == true)?;
            op.query.push(key.into());
        }
        _ => return Err("Unsupported OpenAPI Parameter.in or parameter name"),
    }
    Ok(())
}

fn openapi_body(doc: &Value, op: &mut Operation, spec: &Value) -> Result<()> {
    let Some(body) = spec.get("requestBody") else {
        return Ok(());
    };
    let body = reference::resolve(doc, body)?;
    let content = body["content"]
        .as_object()
        .ok_or("Invalid OpenAPI requestBody.content: expected an object")?;
    let media_type = content
        .get("application/json")
        .ok_or("Unsupported OpenAPI requestBody.content: expected application/json")?;
    if !media_type.is_object() {
        return Err("Invalid OpenAPI application/json Media Type: expected an object");
    }
    op.parameter("body", json!({}), body["required"] == true)
}

fn selected_operation_id<'a>(
    tools: &Selection<'_>,
    method: &str,
    spec: &'a Value,
) -> Result<Option<&'a str>> {
    match operation_id(method, spec) {
        Ok(id) => Ok(id.filter(|name| tools.includes(name))),
        // These errors identify entries with no usable operation ID to select.
        Err(_) if tools.allowed.is_some() => Ok(None),
        Err(reason) => Err(reason),
    }
}

fn operation_id<'a>(method: &str, spec: &'a Value) -> Result<Option<&'a str>> {
    if !matches!(
        method,
        "get" | "post" | "put" | "patch" | "delete" | "head" | "options" | "trace"
    ) {
        return Ok(None);
    }
    if !spec.is_object() {
        return Err("Invalid OpenAPI Operation: expected an object");
    }
    spec.get("operationId")
        .map(|id| {
            id.as_str()
                .ok_or("Invalid OpenAPI operationId: expected a string")
        })
        .transpose()
}

pub fn load(doc: &Value, args: &ApiSpec) -> Result<Vec<Operation>> {
    if args.allow.is_empty() {
        return Err("Expected at least one allowed operation");
    }
    collect(
        doc,
        args,
        Some(args.allow.iter().cloned().collect()),
        &Default::default(),
    )
    .map(|(ops, _, _)| ops)
}

pub fn discover(
    doc: &Value,
    args: &ApiSpec,
    existing: &std::collections::BTreeSet<&str>,
) -> Result<(Vec<Operation>, usize, Option<usize>)> {
    collect(doc, args, None, existing)
}

fn openapi_version(version: &Value) -> Result<()> {
    let version = version
        .as_str()
        .ok_or("Invalid OpenAPI openapi field: expected a version string")?;
    if !version.starts_with("3.") {
        return Err("Unsupported OpenAPI version: expected 3.x");
    }
    Ok(())
}

fn collect(
    doc: &Value,
    args: &ApiSpec,
    allowed: Option<std::collections::HashSet<String>>,
    existing: &std::collections::BTreeSet<&str>,
) -> Result<(Vec<Operation>, usize, Option<usize>)> {
    let mut tools = Selection {
        skipped: 0,
        requests: None,
        existing,
        allowed,
        seen: Default::default(),
        operations: vec![],
    };
    if let Some(version) = doc.get("openapi") {
        openapi_version(version)?;
        openapi(doc, args, &mut tools)?;
    } else if doc["info"]["schema"]
        == "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
    {
        postman::collect(doc, args, &mut tools)?;
    } else {
        return Err("Expected OpenAPI 3.x or Postman Collection v2.1");
    }
    if tools
        .allowed
        .is_some_and(|ids| ids.len() != tools.operations.len())
    {
        return Err("Unknown or ambiguous operation");
    }
    Ok((tools.operations, tools.skipped, tools.requests))
}
