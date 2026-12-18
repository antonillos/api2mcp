use crate::{
    config::ApiSpec,
    import::{self, Operation},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    name: String,
    spec: PathBuf,
    #[serde(default)]
    connection: Connection,
    pub tools: BTreeMap<String, Rule>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    profiles: BTreeMap<String, Vec<String>>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Connection {
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    #[serde(default)]
    oauth: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    headers: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    keychain: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    account: Option<String>,
}

impl Connection {
    fn token_env(&self) -> Result<Option<String>> {
        if self.oauth {
            return Err("OAuth is not supported");
        }
        if self.headers.is_empty() {
            return Ok(None);
        }
        let token = self
            .headers
            .get("Authorization")
            .filter(|_| self.headers.len() == 1)
            .and_then(|v| v.strip_prefix("Bearer {env:"))
            .and_then(|v| v.strip_suffix('}'))
            .filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
            .ok_or("Expected only Authorization: Bearer {env:VARIABLE}")?;
        Ok(Some(token.into()))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub method: String,
    pub path: String,
    pub enabled: bool,
    #[serde(default)]
    confirmation: Confirmation,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Confirmation {
    #[default]
    Auto,
    Required,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

impl Catalog {
    pub fn discover(file: &Path, name: String, base_url: Option<String>) -> Result<Self> {
        if !valid_name(&name) {
            return Err("Invalid API name");
        }
        let spec = file
            .canonicalize()
            .map_err(|_| "Cannot locate definition")?;
        let bytes = fs::read(&spec).map_err(|_| "Cannot read definition")?;
        let doc: Value = serde_yaml_ng::from_slice(&bytes).map_err(|_| "Invalid definition")?;
        let mut tools = BTreeMap::new();
        let mut bases = BTreeSet::new();
        let args = ApiSpec::from_catalog(spec.clone(), vec![], base_url.clone(), None, None, None);
        for op in import::discover(&doc, &args)? {
            let id = op.name;
            bases.insert(op.base.to_string());
            tools.insert(
                id,
                Rule {
                    method: op.method.to_string(),
                    path: op.path,
                    enabled: false,
                    confirmation: Confirmation::Auto,
                },
            );
        }
        if tools.is_empty() {
            return Err("No supported operations found");
        }
        let url = base_url.or_else(|| {
            if bases.len() == 1 {
                bases.pop_first()
            } else {
                None
            }
        });
        Ok(Self {
            name,
            spec,
            connection: Connection {
                url,
                ..Default::default()
            },
            tools,
            profiles: BTreeMap::new(),
        })
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let catalog: Self = serde_yaml_ng::from_slice(bytes).map_err(|_| "Invalid tool catalog")?;
        if !valid_name(&catalog.name) || catalog.tools.is_empty() {
            return Err("Invalid tool catalog");
        }
        catalog.connection.token_env()?;
        for (name, ids) in &catalog.profiles {
            if !valid_name(name)
                || ids.is_empty()
                || ids.iter().any(|id| !catalog.tools.contains_key(id))
            {
                return Err("Invalid profile");
            }
        }
        Ok(catalog)
    }

    pub fn read(path: &Path) -> Result<Self> {
        Self::parse(&fs::read(path).map_err(|_| "Cannot read catalog")?)
    }

    pub fn select(&mut self, ids: &[String]) -> Result<()> {
        if ids.iter().any(|id| !self.tools.contains_key(id)) {
            return Err("Unknown operation ID");
        }
        for (id, rule) in &mut self.tools {
            rule.enabled = ids.contains(id);
        }
        Ok(())
    }

    pub fn save(&self, path: &Path, create: bool) -> Result<()> {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| "Cannot create catalog")?;
        let data = if path.extension().is_some_and(|s| s == "json") {
            serde_json::to_string_pretty(self).map_err(|_| "Cannot encode JSON")?
        } else {
            serde_yaml_ng::to_string(self).map_err(|_| "Cannot encode YAML")?
        };
        tmp.write_all(data.as_bytes())
            .map_err(|_| "Cannot write catalog")?;
        if create {
            tmp.persist_noclobber(path)
                .map_err(|_| "Cannot create catalog without overwriting an existing file")?;
        } else {
            tmp.persist(path).map_err(|_| "Cannot update catalog")?;
        }
        Ok(())
    }

    pub fn operations(&self, path: &Path, profile: Option<&str>) -> Result<Vec<Operation>> {
        let allowed = match profile {
            Some(name) => Some(self.profiles.get(name).ok_or("Unknown profile")?),
            None if !self.profiles.is_empty() => return Err("Select a profile with --profile"),
            None => None,
        };
        let ids = self
            .tools
            .iter()
            .filter(|(id, r)| r.enabled && allowed.is_none_or(|a| a.contains(id)))
            .map(|(id, _)| id.clone())
            .collect();
        let c = &self.connection;
        let token = c.token_env()?;
        if (token.is_some() || c.keychain.is_some()) && c.url.is_none() {
            return Err("Authenticated catalogs require connection.url");
        }
        let spec = ApiSpec::from_catalog(
            self.spec.clone(),
            ids,
            c.url.clone(),
            token,
            c.keychain.clone(),
            c.account.clone(),
        );
        let mut ops = spec.operations(path.parent().unwrap_or(Path::new("")))?;
        for op in &mut ops {
            let rule = &self.tools[&op.name];
            if rule.method != op.method.as_str() || rule.path != op.path {
                return Err("Operation changed since import");
            }
            op.confirm |= matches!(rule.confirmation, Confirmation::Required);
        }
        Ok(ops)
    }
}
