use super::Result;
use serde_json::Value;
use std::path::Path;

pub(crate) fn parse_definition(path: &Path, bytes: &[u8]) -> Result<Value> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        return serde_json::from_slice(bytes).map_err(|error| {
            let message = if error.is_data() {
                "JSON definition conversion failed"
            } else {
                "Invalid JSON syntax in definition"
            };
            positioned(message, Some((error.line() as u64, error.column() as u64)))
        });
    }
    serde_yaml_ng::from_slice(bytes).map_err(|error| {
        let position = error.location().map(|loc| (loc.line(), loc.column()));
        positioned(yaml_message(error.original_error()), position)
    })
}

fn positioned(message: &'static str, position: Option<(u64, u64)>) -> &'static str {
    // Do not render parser errors: they can include document values and source snippets.
    if let Some((line, column)) = position {
        eprintln!("{message} at line {line}, column {column}");
    }
    message
}

fn yaml_message(error: &serde_yaml_ng::Error) -> &'static str {
    use serde_yaml_ng::Error;
    match error {
        Error::ExternalMessage { .. }
        | Error::Eof { .. }
        | Error::IndentationError { .. }
        | Error::InvalidUtf8Input => "Invalid YAML syntax in definition",
        _ => "YAML definition conversion failed",
    }
}
