use crate::config::ApiSpec;
use reqwest::{Method, Url};
use serde_json::{Value, json};

pub struct Operation {
    pub name: String,
    pub auth: Option<reqwest::header::HeaderValue>,
    pub confirm: bool,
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

fn base_url(base: &str) -> Result<Url> {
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

fn operation(name: &str, method: &str, base: &str, path: &str) -> Result<Operation> {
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
        auth: None,
        confirm: method != "GET",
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
}

impl Selection<'_> {
    fn includes(&self, name: &str) -> bool {
        self.allowed.as_ref().is_none_or(|ids| ids.contains(name))
    }

    fn add(&mut self, name: &str, parse: impl FnOnce() -> Result<Operation>) -> Result<()> {
        if !self.seen.insert(name.to_owned()) {
            return Err("Unknown or ambiguous operation");
        }
        match parse() {
            Ok(op) => self.operations.push(op),
            Err(reason) if self.allowed.is_none() && !self.existing.contains(name) => {
                eprintln!("Skipped operation {name:?}: {reason}")
            }
            Err(reason) => return Err(reason),
        }
        Ok(())
    }
}

fn openapi(doc: &Value, args: &ApiSpec, tools: &mut Selection) -> Result<()> {
    for (path, item) in doc["paths"].as_object().ok_or("Missing paths")? {
        for (method, spec) in item.as_object().ok_or("Invalid path")? {
            let Some(name) = spec["operationId"].as_str() else {
                continue;
            };
            if !tools.includes(name) {
                continue;
            }
            tools.add(name, || {
                let base = args
                    .base_url
                    .as_deref()
                    .or_else(|| {
                        [spec, item, doc]
                            .iter()
                            .find_map(|s| s["servers"][0]["url"].as_str())
                    })
                    .ok_or("Missing server URL")?;
                if base.contains('{') || !path.starts_with('/') || path.contains(['?', '#', '%']) {
                    return Err("Unsupported URL template");
                }
                let mut op = operation(name, method, base, path)?;
                for part in path.split('/') {
                    if part.contains(['{', '}']) {
                        let key = part
                            .strip_prefix('{')
                            .and_then(|s| s.strip_suffix('}'))
                            .ok_or("Invalid path template")?;
                        if key.contains(['{', '}']) || key == "body" {
                            return Err("Invalid path parameter");
                        }
                        op.parameter(key, json!({"type":"string"}), true)?;
                    }
                }
                for source in [item, spec] {
                    if let Some(params) = source.get("parameters") {
                        for param in params.as_array().ok_or("Invalid parameters")? {
                            let key = param["name"].as_str().ok_or("Expected inline parameter")?;
                            match param["in"].as_str() {
                                Some("path") if !op.schema["properties"][key].is_null() => (),
                                Some("query") if key != "body" => {
                                    op.parameter(
                                        key,
                                        json!({"type":"string"}),
                                        param["required"] == true,
                                    )?;
                                    op.query.push(key.into());
                                }
                                _ => return Err("Unsupported parameter"),
                            }
                        }
                    }
                }
                if let Some(body) = spec.get("requestBody") {
                    if body["content"].get("application/json").is_none() {
                        return Err("Expected JSON body");
                    }
                    op.parameter("body", json!({}), body["required"] == true)?;
                }
                Ok(op)
            })?;
        }
    }
    Ok(())
}

fn postman_url(req: &Value) -> Result<Url> {
    let raw = req["url"]
        .as_str()
        .or_else(|| req["url"]["raw"].as_str())
        .ok_or("Expected raw URL")?;
    let url = Url::parse(raw).map_err(|_| "Invalid request URL")?;

    if raw.contains(['{', '}', '%', '?', '#'])
        || url.path().split('/').any(|p| p.starts_with(':'))
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(UNSUPPORTED_POSTMAN_REQUEST);
    }
    Ok(url)
}

const UNSUPPORTED_POSTMAN_REQUEST: &str =
    "Expected a literal Postman request without parameters, headers or body";

fn postman_operation(name: &str, req: &Value, base_url: Option<&str>) -> Result<Operation> {
    let url = postman_url(req)?;
    if req.get("body").is_some()
        || req["header"].as_array().is_some_and(|h| !h.is_empty())
        || req["url"]["query"]
            .as_array()
            .is_some_and(|q| !q.is_empty())
    {
        return Err(UNSUPPORTED_POSTMAN_REQUEST);
    }
    let origin = url.origin().ascii_serialization();
    operation(
        name,
        req["method"].as_str().ok_or("Missing method")?,
        base_url.unwrap_or(&origin),
        url.path(),
    )
}

fn postman(items: &Value, args: &ApiSpec, tools: &mut Selection) -> Result<()> {
    for item in items.as_array().ok_or("Invalid collection")? {
        if let Some(children) = item.get("item") {
            postman(children, args, tools)?;
            continue;
        }
        let name = item["name"].as_str().ok_or("Missing request name")?;
        if tools.includes(name) {
            tools.add(name, || {
                postman_operation(name, &item["request"], args.base_url.as_deref())
            })?;
        }
    }
    Ok(())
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
}

pub fn discover(
    doc: &Value,
    args: &ApiSpec,
    existing: &std::collections::BTreeSet<&str>,
) -> Result<Vec<Operation>> {
    collect(doc, args, None, existing)
}

fn collect(
    doc: &Value,
    args: &ApiSpec,
    allowed: Option<std::collections::HashSet<String>>,
    existing: &std::collections::BTreeSet<&str>,
) -> Result<Vec<Operation>> {
    let mut tools = Selection {
        existing,
        allowed,
        seen: Default::default(),
        operations: vec![],
    };
    if doc["openapi"].as_str().is_some_and(|v| v.starts_with("3.")) {
        openapi(doc, args, &mut tools)?;
    } else if doc["info"]["schema"]
        == "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
    {
        postman(&doc["item"], args, &mut tools)?;
    } else {
        return Err("Expected OpenAPI 3.x or Postman Collection v2.1");
    }
    if tools
        .allowed
        .is_some_and(|ids| ids.len() != tools.operations.len())
    {
        return Err("Unknown or ambiguous operation");
    }
    Ok(tools.operations)
}
