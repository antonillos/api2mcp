use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use jsonc_parser::{
    CollectOptions, ParseOptions,
    ast::{Object, StringLit, Value},
};

use super::RegistrationMode;

const INVALID: &str = "Invalid OpenCode configuration";
const CONFLICT: &str = "Conflicting OpenCode registration";
const MISSING: &str = "OpenCode registration does not exist";
const CHANGED: &str = "OpenCode configuration changed while registering";

#[cfg(test)]
mod tests;

const LOCK_NAME: &str = ".api2mcp-install.lock";
const LOCK_ERROR: &str = "Cannot lock OpenCode configuration directory";

pub(super) fn install(dir: &Path, name: &str, snippet: &str) -> Result<(), &'static str> {
    register_before_publish(dir, name, snippet, RegistrationMode::Install, || {})
}

pub(super) fn update(dir: &Path, name: &str, snippet: &str) -> Result<(), &'static str> {
    register_before_publish(dir, name, snippet, RegistrationMode::Update, || {})
}

fn register_before_publish(
    dir: &Path,
    name: &str,
    snippet: &str,
    mode: RegistrationMode,
    before_publish: impl FnOnce(),
) -> Result<(), &'static str> {
    let dir = resolve_directory(dir)?;
    let lock = lock_directory(&dir)?;
    let path = select(&dir)?;
    let original = snapshot(&path)?;
    let jsonc = path
        .extension()
        .is_some_and(|extension| extension == "jsonc");
    let output = registration_output(original.as_ref(), name, snippet, mode, jsonc)?;
    if let Some(output) = output {
        before_publish();
        persist(&dir, &lock, &path, original.as_ref(), &output)?;
    }
    println!("Registered {name} in {}", path.display());
    Ok(())
}

fn registration_output(
    original: Option<&(String, fs::Permissions)>,
    name: &str,
    snippet: &str,
    mode: RegistrationMode,
    jsonc: bool,
) -> Result<Option<String>, &'static str> {
    let command: serde_json::Value = serde_json::from_str(snippet).map_err(|_| INVALID)?;
    let Some(file) = original else {
        return match mode {
            RegistrationMode::Install => Ok(Some(format!("{snippet}\n"))),
            RegistrationMode::Update => Err(MISSING),
        };
    };
    merge(&file.0, name, &command["mcp"]["servers"][name], mode, jsonc)
}

fn resolve_directory(dir: &Path) -> Result<PathBuf, &'static str> {
    let parent = dir.parent().ok_or(LOCK_ERROR)?;
    let leaf = dir.file_name().ok_or(LOCK_ERROR)?;
    fs::create_dir_all(parent).map_err(|_| LOCK_ERROR)?;
    let dir = parent.canonicalize().map_err(|_| LOCK_ERROR)?.join(leaf);
    validate_directory(&dir)?;
    fs::create_dir_all(&dir).map_err(|_| LOCK_ERROR)?;
    validate_directory(&dir)?;
    Ok(dir)
}

fn validate_directory(dir: &Path) -> Result<(), &'static str> {
    if let Some(meta) = metadata(dir)?
        && (!meta.is_dir() || dir.canonicalize().map_err(|_| CHANGED)? != dir)
    {
        return Err("OpenCode configuration directory is not a canonical directory");
    }
    Ok(())
}

fn lock_directory(dir: &Path) -> Result<fs::File, &'static str> {
    let path = dir.join(LOCK_NAME);
    if let Some(info) = metadata(&path)?
        && !info.is_file()
    {
        return Err(LOCK_ERROR);
    }
    // Keep the lock file so all installers contend on the same file identity.
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|_| LOCK_ERROR)?;
    file.lock().map_err(|_| LOCK_ERROR)?;
    validate_lock(dir, &file)?;
    Ok(file)
}

