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

fn credential(args: &ApiSpec) -> Result<Option<HeaderValue>, &'static str> {
    let token = if let Some(service) = &args.keychain {
        if !cfg!(target_os = "macos") {
            return Err("Keychain requires macOS");
        }
        let output = std::process::Command::new("/usr/bin/security")
            .args([
                "find-generic-password",
                "-s",
                service,
                "-a",
                args.account.as_deref().ok_or("Missing Keychain account")?,
                "-w",
            ])
            .output()
            .map_err(|_| "Keychain unavailable")?;
        if !output.status.success() {
            return Err("Keychain lookup failed");
        }
        String::from_utf8(output.stdout)
            .map_err(|_| "Invalid token")?
            .trim_end_matches('\n')
            .to_owned()
    } else if let Some(name) = &args.token_env {
        std::env::var(name).map_err(|_| "Token variable unavailable")?
    } else {
        return Ok(None);
    };
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("Invalid bearer token");
    }
    let mut value =
        HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| "Invalid bearer token")?;
    value.set_sensitive(true);
    Ok(Some(value))
}

pub fn load(args: &Args) -> Result<Vec<import::Operation>, &'static str> {
    let Some(path) = &args.config else {
        let spec = ApiSpec {
            name: String::new(),
            file: args.file.clone().ok_or("Missing definition")?,
            allow: args.allow.clone(),
            base_url: args.base_url.clone(),
            token_env: args.token_env.clone(),
            keychain: args.keychain.clone(),
            account: args.account.clone(),
        };
        return spec.operations(Path::new(""));
    };
    let bytes = std::fs::read(path).map_err(|_| "Cannot read configuration")?;
    let doc: serde_json::Value =
        serde_yaml_ng::from_slice(&bytes).map_err(|_| "Invalid API configuration")?;
    if doc.get("apis").is_none() {
        return crate::catalog::Catalog::parse(&bytes)?.operations(path, args.profile.as_deref());
    }
    if args.profile.is_some() {
        return Err("Profiles require a tool catalog");
    }
    let config: Config =
        serde_yaml_ng::from_slice(&bytes).map_err(|_| "Invalid API configuration")?;
    if config.apis.is_empty() {
        return Err("Expected at least one API");
    }
    let mut names = HashSet::new();
    let mut tools = Vec::new();
    for spec in &config.apis {
        if spec.name.is_empty()
            || !spec
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            || !names.insert(spec.name.as_str())
        {
            return Err("Invalid or duplicate API name");
        }
        let operations = spec.operations(path.parent().unwrap_or(Path::new("")))?;
        for mut op in operations {
            op.name = format!("{}.{}", spec.name, op.name);
            if op.name.len() > 128 {
                return Err("Qualified tool name exceeds 128 characters");
            }
            tools.push(op);
        }
    }
    Ok(tools)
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

    pub fn operations(&self, directory: &Path) -> Result<Vec<import::Operation>, &'static str> {
        if self.allow.is_empty() {
            return Err("Expected at least one allowed operation");
        }
        if self.keychain.is_some() != self.account.is_some()
            || [&self.keychain, &self.account, &self.token_env]
                .iter()
                .any(|v| v.as_deref().is_some_and(|s| s.trim().is_empty()))
        {
            return Err("Invalid credential reference");
        }
        let data =
            std::fs::read(directory.join(&self.file)).map_err(|_| "Cannot read definition")?;
        let doc = serde_yaml_ng::from_slice(&data).map_err(|_| "Invalid definition")?;
        let mut tools = import::load(&doc, self)?;
        if self.keychain.is_some() || self.token_env.is_some() {
            if tools
                .iter()
                .any(|op| op.base.scheme() != "https" || op.base.origin() != tools[0].base.origin())
            {
                return Err("Authenticated tools require a single HTTPS origin per API");
            }
            let auth = credential(self)?;
            for op in &mut tools {
                op.auth = auth.clone();
            }
        }
        Ok(tools)
    }
}
