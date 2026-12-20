use crate::{Args, catalog::Catalog, config, storage};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(clap::Subcommand)]
pub enum Command {
    /// List or revoke saved REST approvals
    Approvals {
        #[command(subcommand)]
        action: crate::approvals::Action,
    },
    /// Register a catalog with an MCP client
    Agent {
        #[command(subcommand)]
        action: crate::agent::Action,
    },
    /// Discover operations and create a new catalog. Tools start disabled unless selected.
    Import {
        /// Trusted OpenAPI document or Postman collection
        file: PathBuf,
        /// API name and default catalog filename stem
        #[arg(long)]
        name: String,
        #[command(flatten)]
        destination: storage::Destination,
        /// Override the REST API base URL
        #[arg(long)]
        base_url: Option<String>,
        /// Enable an operation by ID (repeatable)
        #[arg(long)]
        allow: Vec<String>,
        /// Environment variable containing a bearer token
        #[arg(long)]
        token_env: Option<String>,
    },
    /// Refresh the catalog from its definition while retaining existing access rules
    Update {
        #[arg(long)]
        config: PathBuf,
        /// Report changes without writing the catalog
        #[arg(long)]
        dry_run: bool,
    },
    /// List catalog operations and their current selection
    List {
        #[arg(long)]
        config: PathBuf,
        /// List effective operations for this environment before profile filtering
        #[arg(long)]
        env: Option<String>,
    },
    /// Replace the selection by ID or choose operations interactively
    Configure {
        #[arg(long)]
        config: PathBuf,
        /// Replace only this environment's allowlist
        #[arg(long, requires = "selection", conflicts_with_all = ["token_env", "replace_auth"])]
        env: Option<String>,
        /// Enable only these operation IDs (repeatable)
        #[arg(long, group = "selection")]
        allow: Vec<String>,
        /// Disable every operation in the selected scope
        #[arg(long, group = "selection")]
        none: bool,
        /// Environment variable containing a bearer token
        #[arg(long)]
        token_env: Option<String>,
        /// Explicitly replace incompatible authentication
        #[arg(long, requires = "token_env")]
        replace_auth: bool,
    },
    /// Check the configuration and effective tools without starting a server
    Validate {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        profile: Option<String>,
    },
    /// Serve the selected tools over stdio or Streamable HTTP
    Serve(Args),
}

pub fn run(command: Command) -> Result<ExitCode, String> {
    let success = |()| ExitCode::SUCCESS;
    match command {
        Command::Approvals { action } => crate::approvals::run(action)
            .map(success)
            .map_err(String::from),
        other @ (Command::Agent { .. } | Command::Serve(_)) => {
            run_agent(other).map_err(String::from)
        }
        Command::Import {
            file,
            name,
            destination,
            base_url,
            allow,
            token_env,
        } => import(
            &file,
            name,
            destination,
            base_url,
            &allow,
            token_env.as_deref(),
        ),
        Command::Update { config, dry_run } => update(&config, dry_run).map(success),
        Command::List { config, env } => list_catalog(&config, env.as_deref())
            .map(success)
            .map_err(String::from),
        Command::Configure {
            config,
            env,
            allow,
            none,
            token_env,
            replace_auth,
        } => configure(
            &config,
            env.as_deref(),
            allow,
            none,
            token_env.as_deref(),
            replace_auth,
        )
        .map(success)
        .map_err(String::from),
        Command::Validate { config, profile } => validate(config, profile).map(success),
    }
}

fn run_agent(command: Command) -> Result<ExitCode, &'static str> {
    match command {
        Command::Agent { action } => crate::agent::run(action).map(|()| ExitCode::SUCCESS),
        _ => unreachable!("serve runs in the async entry point"),
    }
}

fn import(
    file: &Path,
    name: String,
    destination: storage::Destination,
    base_url: Option<String>,
    allow: &[String],
    token_env: Option<&str>,
) -> Result<ExitCode, String> {
    let managed = destination.is_managed();
    let path = destination.path(&name)?;
    let (mut catalog, skipped, requests) = Catalog::discover(file, name, base_url)?;
    let count = catalog.tools.len();
    report_import(count, skipped, requests);
    if count == 0 {
        return Err("No supported operations found".into());
    }
    prepare_import(&mut catalog, allow, token_env)?;
    save_import(&path, &mut catalog, managed)?;
    if let Some(name) = token_env {
        report_token_availability(name);
    }
    Ok(ExitCode::from(if skipped == 0 { 0 } else { 3 }))
}

fn prepare_import(
    catalog: &mut Catalog,
    allow: &[String],
    token_env: Option<&str>,
) -> Result<(), &'static str> {
    catalog.select_import(allow)?;
    if let Some(name) = token_env {
        catalog.set_token_env(name, false)?;
    }
    Ok(())
}

fn report_import(count: usize, skipped: usize, requests: Option<usize>) {
    println!("Imported {count} of {}, {skipped} skipped", count + skipped);
    if let Some(requests) = requests {
        println!("Discovered {count} operations from {requests} Postman requests");
    }
}

