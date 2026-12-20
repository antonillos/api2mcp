use serde_json::Value;
use std::path::Path;

#[cfg(test)]
#[path = "definition_tests.rs"]
mod tests;

pub(crate) fn parse_definition(path: &Path, bytes: &[u8]) -> Result<Value, String> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        let doc = serde_json::from_slice(bytes).map_err(|error| {
            let message = if error.is_data() {
                "JSON definition conversion failed"
            } else {
                "Invalid JSON syntax in definition"
            };
            let line = error.line();
            positioned(
                message,
                (line != 0).then_some((line as u64, error.column() as u64)),
            )
        })?;
        return super::int64_bounds::sanitize(doc, Default::default());
    }
    parse_yaml(bytes)
}

fn parse_yaml(bytes: &[u8]) -> Result<Value, String> {
    match serde_yaml_ng::from_slice(bytes) {
        Ok(doc) => {
            if !super::int64_bounds::has_omissions(&doc)? {
                return Ok(doc);
            }
        }
        Err(error) if !is_yaml_integer_overflow(error.original_error()) => {
            return Err(yaml_diagnostic(error));
        }
        Err(_) => {}
    }
    let (doc, positions) = super::definition_yaml::parse(bytes).map_err(yaml_diagnostic)?;
    super::int64_bounds::sanitize(doc, positions)
}

fn yaml_diagnostic(error: serde_yaml_ng::Error) -> String {
    let position = error.location().map(|loc| (loc.line(), loc.column()));
    positioned(yaml_message(error.original_error()), position)
}

fn is_yaml_integer_overflow(error: &serde_yaml_ng::Error) -> bool {
    matches!(error, serde_yaml_ng::Error::Message { msg, .. } if msg == "JSON number out of range")
}

pub(super) fn positioned(message: &str, position: Option<(u64, u64)>) -> String {
    // Do not render parser errors: they can include document values and source snippets.
    match position {
        Some((line, column)) => format!("{message} at line {line}, column {column}"),
        None => message.to_owned(),
    }
}

fn yaml_message(error: &serde_yaml_ng::Error) -> &'static str {
    use serde_yaml_ng::Error;
    match error {
        Error::ExternalMessage { .. }
        | Error::Eof { .. }
        | Error::IndentationError { .. }
        | Error::InvalidUtf8Input => "Invalid YAML syntax in definition",
        _ if is_yaml_integer_overflow(error) => {
            "YAML integer is outside the supported numeric range"
        }
        _ => "YAML definition conversion failed",
    }
}
