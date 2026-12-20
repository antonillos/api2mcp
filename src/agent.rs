use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
};

mod opencode;

#[derive(clap::Subcommand)]
pub enum Action {
    /// Create or idempotently register a catalog with the selected client
    Install {
        #[arg(value_enum)]
        client: Client,
        /// Existing catalog to serve
        #[arg(long)]
        config: PathBuf,
        /// MCP registration name
        #[arg(long, default_value = "api2mcp")]
        name: String,
        /// Print registration without changing client configuration
        #[arg(long)]
        print: bool,
        /// Write to this existing global OpenCode configuration file
        #[arg(long, value_enum, conflicts_with = "print")]
        opencode_file: Option<OpenCodeFile>,
        /// Read a catalog credential from another OpenCode environment variable
        #[arg(long, value_name = "CATALOG_VAR=OPENCODE_VAR")]
        env_alias: Vec<EnvAlias>,
    },
    /// Update an existing local api2mcp OpenCode registration
    Update {
        #[arg(value_enum)]
        client: Client,
        /// Existing catalog to serve
        #[arg(long)]
        config: PathBuf,
        /// MCP registration name
        #[arg(long, default_value = "api2mcp")]
        name: String,
        /// Write to this existing global OpenCode configuration file
        #[arg(long, value_enum)]
        opencode_file: Option<OpenCodeFile>,
    },
    /// Remove an existing local api2mcp OpenCode registration
    Remove {
        #[arg(value_enum)]
        client: Client,
        /// MCP registration name
        #[arg(long)]
        name: String,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Client {
    Codex,
    Opencode,
}

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum OpenCodeFile {
    Json,
    Jsonc,
}

#[derive(Clone)]
pub struct EnvAlias {
    catalog_var: String,
    opencode_var: String,
}

impl std::str::FromStr for EnvAlias {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (catalog_var, opencode_var) = value
            .split_once('=')
            .ok_or("Expected CATALOG_VAR=OPENCODE_VAR")?;
        let catalog_var = alias_variable(catalog_var)?;
        let opencode_var = alias_variable(opencode_var)?;
        if catalog_var == opencode_var {
            return Err("--env-alias requires different catalog and OpenCode variables");
        }
        Ok(Self {
            catalog_var,
            opencode_var,
        })
    }
}

fn alias_variable(name: &str) -> Result<String, &'static str> {
    if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return Err("Invalid environment variable name in --env-alias");
    }
    Ok(name.to_owned())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RegistrationMode {
    Install,
    InstallSelected(OpenCodeFile),
    Update,
    UpdateSelected(OpenCodeFile),
}

pub fn run(action: Action) -> Result<(), &'static str> {
    match action {
        Action::Install {
            client,
            config,
            name,
            print,
            opencode_file,
            env_alias,
        } => install(client, config, &name, print, opencode_file, &env_alias),
        Action::Update {
            client: Client::Codex,
            ..
        } => Err("Update is supported only for OpenCode"),
        Action::Update {
            client: Client::Opencode,
            config,
            name,
            opencode_file,
        } => register(
            Client::Opencode,
            config,
            &name,
            false,
            opencode_file.map_or(RegistrationMode::Update, RegistrationMode::UpdateSelected),
            &[],
        ),
        Action::Remove {
            client: Client::Codex,
            ..
        } => Err("Remove is supported only for OpenCode"),
        Action::Remove {
            client: Client::Opencode,
            name,
        } => remove_opencode(&name),
    }
}

fn install(
    client: Client,
    config: PathBuf,
    name: &str,
    print: bool,
    choice: Option<OpenCodeFile>,
    env_aliases: &[EnvAlias],
) -> Result<(), &'static str> {
    if matches!(client, Client::Codex) && !env_aliases.is_empty() {
        return Err("--env-alias is supported only for OpenCode");
    }
    let mode = match (client, choice) {
        (Client::Codex, Some(_)) => return Err("--opencode-file is supported only for OpenCode"),
        (Client::Opencode, Some(file)) => RegistrationMode::InstallSelected(file),
        (_, None) => RegistrationMode::Install,
    };
    register(client, config, name, print, mode, env_aliases)
}

fn remove_opencode(name: &str) -> Result<(), &'static str> {
    validate_name(name)?;
    opencode::remove(&config_path(Client::Opencode)?, name)
}

fn register(
    client: Client,
    config: PathBuf,
    name: &str,
    print: bool,
    mode: RegistrationMode,
    env_aliases: &[EnvAlias],
) -> Result<(), &'static str> {
    let catalog = validate_catalog(name, config)?;
    let executable = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map_err(|_| "Cannot resolve executable")?;
    let snippet = registration(client, name, &executable, &catalog, env_aliases)?;
    publish_registration(client, name, &snippet, print, mode)
}

fn publish_registration(
    client: Client,
    name: &str,
    snippet: &str,
    print: bool,
    mode: RegistrationMode,
) -> Result<(), &'static str> {
    if print {
        println!("{snippet}");
        return Ok(());
    }
    let path = config_path(client)?;
    if matches!(client, Client::Opencode) {
        return publish_opencode(&path, name, snippet, mode);
    }
    match mode {
        RegistrationMode::Install => install_config(&path, name, snippet),
        RegistrationMode::InstallSelected(_) => {
            Err("--opencode-file is supported only for OpenCode")
        }
        RegistrationMode::Update | RegistrationMode::UpdateSelected(_) => {
            Err("Update is supported only for OpenCode")
        }
    }
}

