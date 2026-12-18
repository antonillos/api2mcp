use crate::{Args, catalog::Catalog, config};
use std::io::{self, Write};
use std::path::PathBuf;

#[derive(clap::Subcommand)]
pub enum Command {
    /// Discover operations and create a new catalog. Tools start disabled unless selected.
    Import {
        /// Trusted OpenAPI document or Postman collection
        file: PathBuf,
        /// API name and default catalog filename stem
        #[arg(long)]
        name: String,
        /// New catalog file (defaults to NAME.yaml)
        #[arg(long)]
        output: Option<PathBuf>,
        /// Override the REST API base URL
        #[arg(long)]
        base_url: Option<String>,
        /// Enable an operation by ID (repeatable)
        #[arg(long)]
        allow: Vec<String>,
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

pub fn run(command: Command) -> Result<(), &'static str> {
    match command {
        Command::Import {
            file,
            name,
            output,
            base_url,
            allow,
        } => {
            let path = output.unwrap_or_else(|| PathBuf::from(format!("{name}.yaml")));
            let mut catalog = Catalog::discover(&file, name, base_url)?;
            catalog.select(&allow)?;
            catalog.save(&path, true)?;
            println!("Created {}", path.display());
            list(&catalog);
        }
        Command::List { config } => list(&Catalog::read(&config)?),
        Command::Configure {
            config,
            allow,
            none,
        } => {
            let mut catalog = Catalog::read(&config)?;
            let selected = if allow.is_empty() && !none {
                let Some(ids) = prompt(&catalog)? else {
                    println!("Cancelled. No changes saved.");
                    return Ok(());
                };
                ids
            } else {
                allow
            };
            catalog.select(&selected)?;
            catalog.save(&config, false)?;
            println!("Updated {}", config.display());
            list(&catalog);
        }
        Command::Validate { config, profile } => {
            let tools = config::load(&Args {
                config: Some(config),
                profile,
                ..Default::default()
            })?;
            println!("Valid configuration ({} tools)", tools.len());
        }
        Command::Serve(_) => unreachable!("serve runs in the async entry point"),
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