fn save_import(path: &Path, catalog: &mut Catalog, managed: bool) -> Result<(), &'static str> {
    if managed {
        storage::prepare(path)?;
        catalog.use_relative_managed_definition(path);
    }
    save_selection(path, catalog, true)
}

fn update(config: &Path, dry_run: bool) -> Result<(), String> {
    let mut catalog = Catalog::read(config)?;
    let changes = catalog.update(config)?;
    if changes.is_empty() {
        println!("Catalog is up to date");
        return Ok(());
    }
    if dry_run {
        println!("Preview only. No changes saved.");
    } else {
        catalog.save(config, false)?;
        println!("Updated {}", config.display());
    }
    for change in changes {
        println!("{change}");
    }
    Ok(())
}

fn configure(
    config: &Path,
    env: Option<&str>,
    allow: Vec<String>,
    none: bool,
    token_env: Option<&str>,
    replace_auth: bool,
) -> Result<(), &'static str> {
    if let Some(env) = env {
        return configure_environment(config, env, allow);
    }
    let mut catalog = read_for_configuration(config, token_env, replace_auth)?;
    if !configure_selection(&mut catalog, &allow, none, token_env.is_some())? {
        return Ok(());
    }
    save_selection(config, &catalog, false)?;
    if let Some(name) = token_env {
        report_token_availability(name);
    }
    Ok(())
}

fn read_for_configuration(
    config: &Path,
    token_env: Option<&str>,
    replace_auth: bool,
) -> Result<Catalog, &'static str> {
    let mut catalog = if token_env.is_some() {
        Catalog::read_for_auth_replacement(config)?
    } else {
        Catalog::read(config)?
    };
    if let Some(name) = token_env {
        catalog.set_token_env(name, replace_auth)?;
    }
    Ok(catalog)
}

fn configure_selection(
    catalog: &mut Catalog,
    allow: &[String],
    none: bool,
    has_token: bool,
) -> Result<bool, &'static str> {
    if !allow.is_empty() || none {
        catalog.select(allow)?;
    } else if !has_token {
        let Some(ids) = prompt(catalog)? else {
            println!("Cancelled. No changes saved.");
            return Ok(false);
        };
        catalog.select(&ids)?;
    }
    Ok(true)
}

fn report_token_availability(name: &str) {
    let status = if std::env::var_os(name).is_some() {
        "available"
    } else {
        "unavailable"
    };
    println!("Token environment variable {name}: {status}");
}

fn save_selection(config: &Path, catalog: &Catalog, create: bool) -> Result<(), &'static str> {
    catalog.save(config, create)?;
    let action = if create { "Created" } else { "Updated" };
    println!("{action} {}", config.display());
    list(catalog);
    Ok(())
}

fn validate(config: PathBuf, profile: Option<String>) -> Result<(), String> {
    let tools = config::load(&Args {
        config: Some(config),
        profile,
        ..Default::default()
    })?;
    println!("Valid configuration ({} tools)", tools.len());
    Ok(())
}

fn configure_environment(path: &Path, env: &str, allow: Vec<String>) -> Result<(), &'static str> {
    let mut catalog = Catalog::read(path)?;
    catalog.select_environment(env, allow)?;
    catalog.save(path, false)?;
    println!("Updated {}", path.display());
    list_environment(&catalog, env)
}

fn list_catalog(path: &Path, env: Option<&str>) -> Result<(), &'static str> {
    let catalog = Catalog::read(path)?;
    if let Some(env) = env {
        return list_environment(&catalog, env);
    }
    list(&catalog);
    Ok(())
}

fn list_environment(catalog: &Catalog, env: &str) -> Result<(), &'static str> {
    let operations = catalog.environment_selection(env)?;
    println!("Environment {env}");
    for (id, rule) in operations {
        println!("{env}.{id}  {} {}", rule.method, rule.path);
    }
    Ok(())
}

fn list(catalog: &Catalog) {
    for (index, (id, rule)) in catalog.tools.iter().enumerate() {
        let mark = if rule.enabled { 'x' } else { ' ' };
        println!("{} [{mark}] {id}  {} {}", index + 1, rule.method, rule.path);
    }
}

fn prompt(catalog: &Catalog) -> Result<Option<Vec<String>>, &'static str> {
    list(catalog);
    print!("Replace selection with operation numbers separated by commas (Enter to cancel): ");
    io::stdout().flush().map_err(|_| "Cannot display prompt")?;
    let mut line = String::new();
    io::stdin()
        .read_line(&mut line)
        .map_err(|_| "Cannot read selection")?;
    if line.trim().is_empty() {
        return Ok(None);
    }
    let ids: Vec<_> = catalog.tools.keys().collect();
    let mut selected = Vec::new();
    for field in line.split(',') {
        let id = field
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|index| ids.get(index))
            .ok_or("Invalid operation number")?;
        selected.push((*id).clone());
    }
    Ok(Some(selected))
}
