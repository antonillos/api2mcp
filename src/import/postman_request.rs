use reqwest::header::{ACCEPT, ACCEPT_LANGUAGE, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};

use super::{Operation, Result, operation, postman_url};

pub(super) fn parse(
    name: &str,
    req: &Value,
    variables: &Value,
    base_url: Option<&str>,
) -> Result<Operation> {
    let url = postman_url::parse(&req["url"], variables, base_url)?;
    let method = req["method"].as_str().ok_or("Missing method")?;
    let mut op = operation(name, method, &url.base, &url.path)?;
    op.headers = parse_headers(req.get("header"))?;
    add_path_parameters(&mut op, &url.path)?;
    add_query_parameters(&mut op, url.query)?;
    add_body(&mut op, &req["body"]).map(|()| op)
}

fn add_query_parameters(op: &mut Operation, query: Vec<(String, Option<String>)>) -> Result<()> {
    for (key, default) in query {
        if op.query.contains(&key) {
            add_repeated_query(op, &key, default);
            continue;
        }
        let mut schema = json!({"type": "string"});
        if let Some(default) = default {
            schema["default"] = json!(default);
        }
        add_parameter(op, &key, schema, false)?;
        op.query.push(key);
    }
    Ok(())
}

fn add_repeated_query(op: &mut Operation, key: &str, default: Option<String>) {
    let property = &mut op.schema["properties"][key];
    if property["type"] == "string" {
        let first = property.get("default").cloned();
        *property = json!({"type": "array", "items": {"type": "string"}, "default": []});
        if let Some(first) = first {
            property["default"].as_array_mut().unwrap().push(first);
        }
    }
    if let Some(default) = default {
        property["default"]
            .as_array_mut()
            .unwrap()
            .push(json!(default));
    }
}

fn add_path_parameters(op: &mut Operation, path: &str) -> Result<()> {
    for key in path.split('/').filter_map(|part| {
        part.strip_prefix('{')
            .and_then(|part| part.strip_suffix('}'))
    }) {
        add_parameter(op, key, json!({"type": "string"}), true)?;
    }
    Ok(())
}

fn add_parameter(op: &mut Operation, key: &str, schema: Value, required: bool) -> Result<()> {
    if key == "body" {
        return Err("Reserved Postman parameter name");
    }
    op.parameter(key, schema, required)
}

fn add_body(op: &mut Operation, body: &Value) -> Result<()> {
    if body.is_null() || body["disabled"] == true {
        return Ok(());
    }
    if body["mode"] != "raw" || body["options"]["raw"]["language"] != "json" {
        return Err("Expected raw JSON Postman body");
    }
    op.parameter("body", json!({}), true)
}

fn parse_headers(headers: Option<&Value>) -> Result<HeaderMap> {
    let mut result = HeaderMap::new();
    if let Some(headers) = headers {
        for header in headers.as_array().ok_or("Expected Postman header array")? {
            if header["disabled"] != true {
                insert_header(&mut result, header)?;
            }
        }
    }
    Ok(result)
}

fn insert_header(headers: &mut HeaderMap, header: &Value) -> Result<()> {
    let key = header["key"].as_str().map(str::to_ascii_lowercase);
    let name = match key.as_deref() {
        Some("accept") => ACCEPT,
        Some("accept-language") => ACCEPT_LANGUAGE,
        Some("content-type") => CONTENT_TYPE,
        Some("x-itx-user-action") => HeaderName::from_static("x-itx-user-action"),
        _ => return Err("Unsupported Postman header"),
    };
    let value = header["value"]
        .as_str()
        .filter(|value| !value.contains(['{', '}']))
        .ok_or("Expected literal Postman header value")?;
    let value = HeaderValue::from_str(value).map_err(|_| "Invalid Postman header value")?;
    if headers.insert(name, value).is_some() {
        return Err("Duplicate Postman header");
    }
    Ok(())
}
