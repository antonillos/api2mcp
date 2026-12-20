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

type Result<T, E = &'static str> = std::result::Result<T, E>;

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
    #[serde(skip_serializing_if = "Option::is_none")]
    doctor_path: Option<String>,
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
    fn validate_token_url(&self) -> Result<()> {
        let url = self.url.as_deref().ok_or(
            "Token authentication requires connection.url; use --base-url with an HTTPS URL on import",
        )?;
        let parsed = reqwest::Url::parse(url)
            .map_err(|_| "Invalid connection.url; use an absolute HTTPS base URL")?;
        if !secure_token_url(url, &parsed) {
            return Err(
                "Invalid connection.url; use an absolute HTTPS base URL without credentials, query, fragment, or templates",
            );
        }
        Ok(())
    }

    fn validate_auth_replacement(&self, replace: bool) -> Result<()> {
        if !replace
            && (self.oauth
                || self.keychain.is_some()
                || self.account.is_some()
                || self.token_env().is_err())
        {
            return Err("Incompatible authentication; use --replace-auth with --token-env");
        }
        Ok(())
    }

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

fn secure_token_url(url: &str, parsed: &reqwest::Url) -> bool {
    parsed.scheme() == "https"
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.query().is_none()
        && parsed.fragment().is_none()
        && !url.contains(['{', '}'])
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

pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

fn read_definition(file: &Path) -> Result<(PathBuf, Value), String> {
    let spec = file
        .canonicalize()
        .map_err(|_| "Cannot locate definition")?;
    let bytes = fs::read(&spec).map_err(|_| "Cannot read definition")?;
    let doc = import::parse_definition(&spec, &bytes)?;
    Ok((spec, doc))
}

impl Catalog {
    pub fn use_relative_managed_definition(&mut self, config: &Path) {
        let root = config
            .parent()
            .and_then(Path::parent)
            .expect("managed storage directory");
        if let Ok(relative) = self.spec.strip_prefix(root.join("definitions")) {
            self.spec = Path::new("..").join("definitions").join(relative);
        }
    }

    pub fn discover(
        file: &Path,
        name: String,
        base_url: Option<String>,
    ) -> Result<(Self, usize, Option<usize>), String> {
        Self::scan(file, name, base_url, &BTreeSet::new())
    }

    fn scan(
        file: &Path,
        name: String,
        base_url: Option<String>,
        existing: &BTreeSet<&str>,
    ) -> Result<(Self, usize, Option<usize>), String> {
        if !valid_name(&name) {
            return Err("Invalid API name".into());
        }
        let (spec, doc) = read_definition(file)?;
        let mut tools = BTreeMap::new();
        let mut bases = BTreeSet::new();
        let args = ApiSpec::from_catalog(spec.clone(), vec![], base_url.clone(), None, None, None);
        let (operations, skipped, requests) = import::discover(&doc, &args, existing)?;
        for op in operations {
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

        let url = base_url.or_else(|| {
            if bases.len() == 1 {
                bases.pop_first()
            } else {
                None
            }
        });
        Ok((
            Self {
                name,
                spec,
                connection: Connection {
                    url,
                    ..Default::default()
                },
                tools,
                profiles: BTreeMap::new(),
            },
            skipped,
            requests,
        ))
    }

    pub fn set_doctor_path(&mut self, path: String) -> Result<()> {
        let url = self.doctor_base()?;
        crate::doctor::build_operation(url, &path)?;
        self.connection.doctor_path = Some(path);
        Ok(())
    }

    pub fn doctor_environment(&self, profile: Option<&str>) -> String {
        profile.unwrap_or(&self.name).to_owned()
    }

    pub fn doctor_path(&self) -> Option<&str> {
        self.connection.doctor_path.as_deref()
    }

    pub fn doctor_base(&self) -> Result<&str> {
        if self.tools.contains_key("doctor") {
            return Err("Reserved doctor tool name when doctor_path is configured");
        }
        self.connection
            .url
            .as_deref()
            .ok_or("doctor_path requires connection.url")
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        Self::parse_with_auth_replacement(bytes, false)
    }

    fn parse_with_auth_replacement(bytes: &[u8], replace: bool) -> Result<Self> {
        let catalog: Self = serde_yaml_ng::from_slice(bytes).map_err(|_| "Invalid tool catalog")?;
        if !valid_name(&catalog.name) || catalog.tools.is_empty() {
            return Err("Invalid tool catalog");
        }
        if !replace {
            catalog.connection.token_env()?;
        }
        catalog.validate_profiles()?;
        Ok(catalog)
    }

    fn validate_profiles(&self) -> Result<()> {
        for (name, ids) in &self.profiles {
            if !valid_name(name) || ids.iter().any(|id| !self.tools.contains_key(id)) {
                return Err("Invalid profile");
            }
        }
        Ok(())
    }

    pub fn read(path: &Path) -> Result<Self> {
        Self::parse(&fs::read(path).map_err(|_| "Cannot read catalog")?)
    }

    pub fn read_for_auth_replacement(path: &Path) -> Result<Self> {
        Self::parse_with_auth_replacement(&fs::read(path).map_err(|_| "Cannot read catalog")?, true)
    }

    pub fn set_token_env(&mut self, name: &str, replace: bool) -> Result<()> {
        if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            return Err("Invalid token environment variable name");
        }
        self.connection.validate_token_url()?;
        let c = &mut self.connection;
        c.validate_auth_replacement(replace)?;
        c.oauth = false;
        c.keychain = None;
        c.account = None;
        c.headers.clear();
        c.headers
            .insert("Authorization".into(), format!("Bearer {{env:{name}}}"));
        Ok(())
    }

    pub fn update(&mut self, path: &Path) -> Result<Vec<String>, String> {
        let source = path.parent().unwrap_or(Path::new("")).join(&self.spec);
        let existing = self.tools.keys().map(String::as_str).collect();
        let (mut discovered, _, _) = Self::scan(
            &source,
            self.name.clone(),
            self.connection.url.clone(),
            &existing,
        )?;
        if discovered.tools.is_empty() {
            return Err("No supported operations found".into());
        }
        let mut changes = Vec::new();
        let mut revoked = BTreeSet::new();
        for (id, rule) in &mut discovered.tools {
            let Some(previous) = self.tools.remove(id) else {
                changes.push(format!(
                    "Added {id}: {} {} (disabled)",
                    rule.method, rule.path
                ));
                continue;
            };
            rule.confirmation = previous.confirmation;
            if previous.method == rule.method && previous.path == rule.path {
                rule.enabled = previous.enabled;
            } else {
                revoked.insert(id.clone());
                changes.push(format!(
                    "Changed {id}: {} {} -> {} {} (disabled)",
                    previous.method, previous.path, rule.method, rule.path
                ));
            }
        }
        for (id, rule) in &self.tools {
            changes.push(format!("Removed {id}: {} {}", rule.method, rule.path));
            revoked.insert(id.clone());
        }
        for (name, ids) in &mut self.profiles {
            ids.retain(|id| {
                if revoked.contains(id) {
                    changes.push(format!("Removed {id} from profile {name}"));
                    false
                } else {
                    true
                }
            });
        }
        self.tools = discovered.tools;
        Ok(changes)
    }

    pub fn select_import(&mut self, ids: &[String]) -> Result<()> {
        let resolved = ids
            .iter()
            .map(|id| {
                if self.tools.contains_key(id) {
                    return Ok(id.clone());
                }
                let mut matches = self.tools.iter().filter(|(_, r)| {
                    r.method == "GET" && r.path.strip_prefix('/') == Some(id.as_str())
                });
                let (name, _) = matches.next().ok_or("Unknown operation ID")?;
                if matches.next().is_some() {
                    return Err("Ambiguous GET path");
                }
                eprintln!("Selected GET /{id} as {name}");
                Ok(name.clone())
            })
            .collect::<Result<Vec<_>>>()?;
        self.select(&resolved)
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

    fn encode(&self, path: &Path) -> Result<String> {
        if path.extension().is_some_and(|s| s == "json") {
            serde_json::to_string_pretty(self).map_err(|_| "Cannot encode JSON")
        } else {
            serde_yaml_ng::to_string(self).map_err(|_| "Cannot encode YAML")
        }
    }

    pub fn save(&self, path: &Path, create: bool) -> Result<()> {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| "Cannot create catalog")?;
        let data = self.encode(path)?;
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

    fn enabled_ids(&self, profile: Option<&str>) -> Result<Vec<String>> {
        let allowed = match profile {
            Some(name) => Some(self.profiles.get(name).ok_or("Unknown profile")?),
            None if !self.profiles.is_empty() => return Err("Select a profile with --profile"),
            None => None,
        };
        Ok(self
            .tools
            .iter()
            .filter(|(id, rule)| rule.enabled && allowed.is_none_or(|a| a.contains(id)))
            .map(|(id, _)| id.clone())
            .collect())
    }

    fn api_spec(&self, ids: Vec<String>) -> Result<ApiSpec> {
        let c = &self.connection;
        let token = c.token_env()?;
        if (token.is_some() || c.keychain.is_some()) && c.url.is_none() {
            return Err("Authenticated catalogs require connection.url");
        }
        Ok(ApiSpec::from_catalog(
            self.spec.clone(),
            ids,
            c.url.clone(),
            token,
            c.keychain.clone(),
            c.account.clone(),
        ))
    }

    pub fn operations(&self, path: &Path, profile: Option<&str>) -> Result<Vec<Operation>, String> {
        let spec = self.api_spec(self.enabled_ids(profile)?)?;
        let mut ops = spec.operations(path.parent().unwrap_or(Path::new("")))?;
        for op in &mut ops {
            let rule = &self.tools[&op.name];
            if rule.method != op.method.as_str() || rule.path != op.path {
                return Err("Operation changed since import".into());
            }
            op.require_each_call = matches!(rule.confirmation, Confirmation::Required);
            op.confirm |= op.require_each_call;
        }
        self.add_doctor(profile, &mut ops)?;
        Ok(ops)
    }

    fn add_doctor(&self, profile: Option<&str>, ops: &mut Vec<Operation>) -> Result<()> {
        if let Some(path) = &self.connection.doctor_path {
            let url = self.doctor_base()?;
            let doctor = crate::doctor::operation(url, path, profile.unwrap_or(&self.name), ops)?;
            ops.push(doctor);
        }
        Ok(())
    }
}
