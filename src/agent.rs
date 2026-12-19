use std::{
    io::Write,
    path::{Path, PathBuf},
};

#[derive(clap::Subcommand)]
pub enum Action {
    /// Register a catalog with the selected client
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
        /// OpenCode configuration version (1 or 2)
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..=2))]
        opencode_version: u8,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Client {
    Codex,
    Opencode,
}

pub fn run(action: Action) -> Result<(), &'static str> {
    let Action::Install {
        client,
        config,
        name,
        print,
        opencode_version,
    } = action;
    let catalog = validate_catalog(&name, config)?;
    let executable = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map_err(|_| "Cannot resolve executable")?;
    let snippet = registration(client, &name, &executable, &catalog, opencode_version)?;
    if print {
        println!("{snippet}");
        return Ok(());
    }
    install_config(client, &name, &snippet)
}

fn install_config(client: Client, name: &str, snippet: &str) -> Result<(), &'static str> {
    let path = config_path(client)?;
    match create_config(&path, snippet) {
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
    opencode_version: u8,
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
            let mcp = if opencode_version == 2 {
                serde_json::json!({"servers":entry})
            } else {
                entry
            };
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
            if dir
                .join("opencode.jsonc")
                .try_exists()
                .map_err(|_| "Cannot inspect OpenCode configuration")?
            {
                return Err("Existing OpenCode JSONC configuration; use --print");
            }
            Ok(dir.join("opencode.json"))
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
