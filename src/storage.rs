use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Scope {
    Project,
    Global,
}

#[derive(clap::Args)]
pub struct Destination {
    /// New catalog file (defaults to NAME.yaml without a scope)
    #[arg(long, conflicts_with = "scope")]
    output: Option<PathBuf>,
    /// Store the catalog in the project or home .api2mcp directory
    #[arg(long)]
    scope: Option<Scope>,
    /// Absolute root of the project selected for project storage
    #[arg(long, requires = "scope", required_if_eq("scope", "project"))]
    project_root: Option<PathBuf>,
}

impl Destination {
    pub fn path(self, name: &str) -> Result<PathBuf, &'static str> {
        match (self.scope, self.project_root) {
            (None, _) => Ok(self
                .output
                .unwrap_or_else(|| PathBuf::from(format!("{name}.yaml")))),
            (Some(Scope::Project), Some(root)) => catalog_path(root, name),
            (Some(Scope::Global), None) => catalog_path(home_directory()?, name),
            (Some(Scope::Project), None) => Err("Project scope requires --project-root"),
            (Some(Scope::Global), Some(_)) => Err("--project-root requires project scope"),
        }
    }

    pub fn is_managed(&self) -> bool {
        self.scope.is_some()
    }
}

fn home_directory() -> Result<PathBuf, &'static str> {
    std::env::home_dir().ok_or("Cannot determine the home directory")
}

fn catalog_path(root: PathBuf, name: &str) -> Result<PathBuf, &'static str> {
    validate_name(name)?;
    if !root.is_absolute() || !root.is_dir() {
        return Err("Storage root must be an existing absolute directory");
    }
    let root = root
        .canonicalize()
        .map_err(|_| "Cannot resolve storage root")?;
    Ok(root
        .join(".api2mcp")
        .join("catalogs")
        .join(format!("{name}.yaml")))
}

fn validate_name(name: &str) -> Result<(), &'static str> {
    if !crate::catalog::valid_name(name) || is_reserved_name(name) {
        return Err("Invalid managed catalog name");
    }
    Ok(())
}

fn is_reserved_name(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    matches!(name.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].into_iter().any(|prefix| {
            name.strip_prefix(prefix)
                .is_some_and(|suffix| matches!(suffix.as_bytes(), [b'0'..=b'9']))
        })
}

pub fn prepare(path: &Path) -> Result<(), &'static str> {
    let catalogs = path.parent().expect("managed catalog directory");
    let storage = catalogs.parent().expect("managed storage directory");
    ensure_directory(storage)?;
    ensure_directory(catalogs)
}

fn ensure_directory(path: &Path) -> Result<(), &'static str> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let metadata =
                fs::symlink_metadata(path).map_err(|_| "Cannot inspect storage directory")?;
            if !metadata.is_dir() {
                return Err("Managed storage requires real directories");
            }
            Ok(())
        }
        Err(_) => Err("Cannot create storage directory"),
    }
}
