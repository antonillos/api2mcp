use std::{
    fs,
    io::Write,
    ops::Range,
    path::{Path, PathBuf},
};

use jsonc_parser::{
    CollectOptions, ParseOptions,
    ast::{Object, ObjectProp, StringLit, Value},
};

use super::{OpenCodeFile, RegistrationMode};

const INVALID: &str = "Invalid OpenCode configuration";
const CONFLICT: &str = "Conflicting OpenCode registration";
const AMBIGUOUS: &str = "OpenCode registration exists in both global configuration files";
const MISSING: &str = "OpenCode registration does not exist";
const CHANGED: &str = "OpenCode configuration changed while registering";

#[cfg(test)]
mod tests;

const LOCK_NAME: &str = ".api2mcp-install.lock";
const LOCK_ERROR: &str = "Cannot lock OpenCode configuration directory";

pub(super) fn install(dir: &Path, name: &str, snippet: &str) -> Result<(), &'static str> {
    register_before_publish(dir, name, snippet, RegistrationMode::Install, || {})
}

pub(super) fn install_selected(
    dir: &Path,
    name: &str,
    snippet: &str,
    choice: OpenCodeFile,
) -> Result<(), &'static str> {
    register_selected_before_publish(dir, name, snippet, choice, RegistrationMode::Install, || {})
}

fn register_selected_before_publish(
    dir: &Path,
    name: &str,
    snippet: &str,
    choice: OpenCodeFile,
    mode: RegistrationMode,
    before_publish: impl FnOnce(),
) -> Result<(), &'static str> {
    let (dir, lock) = resolve_and_lock(dir)?;
    let (plain, commented) = read_global_configs(&dir)?;
    let jsonc = choice == OpenCodeFile::Jsonc;
    let (selected, sibling) = if jsonc {
        (&commented, &plain)
    } else {
        (&plain, &commented)
    };
    let (original, output) = selected.prepare_registration(sibling, name, snippet, mode, jsonc)?;
    if let Some(output) = output {
        before_publish();
        persist(&dir, &selected.path, Some(original), &output, || {
            validate_global_snapshots(&dir, &lock, selected, sibling)
        })?;
    }
    println!("Registered {name} in {}", selected.path.display());
    Ok(())
}

pub(super) fn update(dir: &Path, name: &str, snippet: &str) -> Result<(), &'static str> {
    register_before_publish(dir, name, snippet, RegistrationMode::Update, || {})
}

pub(super) fn update_selected(
    dir: &Path,
    name: &str,
    snippet: &str,
    choice: OpenCodeFile,
) -> Result<(), &'static str> {
    register_selected_before_publish(dir, name, snippet, choice, RegistrationMode::Update, || {})
}

pub(super) fn remove(dir: &Path, name: &str) -> Result<(), &'static str> {
    remove_before_publish(dir, name, || {})
}

fn remove_before_publish(
    dir: &Path,
    name: &str,
    before_publish: impl FnOnce(),
) -> Result<(), &'static str> {
    let dir = resolve_existing_directory(dir)?;
    let lock = lock_directory(&dir)?;
    let (plain, commented) = read_global_configs(&dir)?;
    let (path, original, removal) = select_removal(&plain, &commented, name)?;
    let output = removal.apply(&original.0)?;
    before_publish();
    persist(&dir, path, Some(original), &output, || {
        validate_global_snapshots(&dir, &lock, &plain, &commented)
    })?;
    println!("Removed {name} from {}", path.display());
    Ok(())
}

fn validate_global_snapshots(
    dir: &Path,
    lock: &fs::File,
    first: &ConfigSnapshot,
    second: &ConfigSnapshot,
) -> Result<(), &'static str> {
    validate_lock(dir, lock)?;
    first.revalidate()?;
    second.revalidate()
}

