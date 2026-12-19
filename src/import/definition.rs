use serde_json::Value;
use std::path::Path;

pub(crate) fn parse_definition(path: &Path, bytes: &[u8]) -> Result<Value, String> {
    let doc = parse_value(path, bytes)?;
    super::int64_bounds::validate(&doc)?;
    Ok(doc)
}

fn parse_value(path: &Path, bytes: &[u8]) -> Result<Value, String> {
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
            let line = error.line();
            positioned(
                message,
                (line != 0).then_some((line as u64, error.column() as u64)),
            )
        });
    }
    serde_yaml_ng::from_slice(bytes).map_err(|error| {
        let position = error.location().map(|loc| (loc.line(), loc.column()));
        positioned(yaml_message(error.original_error()), position)
    })
}

fn positioned(message: &'static str, position: Option<(u64, u64)>) -> String {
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
        Error::Message { msg, .. } if msg == "JSON number out of range" => {
            "YAML integer is outside the supported numeric range"
        }
        _ => "YAML definition conversion failed",
    }
}