fn publish_opencode(
    path: &Path,
    name: &str,
    snippet: &str,
    mode: RegistrationMode,
) -> Result<(), &'static str> {
    match mode {
        RegistrationMode::Install => opencode::install(path, name, snippet),
        RegistrationMode::InstallSelected(file) => {
            opencode::install_selected(path, name, snippet, file)
        }
        RegistrationMode::Update => opencode::update(path, name, snippet),
        RegistrationMode::UpdateSelected(file) => {
            opencode::update_selected(path, name, snippet, file)
        }
    }
}

fn install_config(path: &Path, name: &str, snippet: &str) -> Result<(), &'static str> {
    match create_config(path, snippet) {
        Ok(()) => {
            println!("Registered {name} in {}", path.display());
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            eprintln!(
                "Client configuration already exists at {}. Add this registration manually:\n{snippet}",
                path.display()
            );
            Err("Existing client configuration was not changed")
        }
        Err(_) => Err("Cannot create client configuration"),
    }
}

fn validate_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    {
        return Err("Invalid MCP registration name");
    }
    Ok(())
}

fn validate_catalog(name: &str, config: PathBuf) -> Result<PathBuf, &'static str> {
    validate_name(name)?;
    let catalog = config
        .canonicalize()
        .map_err(|_| "Cannot resolve catalog")?;
    if !catalog.is_file() {
        return Err("Catalog must be a file");
    }
    Ok(catalog)
}

fn registration(
    client: Client,
    name: &str,
    executable: &Path,
    catalog: &Path,
    env_aliases: &[EnvAlias],
) -> Result<String, &'static str> {
    let exe = executable.to_str().ok_or("Invalid executable path")?;
    let catalog_path = catalog.to_str().ok_or("Invalid catalog path")?;
    match client {
        Client::Codex => codex_registration(name, exe, catalog_path),
        Client::Opencode => opencode_registration(name, exe, catalog_path, catalog, env_aliases),
    }
}

fn opencode_registration(
    name: &str,
    exe: &str,
    catalog_path: &str,
    catalog: &Path,
    env_aliases: &[EnvAlias],
) -> Result<String, &'static str> {
    if [exe, catalog_path]
        .iter()
        .any(|path| path.contains("{env:") || path.contains("{file:"))
    {
        return Err("OpenCode paths contain reserved template syntax");
    }
    let mut entry =
        serde_json::json!({"type":"local", "command":[exe,"serve","--config",catalog_path]});
    let environment = opencode_environment(catalog, env_aliases)?;
    if !environment.is_empty() {
        entry["environment"] = serde_json::Value::Object(environment);
    }
    serde_json::to_string_pretty(&serde_json::json!({"mcp":{"servers":{name:entry}}}))
        .map_err(|_| "Cannot serialize registration")
}

fn opencode_environment(
    catalog: &Path,
    env_aliases: &[EnvAlias],
) -> Result<serde_json::Map<String, serde_json::Value>, &'static str> {
    let names = crate::catalog::registration_token_envs(catalog)?;
    let mut aliases = BTreeMap::new();
    for alias in env_aliases {
        if !names.contains(&alias.catalog_var) {
            return Err("--env-alias target is not a catalog credential variable");
        }
        if aliases
            .insert(alias.catalog_var.as_str(), alias.opencode_var.as_str())
            .is_some()
        {
            return Err("Duplicate --env-alias target");
        }
    }
    Ok(names
        .into_iter()
        .map(|name| {
            let source = aliases.get(name.as_str()).copied().unwrap_or(&name);
            let reference = serde_json::json!(format!("{{env:{source}}}"));
            (name, reference)
        })
        .collect())
}

fn config_path(client: Client) -> Result<PathBuf, &'static str> {
    let home = || {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .ok_or("Cannot find home directory")
    };
    match client {
        Client::Codex => Ok(std::env::var_os("CODEX_HOME")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .map(Ok)
            .unwrap_or_else(|| home().map(|p| p.join(".codex")))?
            .join("config.toml")),
        Client::Opencode => {
            let dir = std::env::var_os("XDG_CONFIG_HOME")
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
                .map(Ok)
                .unwrap_or_else(|| home().map(|p| p.join(".config")))?
                .join("opencode");
            Ok(dir)
        }
    }
}

fn create_config(path: &Path, contents: &str) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("Invalid configuration directory"))?;
    std::fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(contents.as_bytes())?;
    temp.persist_noclobber(path).map_err(|error| error.error)?;
    Ok(())
}

fn codex_registration(name: &str, exe: &str, catalog: &str) -> Result<String, &'static str> {
    if exe.contains(char::from(127)) || catalog.contains(char::from(127)) {
        return Err("Invalid TOML path");
    }
    Ok(format!(
        "[mcp_servers.{name}]\ncommand = {}\nargs = [\"serve\", \"--config\", {}]\n",
        serde_json::json!(exe),
        serde_json::json!(catalog)
    ))
}