fn read_global_configs(dir: &Path) -> Result<(ConfigSnapshot, ConfigSnapshot), &'static str> {
    Ok((
        ConfigSnapshot::read(dir.join("opencode.json"))?,
        ConfigSnapshot::read(dir.join("opencode.jsonc"))?,
    ))
}

fn resolve_existing_directory(dir: &Path) -> Result<PathBuf, &'static str> {
    if metadata(dir)?.is_none() {
        return Err(MISSING);
    }
    resolve_directory(dir)
}

type Snapshot = (String, fs::Permissions);

struct ConfigSnapshot {
    path: PathBuf,
    original: Option<Snapshot>,
}

impl ConfigSnapshot {
    fn read(path: PathBuf) -> Result<Self, &'static str> {
        let original = snapshot(&path)?;
        Ok(Self { path, original })
    }

    fn revalidate(&self) -> Result<(), &'static str> {
        if snapshot(&self.path)? != self.original {
            return Err(CHANGED);
        }
        Ok(())
    }

    fn prepare_registration(
        &self,
        sibling: &Self,
        name: &str,
        snippet: &str,
        mode: RegistrationMode,
        jsonc: bool,
    ) -> Result<(&Snapshot, Option<String>), &'static str> {
        let original = self
            .original
            .as_ref()
            .ok_or("Selected OpenCode configuration file does not exist")?;
        if sibling.locate(name, !jsonc)?.is_some() {
            return Err(
                "OpenCode registration name already exists in the other global configuration file",
            );
        }
        let output = registration_output(Some(original), name, snippet, mode, jsonc)?;
        Ok((original, output))
    }

    fn locate(&self, name: &str, jsonc: bool) -> Result<Option<RemovalTarget<'_>>, &'static str> {
        let Some(original) = &self.original else {
            return Ok(None);
        };
        Ok(locate_registration(&original.0, name, jsonc)?
            .map(|removal| (self.path.as_path(), original, removal)))
    }
}

type RemovalTarget<'a> = (&'a Path, &'a Snapshot, Removal);

fn select_removal<'a>(
    plain: &'a ConfigSnapshot,
    commented: &'a ConfigSnapshot,
    name: &str,
) -> Result<RemovalTarget<'a>, &'static str> {
    match (plain.locate(name, false)?, commented.locate(name, true)?) {
        (Some(_), Some(_)) => Err(AMBIGUOUS),
        (None, None) => Err(MISSING),
        (Some(target), None) | (None, Some(target)) => Ok(target),
    }
}

fn register_before_publish(
    dir: &Path,
    name: &str,
    snippet: &str,
    mode: RegistrationMode,
    before_publish: impl FnOnce(),
) -> Result<(), &'static str> {
    let (dir, lock) = resolve_and_lock(dir)?;
    let path = select(&dir)?;
    let original = snapshot(&path)?;
    let jsonc = path
        .extension()
        .is_some_and(|extension| extension == "jsonc");
    let output = registration_output(original.as_ref(), name, snippet, mode, jsonc)?;
    if let Some(output) = output {
        before_publish();
        persist(&dir, &path, original.as_ref(), &output, || {
            validate_publication(&dir, &lock, &path, original.as_ref())
        })?;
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
            RegistrationMode::Install | RegistrationMode::InstallSelected(_) => {
                Ok(Some(format!("{snippet}\n")))
            }
            RegistrationMode::Update | RegistrationMode::UpdateSelected(_) => Err(MISSING),
        };
    };
    merge(&file.0, name, &command["mcp"]["servers"][name], mode, jsonc)
}

fn resolve_and_lock(dir: &Path) -> Result<(PathBuf, fs::File), &'static str> {
    let dir = resolve_directory(dir)?;
    let lock = lock_directory(&dir)?;
    Ok((dir, lock))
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
    path: &Path,
    original: Option<&(String, fs::Permissions)>,
    output: &str,
    revalidate: impl FnOnce() -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    const WRITE: &str = "Cannot write OpenCode configuration";
    validate_directory(dir)?;
    let temp = prepare_temp(dir, original, output)?;
    revalidate()?;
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
    Ok(named_property(object, name)?.map(|prop| &prop.value))
}

