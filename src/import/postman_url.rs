use reqwest::Url;
use serde_json::Value;

use super::{Result, base_url};

const INVALID_URL: &str = "Invalid Postman request URL";
const UNSUPPORTED_URL: &str = "Unsupported Postman URL template";

pub(super) struct Parsed {
    pub base: String,
    pub path: String,
    pub query: Vec<(String, Option<String>)>,
}

pub(super) fn parse(url: &Value, variables: &Value, base_override: Option<&str>) -> Result<Parsed> {
    let target = validated_target(url)?;
    let (target, raw_query) = target.split_once('?').unwrap_or((&target, ""));
    let (base, path) = parse_target(target, variables, base_override.is_some())?;
    let base = effective_base(base, base_override)?;
    let query = request_query(url, raw_query)?;
    Ok(Parsed {
        base,
        path: operation_path(path)?,
        query,
    })
}

fn effective_base(base: String, base_override: Option<&str>) -> Result<String> {
    match base_override {
        Some(replacement) => base_url(replacement).map(|url| url.to_string()),
        None => Ok(base),
    }
}

fn request_query(url: &Value, raw_query: &str) -> Result<Vec<QueryPair>> {
    match url.get("query") {
        Some(query) => structured_query(query),
        None => raw_query_pairs(raw_query),
    }
}

fn validated_target(url: &Value) -> Result<String> {
    let target = request_target(url)?;
    if target.contains(['#', '\\']) || url.get("hash").is_some_and(|hash| !hash.is_null()) {
        return Err(UNSUPPORTED_URL);
    }
    Ok(target)
}

fn operation_path(path: &str) -> Result<String> {
    if path.starts_with("//") {
        return Err(UNSUPPORTED_URL);
    }
    let segments: Result<Vec<_>> = path.split('/').map(path_segment).collect();
    Ok(segments?.join("/"))
}

fn request_target(url: &Value) -> Result<String> {
    match url.get("host") {
        Some(host) => structured_target(url, host),
        None => url
            .as_str()
            .or_else(|| url["raw"].as_str())
            .map(str::to_owned)
            .ok_or(INVALID_URL),
    }
}

fn structured_target(url: &Value, host: &Value) -> Result<String> {
    let host = string_or_parts(host, ".")?;
    if host.contains(['/', '?', '#', '@']) {
        return Err(UNSUPPORTED_URL);
    }
    let port = structured_port(&url["port"])?;
    let path = structured_path(&url["path"])?;
    let protocol = structured_protocol(url.get("protocol"), &host, &port)?;
    Ok(format!("{protocol}{host}{port}{path}"))
}

fn structured_protocol(protocol: Option<&Value>, host: &str, port: &str) -> Result<&'static str> {
    let Some(protocol) = protocol else {
        return Ok(default_protocol(host, port));
    };
    match protocol.as_str() {
        Some("http") => Ok("http://"),
        Some("https") => Ok("https://"),
        Some(_) => Err(UNSUPPORTED_URL),
        None => Err(INVALID_URL),
    }
}

fn default_protocol(host: &str, port: &str) -> &'static str {
    if port.is_empty() && whole_variable(host).is_some() {
        ""
    } else {
        "https://"
    }
}

fn string_or_parts(value: &Value, separator: &str) -> Result<String> {
    if let Some(text) = value.as_str() {
        return Ok(text.to_owned());
    }
    let parts: Result<Vec<_>> = value
        .as_array()
        .ok_or(INVALID_URL)?
        .iter()
        .map(|part| part.as_str().ok_or(INVALID_URL))
        .collect();
    Ok(parts?.join(separator))
}

fn structured_port(port: &Value) -> Result<String> {
    match port {
        Value::Null => Ok(String::new()),
        Value::String(port) if port.parse::<u16>().is_ok() => Ok(format!(":{port}")),
        _ => Err(INVALID_URL),
    }
}

fn structured_path(path: &Value) -> Result<String> {
    if path.is_null() {
        return Ok(String::new());
    }
    let path = string_or_parts(path, "/")?;
    if path.contains(['?', '#']) {
        return Err(UNSUPPORTED_URL);
    }
    Ok(format!("/{}", path.strip_prefix('/').unwrap_or(&path)))
}

fn split_path(target: &str) -> (&str, &str) {
    match target.find('/') {
        Some(index) => target.split_at(index),
        None => (target, ""),
    }
}

fn whole_variable(text: &str) -> Option<&str> {
    let key = text.strip_prefix("{{")?.strip_suffix("}}")?;
    (!key.contains(['{', '}'])).then_some(key)
}

fn variable_value<'a>(variables: &'a Value, key: &str) -> Result<Option<&'a str>> {
    let Some(variables) = variables.as_array() else {
        return Ok(None);
    };
    let mut matching = variables.iter().filter(|entry| entry["key"] == key);
    let Some(variable) = matching.next() else {
        return Ok(None);
    };
    if matching.next().is_some() || variable["type"] == "secret" {
        return Err(UNSUPPORTED_URL);
    }
    variable["value"].as_str().map(Some).ok_or(UNSUPPORTED_URL)
}

