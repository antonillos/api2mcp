use crate::{Args, import};
use reqwest::header::HeaderValue;
use serde::Deserialize;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    apis: Vec<ApiSpec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiSpec {
    name: String,
    file: PathBuf,
    pub allow: Vec<String>,
    pub base_url: Option<String>,
    token_env: Option<String>,
    keychain: Option<String>,
    account: Option<String>,
}

#[derive(Clone)]
pub(crate) struct KeychainCredential {
    pub(crate) service: String,
    pub(crate) account: String,
}

pub(crate) fn keychain_token(service: &str, account: &str) -> Result<String, &'static str> {
    if !cfg!(target_os = "macos") {
        return Err("Keychain requires macOS");
    }
    std::process::Command::new("/usr/bin/security")
        .args(["find-generic-password", "-s", service, "-a", account, "-w"])
        .output()
        .map_err(|_| "Keychain unavailable")
        .and_then(|output| decode_keychain(output.status.success(), output.stdout))
}

fn decode_keychain(success: bool, bytes: Vec<u8>) -> Result<String, &'static str> {
    if !success {
        return Err("Keychain lookup failed");
    }
    String::from_utf8(bytes)
        .map(|s| s.trim_end_matches('\n').to_owned())
        .map_err(|_| "Invalid token")
}

pub(crate) fn bearer_header(token: &str) -> Result<HeaderValue, &'static str> {
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("Invalid bearer token");
    }
    let mut value =
        HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| "Invalid bearer token")?;
    value.set_sensitive(true);
    Ok(value)
}

pub fn load(args: &Args) -> Result<Vec<import::Operation>, String> {
    let Some(path) = &args.config else {
        return ApiSpec::from_catalog(
            args.file.clone().ok_or("Missing definition")?,
            args.allow.clone(),
            args.base_url.clone(),
            args.token_env.clone(),
            args.keychain.clone(),
            args.account.clone(),
        )
        .operations(Path::new(""));
    };
    load_file(path, args.profile.as_deref())
}

fn load_file(path: &Path, profile: Option<&str>) -> Result<Vec<import::Operation>, String> {
    let bytes = std::fs::read(path).map_err(config_read_error)?;
    let doc: serde_json::Value =
        serde_yaml_ng::from_slice(&bytes).map_err(|_| "Invalid API configuration")?;
    if doc.get("apis").is_none() {
        return crate::catalog::Catalog::parse(&bytes)?.operations(path, profile);
    }
    if profile.is_some() {
        return Err("Profiles require a tool catalog".into());
    }
    let config: Config =
        serde_yaml_ng::from_slice(&bytes).map_err(|_| "Invalid API configuration")?;
    config.operations(path.parent().unwrap_or(Path::new("")))
}

fn config_read_error(error: std::io::Error) -> &'static str {
    match error.kind() {
        std::io::ErrorKind::NotFound => {
            "Cannot read configuration: file not found; check the --config path and client registration"
        }
        std::io::ErrorKind::PermissionDenied => {
            "Cannot read configuration: permission denied; check file and directory access"
        }
        _ => "Cannot read configuration: check the --config path and file access",
    }
}

impl Config {
    fn operations(&self, directory: &Path) -> Result<Vec<import::Operation>, String> {
        if self.apis.is_empty() {
            return Err("Expected at least one API".into());
        }
        let mut names = HashSet::new();
        let mut tools = Vec::new();
        for spec in &self.apis {
            if !spec.valid_name() || !names.insert(spec.name.as_str()) {
                return Err("Invalid or duplicate API name".into());
            }
            tools.extend(spec.qualified_operations(directory)?);
        }
        Ok(tools)
    }
}

impl ApiSpec {
    pub fn from_catalog(
        file: PathBuf,
        allow: Vec<String>,
        base_url: Option<String>,
        token_env: Option<String>,
        keychain: Option<String>,
        account: Option<String>,
    ) -> Self {
        Self {
            name: String::new(),
            file,
            allow,
            base_url,
            token_env,
            keychain,
            account,
        }
    }

    fn valid_name(&self) -> bool {
        !self.name.is_empty()
            && self
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    }

    fn qualified_operations(&self, directory: &Path) -> Result<Vec<import::Operation>, String> {
        let mut operations = self.operations(directory)?;
        for op in &mut operations {
            op.name = format!("{}.{}", self.name, op.name);
            if op.name.len() > 128 {
                return Err("Qualified tool name exceeds 128 characters".into());
            }
        }
        Ok(operations)
    }

    pub(crate) fn validate_references(&self) -> Result<(), &'static str> {
        if self.keychain.is_some() != self.account.is_some()
            || [&self.keychain, &self.account, &self.token_env]
                .iter()
                .any(|v| v.as_deref().is_some_and(|s| s.trim().is_empty()))
        {
            return Err("Invalid credential reference");
        }
        Ok(())
    }

    fn requires_auth(&self) -> bool {
        self.keychain.is_some() || self.token_env.is_some()
    }

    fn assign_credentials(&self, tools: &mut [import::Operation]) -> Result<(), &'static str> {
        if let Some((service, account)) = self.keychain.as_ref().zip(self.account.as_ref()) {
            Self::assign_keychain(tools, service, account, keychain_token)
        } else {
            self.assign_environment_token(tools)
        }
    }

    fn assign_keychain(
        tools: &mut [import::Operation],
        service: &str,
        account: &str,
        lookup: impl FnOnce(&str, &str) -> Result<String, &'static str>,
    ) -> Result<(), &'static str> {
        bearer_header(&lookup(service, account)?)?;
        let keychain = KeychainCredential {
            service: service.into(),
            account: account.into(),
        };
        for op in tools {
            op.keychain = Some(keychain.clone());
        }
        Ok(())
    }

    fn assign_environment_token(
        &self,
        tools: &mut [import::Operation],
    ) -> Result<(), &'static str> {
        let name = self
            .token_env
            .as_ref()
            .ok_or("Invalid credential reference")?;
        let token = std::env::var(name).map_err(|_| "Token variable unavailable")?;
        let auth = bearer_header(&token)?;
        for op in tools {
            op.auth = Some(auth.clone());
        }
        Ok(())
    }

    fn authorize(&self, tools: &mut [import::Operation]) -> Result<(), &'static str> {
        if tools
            .iter()
            .any(|op| op.base.scheme() != "https" || op.base.origin() != tools[0].base.origin())
        {
            return Err("Authenticated tools require a single HTTPS origin per API");
        }
        self.assign_credentials(tools)
    }

    fn read_definition(&self, directory: &Path) -> Result<serde_json::Value, String> {
        let path = directory.join(&self.file);
        let data = std::fs::read(&path).map_err(|_| "Cannot read definition")?;
        import::parse_definition(&path, &data)
    }

    pub fn operations(&self, directory: &Path) -> Result<Vec<import::Operation>, String> {
        if self.allow.is_empty() {
            return Err("Expected at least one allowed operation".into());
        }
        self.validate_references()?;
        let doc = self.read_definition(directory)?;
        let mut tools = import::load(&doc, self)?;
        if self.requires_auth() {
            self.authorize(&mut tools)?;
        }
        Ok(tools)
    }
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