fn validate_lock(dir: &Path, lock: &fs::File) -> Result<(), &'static str> {
    validate_directory(dir)?;
    let path = metadata(&dir.join(LOCK_NAME))?.ok_or(CHANGED)?;
    if !path.is_file() {
        return Err(CHANGED);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let opened = lock.metadata().map_err(|_| CHANGED)?;
        if (opened.dev(), opened.ino()) != (path.dev(), path.ino()) {
            return Err(CHANGED);
        }
    }
    #[cfg(not(unix))]
    let _ = lock;
    Ok(())
}

fn select(dir: &Path) -> Result<PathBuf, &'static str> {
    validate_directory(dir)?;
    let json = dir.join("opencode.json");
    let jsonc = dir.join("opencode.jsonc");
    match (metadata(&json)?.is_some(), metadata(&jsonc)?.is_some()) {
        (true, true) => Err("Both global OpenCode configuration files exist"),
        (false, true) => Ok(jsonc),
        _ => Ok(json),
    }
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>, &'static str> {
    match fs::symlink_metadata(path) {
        Ok(info) => Ok(Some(info)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("Cannot inspect OpenCode configuration"),
    }
}

fn snapshot(path: &Path) -> Result<Option<(String, fs::Permissions)>, &'static str> {
    let Some(info) = metadata(path)? else {
        return Ok(None);
    };
    if !info.is_file() {
        return Err("OpenCode configuration must be a regular file, not a symlink");
    }
    let text = fs::read_to_string(path).map_err(|_| "Cannot read OpenCode configuration")?;
    Ok(Some((text, info.permissions())))
}

fn persist(
    dir: &Path,
    lock: &fs::File,
    path: &Path,
    original: Option<&(String, fs::Permissions)>,
    output: &str,
) -> Result<(), &'static str> {
    const WRITE: &str = "Cannot write OpenCode configuration";
    validate_directory(dir)?;
    let temp = prepare_temp(dir, original, output)?;
    validate_publication(dir, lock, path, original)?;
    if original.is_some() {
        temp.persist(path).map_err(|_| WRITE)?;
    } else {
        temp.persist_noclobber(path).map_err(|_| WRITE)?;
    }
    Ok(())
}

fn validate_publication(
    dir: &Path,
    lock: &fs::File,
    path: &Path,
    original: Option<&(String, fs::Permissions)>,
) -> Result<(), &'static str> {
    // Revalidate just before publishing; replacement is not a compare-and-swap.
    validate_lock(dir, lock)?;
    if select(dir)? != path || snapshot(path)?.as_ref() != original {
        return Err(CHANGED);
    }
    Ok(())
}

fn prepare_temp(
    dir: &Path,
    original: Option<&(String, fs::Permissions)>,
    output: &str,
) -> Result<tempfile::NamedTempFile, &'static str> {
    const WRITE: &str = "Cannot write OpenCode configuration";
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|_| WRITE)?;
    temp.write_all(output.as_bytes()).map_err(|_| WRITE)?;
    if let Some((_, mode)) = original {
        temp.as_file()
            .set_permissions(mode.clone())
            .map_err(|_| WRITE)?;
    }
    temp.as_file().sync_all().map_err(|_| WRITE)?;
    Ok(temp)
}

fn property<'a, 'text>(
    object: &'a Object<'text>,
    name: &str,
) -> Result<Option<&'a Value<'text>>, &'static str> {
    let mut matches = object
        .properties
        .iter()
        .filter(|prop| prop.name.as_str() == name);
    let first = matches.next();
    if matches.next().is_some() {
        return Err("Duplicate OpenCode configuration key");
    }
    Ok(first.map(|prop| &prop.value))
}

fn object<'a, 'text>(value: &'a Value<'text>) -> Result<&'a Object<'text>, &'static str> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(INVALID),
    }
}

fn insert_or_missing(
    text: &str,
    object: &Object<'_>,
    key: &str,
    value: &serde_json::Value,
    mode: RegistrationMode,
) -> Result<Option<String>, &'static str> {
    match mode {
        RegistrationMode::Install => Ok(Some(insert(text, object, key, value))),
        RegistrationMode::Update => Err(MISSING),
    }
}