fn named_property<'a, 'text>(
    object: &'a Object<'text>,
    name: &str,
) -> Result<Option<&'a ObjectProp<'text>>, &'static str> {
    let mut matches = object
        .properties
        .iter()
        .filter(|prop| prop.name.as_str() == name);
    let first = matches.next();
    if matches.next().is_some() {
        return Err("Duplicate OpenCode configuration key");
    }
    Ok(first)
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
        RegistrationMode::Install | RegistrationMode::InstallSelected(_) => {
            Ok(Some(insert(text, object, key, value)))
        }
        RegistrationMode::Update | RegistrationMode::UpdateSelected(_) => Err(MISSING),
    }
}

fn merge(
    text: &str,
    name: &str,
    entry: &serde_json::Value,
    mode: RegistrationMode,
    jsonc: bool,
) -> Result<Option<String>, &'static str> {
    let parsed = parse(text, jsonc)?;
    let root = object(&parsed)?;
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

fn parse(text: &str, jsonc: bool) -> Result<Value<'_>, &'static str> {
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
    jsonc_parser::parse_to_ast(text, &CollectOptions::default(), &options)
        .map_err(|_| INVALID)?
        .value
        .ok_or(INVALID)
}

struct Removal {
    entry: Range<usize>,
    comma: Option<usize>,
    ownership: Result<(), &'static str>,
}

impl Removal {
    fn apply(self, text: &str) -> Result<String, &'static str> {
        self.ownership?;
        let mut output = text.to_owned();
        let start = self.entry.start;
        if let Some(comma) = self.comma.filter(|comma| *comma >= start) {
            output.remove(comma);
        }
        output.replace_range(self.entry, "");
        if let Some(comma) = self.comma.filter(|comma| *comma < start) {
            output.remove(comma);
        }
        Ok(output)
    }
}

fn locate_registration(
    text: &str,
    name: &str,
    jsonc: bool,
) -> Result<Option<Removal>, &'static str> {
    let root = parse(text, jsonc)?;
    let Some(mcp) = property(object(&root)?, "mcp")? else {
        return Ok(None);
    };
    let Some(servers) = property(object(mcp)?, "servers")? else {
        return Ok(None);
    };
    let servers = object(servers)?;
    let Some(entry) = named_property(servers, name)? else {
        return Ok(None);
    };
    let ownership = object(&entry.value)
        .map_err(|_| CONFLICT)
        .and_then(command_paths)
        .and_then(|[exe, _]| is_api2mcp(&exe.value).then_some(()).ok_or(CONFLICT));
    Ok(Some(Removal {
        entry: entry.range.start..entry.range.end,
        comma: separator_for_entry(text, servers, entry),
        ownership,
    }))
}

fn separator_for_entry(text: &str, servers: &Object<'_>, entry: &ObjectProp<'_>) -> Option<usize> {
    let index = servers
        .properties
        .partition_point(|prop| prop.range.start < entry.range.start);
    let end = servers
        .properties
        .get(index + 1)
        .map_or(servers.range.end - 1, |prop| prop.range.start);
    separator(text, entry.range.end..end).or_else(|| {
        let previous = servers.properties.get(index.checked_sub(1)?)?;
        separator(text, previous.range.end..entry.range.start)
    })
}

fn separator(text: &str, range: Range<usize>) -> Option<usize> {
    let mut gap = &text[range.clone()];
    loop {
        gap = gap.trim_start();
        if let Some(comment) = gap.strip_prefix("//") {
            gap = comment.split_once(['\r', '\n'])?.1;
        } else if let Some(comment) = gap.strip_prefix("/*") {
            gap = comment.split_once("*/")?.1;
        } else {
            return gap.starts_with(',').then(|| range.end - gap.len());
        }
    }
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
    update_registration(text, object(server)?, entry, mode)
}

