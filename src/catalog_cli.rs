use crate::{Args, catalog::Catalog, config, storage};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(clap::Subcommand)]
pub enum Command {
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
    },
    /// Replace the selection by ID or choose operations interactively
    Configure {
        #[arg(long)]
        config: PathBuf,
        /// Enable only these operation IDs (repeatable)
        #[arg(long, conflicts_with = "none")]
        allow: Vec<String>,
        /// Disable every operation
        #[arg(long)]
        none: bool,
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

pub fn run(command: Command) -> Result<ExitCode, &'static str> {
    let success = |()| ExitCode::SUCCESS;
    match command {
        other @ (Command::Agent { .. } | Command::Serve(_)) => run_agent(other),
        Command::Import {
            file,
            name,
            destination,
            base_url,
            allow,
        } => import(&file, name, destination, base_url, &allow),
        Command::Update { config, dry_run } => update(&config, dry_run).map(success),
        Command::List { config } => list_catalog(&config).map(success),
        Command::Configure {
            config,
            allow,
            none,
        } => configure(&config, allow, none).map(success),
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
) -> Result<ExitCode, &'static str> {
    let managed = destination.is_managed();
    let path = destination.path(&name)?;
    let (mut catalog, skipped, requests) = Catalog::discover(file, name, base_url)?;
    let count = catalog.tools.len();
    report_import(count, skipped, requests);
    if count == 0 {
        return Err("No supported operations found");
    }
    catalog.select_import(allow)?;
    save_import(&path, &mut catalog, managed)?;
    Ok(ExitCode::from(if skipped == 0 { 0 } else { 3 }))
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

fn update(config: &Path, dry_run: bool) -> Result<(), &'static str> {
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

fn configure(config: &Path, allow: Vec<String>, none: bool) -> Result<(), &'static str> {
    let mut catalog = Catalog::read(config)?;
    let selected = if allow.is_empty() && !none {
        prompt(&catalog)?
    } else {
        Some(allow)
    };
    let Some(ids) = selected else {
        println!("Cancelled. No changes saved.");
        return Ok(());
    };
    catalog.select(&ids)?;
    save_selection(config, &catalog, false)
}

fn save_selection(config: &Path, catalog: &Catalog, create: bool) -> Result<(), &'static str> {
    catalog.save(config, create)?;
    let action = if create { "Created" } else { "Updated" };
    println!("{action} {}", config.display());
    list(catalog);
    Ok(())
}

fn validate(config: PathBuf, profile: Option<String>) -> Result<(), &'static str> {
    let tools = config::load(&Args {
        config: Some(config),
        profile,
        ..Default::default()
    })?;
    println!("Valid configuration ({} tools)", tools.len());
    Ok(())
}

fn list_catalog(path: &Path) -> Result<(), &'static str> {
    let catalog = Catalog::read(path)?;
    list(&catalog);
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