fn merge(
    text: &str,
    name: &str,
    entry: &serde_json::Value,
    mode: RegistrationMode,
    jsonc: bool,
) -> Result<Option<String>, &'static str> {
    let options = ParseOptions {
        allow_comments: jsonc,
        allow_trailing_commas: jsonc,
        allow_loose_object_property_names: false,
        allow_missing_commas: false,
        allow_single_quoted_strings: false,
        allow_hexadecimal_numbers: false,
        allow_unary_plus_numbers: false,
        allow_bare_decimal_point_numbers: false,
        allow_non_finite_numbers: false,
        allow_extended_string_escapes: false,
    };
    let parsed = jsonc_parser::parse_to_ast(text, &CollectOptions::default(), &options)
        .map_err(|_| INVALID)?;
    let root = object(parsed.value.as_ref().ok_or(INVALID)?)?;
    let Some(mcp) = property(root, "mcp")? else {
        return insert_or_missing(
            text,
            root,
            "mcp",
            &serde_json::json!({"servers": {name: entry}}),
            mode,
        );
    };
    merge_mcp(text, object(mcp)?, name, entry, mode)
}

fn merge_mcp(
    text: &str,
    mcp: &Object<'_>,
    name: &str,
    entry: &serde_json::Value,
    mode: RegistrationMode,
) -> Result<Option<String>, &'static str> {
    let Some(servers) = property(mcp, "servers")? else {
        return insert_or_missing(
            text,
            mcp,
            "servers",
            &serde_json::json!({name: entry}),
            mode,
        );
    };
    let servers = object(servers)?;
    let Some(server) = property(servers, name)? else {
        return insert_or_missing(text, servers, name, entry, mode);
    };
    update_command(text, object(server)?, &entry["command"], mode)
}

fn insert(text: &str, object: &Object<'_>, key: &str, value: &serde_json::Value) -> String {
    let at = object.range.start + 1;
    let comma = if object.properties.is_empty() {
        ""
    } else {
        ","
    };
    format!(
        "{}{}: {value}{comma}{}",
        &text[..at],
        serde_json::json!(key),
        &text[at..]
    )
}

fn command_paths<'a, 'text>(
    server: &'a Object<'text>,
) -> Result<[&'a StringLit<'text>; 2], &'static str> {
    let kind = property(server, "type")?;
    if !matches!(kind, Some(Value::StringLit(kind)) if kind.value == "local") {
        return Err(CONFLICT);
    }
    let Some(Value::Array(command)) = property(server, "command")? else {
        return Err(CONFLICT);
    };
    let [
        Value::StringLit(exe),
        Value::StringLit(serve),
        Value::StringLit(flag),
        Value::StringLit(config),
    ] = command.elements.as_slice()
    else {
        return Err(CONFLICT);
    };
    if serve.value != "serve" || flag.value != "--config" {
        return Err(CONFLICT);
    }
    Ok([exe, config])
}

fn update_command(
    text: &str,
    server: &Object<'_>,
    desired: &serde_json::Value,
    mode: RegistrationMode,
) -> Result<Option<String>, &'static str> {
    let [exe, config] = command_paths(server)?;
    let replacements = [(config, &desired[3]), (exe, &desired[0])];
    if replacements
        .iter()
        .all(|(current, replacement)| replacement.as_str() == Some(current.value.as_ref()))
    {
        return Ok(None);
    }
    if mode != RegistrationMode::Update || !is_api2mcp(&exe.value) {
        return Err(CONFLICT);
    }
    Ok(Some(replace_paths(text, replacements)))
}

fn is_api2mcp(exe: &str) -> bool {
    matches!(
        Path::new(exe).file_name().and_then(|name| name.to_str()),
        Some("api2mcp" | "api2mcp.exe")
    )
}

fn replace_paths(text: &str, replacements: [(&StringLit<'_>, &serde_json::Value); 2]) -> String {
    let mut output = text.to_owned();
    // Work from the end so replacing the catalog path does not shift the executable span.
    for (current, replacement) in replacements {
        if replacement.as_str() != Some(current.value.as_ref()) {
            let range = current.range;
            output.replace_range(range.start..range.end, &replacement.to_string());
        }
    }
    output
}
