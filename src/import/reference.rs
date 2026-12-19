use super::Result;
use serde_json::Value;
use std::collections::HashSet;

pub(super) fn resolve<'a>(root: &'a Value, mut value: &'a Value) -> Result<&'a Value> {
    let mut visited = HashSet::new();
    while let Some(reference) = value.get("$ref") {
        if !visited.insert(std::ptr::from_ref(value)) {
            return Err("Cyclic OpenAPI $ref");
        }
        value = target(root, reference)?;
    }
    if !visited.is_empty() && !value.is_object() {
        return Err("Invalid OpenAPI $ref target: expected an object");
    }
    Ok(value)
}

pub(super) fn target<'a>(root: &'a Value, reference: &Value) -> Result<&'a Value> {
    let reference = reference
        .as_str()
        .ok_or("Invalid OpenAPI $ref: expected a string")?;
    let fragment = reference
        .strip_prefix('#')
        .ok_or("External OpenAPI $ref is not supported")?;
    let pointer = decode_fragment(fragment).ok_or("Invalid OpenAPI $ref fragment encoding")?;
    if !valid_pointer(&pointer) {
        return Err("Invalid OpenAPI $ref: expected a local JSON Pointer");
    }
    root.pointer(&pointer)
        .ok_or("Unresolved OpenAPI $ref: JSON Pointer target not found")
}

fn valid_pointer(pointer: &str) -> bool {
    if !pointer.is_empty() && !pointer.starts_with('/') {
        return false;
    }
    let mut bytes = pointer.bytes();
    while bytes.any(|byte| byte == b'~') {
        if !matches!(bytes.next(), Some(b'0' | b'1')) {
            return false;
        }
    }
    true
}

fn decode_fragment(fragment: &str) -> Option<String> {
    let mut bytes = fragment.bytes();
    let mut decoded = Vec::with_capacity(fragment.len());
    while let Some(byte) = bytes.next() {
        decoded.push(if byte == b'%' {
            hex(bytes.next()?)? * 16 + hex(bytes.next()?)?
        } else {
            byte
        });
    }
    String::from_utf8(decoded).ok()
}

fn hex(byte: u8) -> Option<u8> {
    (byte as char).to_digit(16).map(|digit| digit as u8)
}
