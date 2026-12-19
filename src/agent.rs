use std::{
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
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Client {
    Codex,
    Opencode,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RegistrationMode {
    Install,
    Update,
}

pub fn run(action: Action) -> Result<(), &'static str> {
    let (client, config, name, print, mode) = match action {
        Action::Install {
            client,
            config,
            name,
            print,
        } => (client, config, name, print, RegistrationMode::Install),
        Action::Update {
            client,
            config,
            name,
        } => (client, config, name, false, RegistrationMode::Update),
    };
    if mode == RegistrationMode::Update && matches!(client, Client::Codex) {
        return Err("Update is supported only for OpenCode");
    }
    let catalog = validate_catalog(&name, config)?;
    let executable = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map_err(|_| "Cannot resolve executable")?;
    let snippet = registration(client, &name, &executable, &catalog)?;
    publish_registration(client, &name, &snippet, print, mode)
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
    match (client, mode) {
        (Client::Opencode, RegistrationMode::Install) => opencode::install(&path, name, snippet),
        (Client::Opencode, RegistrationMode::Update) => opencode::update(&path, name, snippet),
        (Client::Codex, RegistrationMode::Install) => install_config(&path, name, snippet),
        (Client::Codex, RegistrationMode::Update) => Err("Update is supported only for OpenCode"),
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

fn validate_catalog(name: &str, config: PathBuf) -> Result<PathBuf, &'static str> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    {
        return Err("Invalid MCP registration name");
    }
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
) -> Result<String, &'static str> {
    let exe = executable.to_str().ok_or("Invalid executable path")?;
    let catalog = catalog.to_str().ok_or("Invalid catalog path")?;
    match client {
        Client::Codex => codex_registration(name, exe, catalog),
        Client::Opencode => {
            if [exe, catalog]
                .iter()
                .any(|path| path.contains("{env:") || path.contains("{file:"))
            {
                return Err("OpenCode paths contain reserved template syntax");
            }
            let entry = serde_json::json!({name: {"type":"local", "command":[exe,"serve","--config",catalog]}});
            let mcp = serde_json::json!({"servers":entry});
            serde_json::to_string_pretty(&serde_json::json!({"mcp":mcp}))
                .map_err(|_| "Cannot serialize registration")
        }
    }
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
