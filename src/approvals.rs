use crate::{Args, import::Operation, storage};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

const ERROR: &str = "Cannot access saved approvals";
type Result<T> = std::result::Result<T, &'static str>;
type Grants = BTreeMap<String, Grant>;

#[derive(clap::Subcommand)]
pub enum Action {
    /// Print saved approvals as JSON keyed by ID
    List,
    /// Remove one approval by its exact ID
    Revoke { id: String },
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    catalog: PathBuf,
    profile: Option<String>,
    listener: Option<std::net::SocketAddr>,
}

impl Source {
    pub fn new(args: &Args) -> Result<Self> {
        let path = args.config.as_ref().or(args.file.as_ref()).ok_or(ERROR)?;
        Ok(Self {
            catalog: path.canonicalize().map_err(|_| ERROR)?,
            profile: args.profile.clone(),
            listener: args.listen,
        })
    }

    pub fn grant(&self, op: &Operation) -> Grant {
        Grant {
            source: self.clone(),
            operation: op.name.clone(),
            environment: op.environment.clone(),
            method: op.method.to_string(),
            base: op.base.to_string(),
            route: op.path.clone(),
        }
    }
}

#[derive(PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    source: Source,
    operation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    environment: Option<String>,
    method: String,
    base: String,
    route: String,
}

impl Grant {
    pub fn saved(&self) -> bool {
        path()
            .and_then(|path| load(&path))
            .is_ok_and(|grants| grants.values().any(|grant| grant == self))
    }

    pub fn save(self) -> Result<()> {
        update(|grants| {
            if grants.values().any(|grant| grant == &self) {
                return Ok(());
            }
            let mut random = [0; 16];
            getrandom::fill(&mut random).map_err(|_| ERROR)?;
            let id = format!("{:032x}", u128::from_be_bytes(random));
            if grants.insert(id, self).is_some() {
                return Err(ERROR);
            }
            Ok(())
        })
    }
}

pub fn run(action: Action) -> Result<()> {
    match action {
        Action::List => {
            println!(
                "{}",
                serde_json::to_string_pretty(&load(&path()?)?).map_err(|_| ERROR)?
            );
            Ok(())
        }
        Action::Revoke { id } => {
            update(|grants| grants.remove(&id).map(|_| ()).ok_or("Unknown approval ID"))
        }
    }
}

fn path() -> Result<PathBuf> {
    Ok(storage::user_storage()?
        .join("approvals")
        .join("grants.json"))
}

fn load(path: &Path) -> Result<Grants> {
    if !check_file(path)? {
        return Ok(Grants::new());
    }
    serde_json::from_slice(&fs::read(path).map_err(|_| ERROR)?).map_err(|_| ERROR)
}

fn check_file(path: &Path) -> Result<bool> {
    let dir = path.parent().unwrap();
    for entry in [dir.parent().unwrap(), dir, path] {
        let meta = match fs::symlink_metadata(entry) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(_) => return Err(ERROR),
        };
        if !valid_entry(&meta, entry == path) {
            return Err(ERROR);
        }
    }
    Ok(true)
}

fn valid_entry(meta: &fs::Metadata, file: bool) -> bool {
    let expected = if file { meta.is_file() } else { meta.is_dir() };
    expected && trusted(meta)
}

#[cfg(unix)]
fn trusted(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o022 == 0
}

#[cfg(not(unix))]
fn trusted(_: &fs::Metadata) -> bool {
    true
}

fn update(change: impl FnOnce(&mut Grants) -> Result<()>) -> Result<()> {
    let path = path()?;
    storage::prepare(&path)?;
    let dir = path.parent().unwrap();
    let _lock = lock_store(dir)?;
    let mut grants = load(&path)?;
    change(&mut grants)?;
    persist(&path, &grants)
}

fn persist(path: &Path, grants: &Grants) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(|_| ERROR)?;
    serde_json::to_writer(&mut temp, grants).map_err(|_| ERROR)?;
    temp.persist(path).map_err(|_| ERROR)?;
    Ok(())
}

fn lock_store(dir: &Path) -> Result<fs::File> {
    // Keep the lock on a stable inode across atomic replacements and revocations.
    let lock_path = dir.join("grants.lock");
    let exists = check_file(&lock_path)?;
    let lock = fs::File::options()
        .create_new(!exists)
        .truncate(false)
        .write(true)
        .open(lock_path)
        .map_err(|_| ERROR)?;
    lock.lock().map_err(|_| ERROR)?;
    Ok(lock)
}

#[cfg(test)]
#[path = "approval_tests.rs"]
mod tests;
