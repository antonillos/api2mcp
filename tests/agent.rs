use std::{fs, process::Command};

#[test]
fn creates_codex_config_without_overwriting_existing() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = dir.path().join("catalog.yaml");
    fs::write(&catalog, "name: example\n").unwrap();
    let home = dir.path().join("codex");
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_api2mcp"))
            .args(["agent", "install", "codex", "--config"])
            .arg(&catalog)
            .env("CODEX_HOME", &home)
            .output()
            .unwrap()
    };
    assert!(run().status.success());
    let config = home.join("config.toml");
    let original = fs::read_to_string(&config).unwrap();
    assert!(original.contains("[mcp_servers.api2mcp]"));
    assert!(original.contains(catalog.to_str().unwrap()));
    assert!(!run().status.success());
    assert_eq!(fs::read_to_string(config).unwrap(), original);
}

#[test]
fn existing_opencode_config_is_preserved_and_snippet_is_printed() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = dir.path().join("catalog.yaml");
    fs::write(&catalog, "name: example\n").unwrap();
    let client = dir.path().join("opencode");
    fs::create_dir(&client).unwrap();
    let config = client.join("opencode.json");
    let original = r#"{"mcp":{"other":{"type":"remote","url":"https://example.com"}}}"#;
    fs::write(&config, original).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .args(["agent", "install", "opencode", "--config"])
        .arg(&catalog)
        .env("XDG_CONFIG_HOME", dir.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("api2mcp"));
    assert_eq!(fs::read_to_string(config).unwrap(), original);
}

#[test]
fn print_does_not_create_client_configuration() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = dir.path().join("catalog.yaml");
    fs::write(&catalog, "name: example\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .args(["agent", "install", "opencode", "--config"])
        .arg(&catalog)
        .arg("--print")
        .env("XDG_CONFIG_HOME", dir.path())
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(!dir.path().join("opencode").exists());
    let doc: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(doc["mcp"]["servers"]["api2mcp"]["type"], "local");
    assert_eq!(doc["mcp"]["servers"]["api2mcp"]["command"][1], "serve");
}

#[test]
fn rejects_opencode_template_in_path() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = dir.path().join("{env:SECRET}.yaml");
    fs::write(&catalog, "name: example\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .args(["agent", "install", "opencode", "--config"])
        .arg(&catalog)
        .arg("--print")
        .output()
        .unwrap();
    assert!(!output.status.success());
}

#[test]
fn concurrent_installs_have_only_one_winner() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = dir.path().join("catalog.yaml");
    fs::write(&catalog, "name: example\n").unwrap();
    let home = dir.path().join("codex");
    let start = || {
        Command::new(env!("CARGO_BIN_EXE_api2mcp"))
            .args(["agent", "install", "codex", "--config"])
            .arg(&catalog)
            .env("CODEX_HOME", &home)
            .spawn()
            .unwrap()
    };
    let mut first = start();
    let mut second = start();
    let results = [
        first.wait().unwrap().success(),
        second.wait().unwrap().success(),
    ];
    assert_eq!(results.iter().filter(|result| **result).count(), 1);
}