fn insert(text: &str, object: &Object<'_>, key: &str, value: &serde_json::Value) -> String {
    let (range, properties) = insertion(object, &format!("{}: {value}", serde_json::json!(key)));
    let mut output = text.to_owned();
    output.replace_range(range, &properties);
    output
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

fn update_registration(
    text: &str,
    server: &Object<'_>,
    desired: &serde_json::Value,
    mode: RegistrationMode,
) -> Result<Option<String>, &'static str> {
    let [exe, config] = command_paths(server)?;
    let mut edits = command_edits(exe, config, &desired["command"]);
    if !edits.is_empty() && (mode != RegistrationMode::Update || !is_api2mcp(&exe.value)) {
        return Err(CONFLICT);
    }
    if let Some(environment) = desired["environment"].as_object()
        && let Some(edit) = environment_edit(server, environment)?
    {
        edits.push(edit);
    }
    Ok(apply_edits(text, edits))
}

type TextEdit = (Range<usize>, String);

fn command_edits(
    exe: &StringLit<'_>,
    config: &StringLit<'_>,
    desired: &serde_json::Value,
) -> Vec<TextEdit> {
    [(exe, &desired[0]), (config, &desired[3])]
        .into_iter()
        .filter(|(current, replacement)| replacement.as_str() != Some(current.value.as_ref()))
        .map(|(current, replacement)| {
            (
                current.range.start..current.range.end,
                replacement.to_string(),
            )
        })
        .collect()
}

fn environment_edit(
    server: &Object<'_>,
    desired: &serde_json::Map<String, serde_json::Value>,
) -> Result<Option<TextEdit>, &'static str> {
    let Some(value) = property(server, "environment")? else {
        return Ok(Some(insertion(
            server,
            &format!(
                r#""environment": {}"#,
                serde_json::Value::Object(desired.clone())
            ),
        )));
    };
    let environment = object(value).map_err(|_| ENVIRONMENT_CONFLICT)?;
    let missing = missing_environment_entries(environment, desired)?;
    Ok((!missing.is_empty()).then(|| insertion(environment, &missing.join(", "))))
}

const ENVIRONMENT_CONFLICT: &str = "Conflicting OpenCode environment mapping";

fn missing_environment_entries(
    environment: &Object<'_>,
    desired: &serde_json::Map<String, serde_json::Value>,
) -> Result<Vec<String>, &'static str> {
    let mut missing = Vec::new();
    for (name, value) in desired {
        match property(environment, name)? {
            None => missing.push(format!("{}: {value}", serde_json::json!(name))),
            Some(current) => check_existing_environment(name, value, current)?,
        }
    }
    Ok(missing)
}

fn check_existing_environment(
    name: &str,
    desired: &serde_json::Value,
    current: &Value<'_>,
) -> Result<(), &'static str> {
    if desired.as_str() == Some(&format!("{{env:{name}}}"))
        || matches!(current, Value::StringLit(value) if desired.as_str() == Some(value.value.as_ref()))
    {
        return Ok(());
    }
    Err(ENVIRONMENT_CONFLICT)
}

fn insertion(object: &Object<'_>, properties: &str) -> TextEdit {
    let at = object.range.start + 1;
    let comma = if object.properties.is_empty() {
        ""
    } else {
        ","
    };
    (at..at, format!("{properties}{comma}"))
}

fn apply_edits(text: &str, mut edits: Vec<TextEdit>) -> Option<String> {
    if edits.is_empty() {
        return None;
    }
    let mut output = text.to_owned();
    edits.sort_unstable_by_key(|(range, _)| std::cmp::Reverse(range.start));
    for (range, value) in edits {
        output.replace_range(range, &value);
    }
    Some(output)
}

fn is_api2mcp(exe: &str) -> bool {
    matches!(
        Path::new(exe).file_name().and_then(|name| name.to_str()),
        Some("api2mcp" | "api2mcp.exe")
    )
}