fn parse_target<'a>(
    target: &'a str,
    variables: &Value,
    has_override: bool,
) -> Result<(String, &'a str)> {
    let (prefix, path) = split_path(target);
    if let Some(key) = whole_variable(prefix) {
        return Ok((collection_base(key, variables, has_override)?, path));
    }

    let (scheme, remainder) = target.split_once("://").ok_or(INVALID_URL)?;
    let (authority, path) = split_path(remainder);
    let authority = expand_authority(authority, variables, has_override)?;
    let origin = parse_origin(scheme, &authority)?;
    let path = if path.is_empty() { "/" } else { path };
    Ok((origin.origin().ascii_serialization(), path))
}

fn collection_base(key: &str, variables: &Value, has_override: bool) -> Result<String> {
    let base = match variable_value(variables, key)?.filter(|base| !base.is_empty()) {
        Some(base) => base,
        None if has_override => "https://placeholder.invalid",
        None => return Err("Missing Postman URL variable"),
    };
    absolute_collection_base(base)
}

fn absolute_collection_base(base: &str) -> Result<String> {
    if base.contains(['?', '#']) {
        return Err(UNSUPPORTED_URL);
    }
    let (scheme, remainder) = base.split_once("://").unwrap_or(("https", base));
    let (authority, prefix) = split_path(remainder);
    let mut origin = parse_origin(scheme, authority)?;
    if prefix.split('/').any(invalid_base_segment) {
        return Err(UNSUPPORTED_URL);
    }
    origin.set_path(prefix);
    Ok(origin.to_string())
}

fn invalid_base_segment(segment: &str) -> bool {
    segment.starts_with(':') || !valid_literal_segment(segment)
}

fn expand_authority(authority: &str, variables: &Value, has_override: bool) -> Result<String> {
    let mut expanded = String::new();
    let mut rest = authority;
    while let Some((prefix, placeholder)) = rest.split_once("{{") {
        let (key, tail) = placeholder.split_once("}}").ok_or(UNSUPPORTED_URL)?;
        expanded.push_str(prefix);
        expanded.push_str(host_variable(key, variables, has_override)?);
        rest = tail;
    }
    expanded.push_str(rest);
    Ok(expanded)
}

fn host_variable<'a>(key: &str, variables: &'a Value, has_override: bool) -> Result<&'a str> {
    match variable_value(variables, key)? {
        Some(value) if valid_host_variable(value) => Ok(value),
        None if has_override => Ok("placeholder.invalid"),
        None => Err("Missing Postman URL variable"),
        Some(_) => Err(UNSUPPORTED_URL),
    }
}

fn valid_host_variable(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-".contains(&byte))
}

fn parse_origin(scheme: &str, authority: &str) -> Result<Url> {
    if !matches!(scheme, "http" | "https") || !valid_authority(authority) {
        return Err(UNSUPPORTED_URL);
    }
    base_url(&format!("{scheme}://{authority}"))
}

fn valid_authority(authority: &str) -> bool {
    !authority.is_empty()
        && authority
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-:[]".contains(&byte))
}

fn path_segment(segment: &str) -> Result<String> {
    if let Some(name) = segment.strip_prefix(':') {
        return path_parameter(name);
    }
    if !valid_literal_segment(segment) {
        return Err(UNSUPPORTED_URL);
    }
    Ok(segment.to_owned())
}

fn valid_literal_segment(segment: &str) -> bool {
    !matches!(segment, "." | "..")
        && !segment.contains(['{', '}', '%', '\\'])
        && !segment.chars().any(|ch| ch.is_control())
}

fn path_parameter(name: &str) -> Result<String> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    {
        return Err("Invalid Postman path parameter");
    }
    Ok(format!("{{{name}}}"))
}

type QueryPair = (String, Option<String>);

fn structured_query(query: &Value) -> Result<Vec<QueryPair>> {
    query
        .as_array()
        .ok_or("Invalid Postman query")?
        .iter()
        .filter(|entry| entry["disabled"] != true)
        .map(query_parameter)
        .collect()
}

fn query_parameter(entry: &Value) -> Result<QueryPair> {
    let key = entry["key"].as_str().ok_or("Invalid Postman query")?;
    let value = match &entry["value"] {
        Value::Null => None,
        Value::String(text) => Some(text.as_str()),
        _ => return Err("Invalid Postman query"),
    };
    checked_query_pair(key, value)
}

fn raw_query_pairs(raw: &str) -> Result<Vec<QueryPair>> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    if raw.contains(['%', '+']) {
        return Err("Unsupported encoded Postman query");
    }
    raw.split('&')
        .map(|part| match part.split_once('=') {
            Some((key, value)) => checked_query_pair(key, Some(value)),
            None => checked_query_pair(part, None),
        })
        .collect()
}

fn checked_query_pair(key: &str, value: Option<&str>) -> Result<QueryPair> {
    if key.is_empty() || invalid_query_text(key) || value.is_some_and(invalid_query_text) {
        return Err("Unsupported Postman query template");
    }
    Ok((key.to_owned(), value.map(str::to_owned)))
}

fn invalid_query_text(text: &str) -> bool {
    text.contains(['{', '}']) || text.chars().any(|ch| ch.is_control())
}

#[cfg(test)]
#[path = "postman_url_tests.rs"]
mod tests;
