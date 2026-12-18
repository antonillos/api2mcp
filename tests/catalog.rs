use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Catalog(PathBuf);

impl Catalog {
    fn import(file: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "api2mcp-catalog-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        let catalog = Self(path.join("catalog.yaml"));
        let output = catalog.import_command(file).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        catalog
    }

    fn import_command(&self, file: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_api2mcp"));
        command
            .args(["import", file, "--name", "example", "--output"])
            .arg(&self.0);
        command
    }

    fn command(&self, action: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_api2mcp"));
        command.args([action, "--config"]).arg(&self.0);
        command
    }

    fn run(&self, action: &str, args: &[&str]) -> String {
        let output = self.command(action).args(args).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn read(&self) -> Value {
        serde_yaml_ng::from_slice(&fs::read(&self.0).unwrap()).unwrap()
    }

    fn assert_health_only(&self, args: &[&str]) {
        let mut child = self
            .command("serve")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut send = |message: Value| -> Value {
            writeln!(stdin, "{message}").unwrap();
            if message.get("id").is_none() {
                return Value::Null;
            }
            let mut line = String::new();
            stdout.read_line(&mut line).unwrap();
            serde_json::from_str(&line).unwrap()
        };
        send(
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}
            }}),
        );
        send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
        let list = send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "health");
        let denied = send(
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"reset","arguments":{}}}),
        );
        assert_eq!(denied["error"]["code"], -32602, "{denied}");
        drop(stdin);
        assert!(child.wait().unwrap().success());
    }
}

impl Drop for Catalog {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.parent().unwrap());
    }
}

#[test]
fn import_is_opt_in_and_preserves_existing_selections() {
    let catalog = Catalog::import("examples/collection.json");
    let list = catalog.run("list", &[]);
    let config = catalog.read();
    for id in ["health", "reset"] {
        assert!(list.contains(id), "{list}");
        assert_eq!(config["tools"][id]["enabled"], false);
    }
    catalog.run("configure", &["--allow", "reset"]);
    catalog.run("configure", &["--allow", "health"]);
    let selected = fs::read(&catalog.0).unwrap();
    let retry = catalog
        .import_command("examples/pets.yaml")
        .output()
        .unwrap();
    assert!(!retry.status.success());
    assert_eq!(fs::read(&catalog.0).unwrap(), selected);
    let unknown = catalog
        .command("configure")
        .args(["--allow", "unknown"])
        .output()
        .unwrap();
    assert!(!unknown.status.success());
    assert_eq!(fs::read(&catalog.0).unwrap(), selected);
    catalog.run("validate", &[]);
    catalog.assert_health_only(&[]);
}

#[test]
fn profile_restricts_listing_and_direct_invocation() {
    let catalog = Catalog::import("examples/collection.json");
    catalog.run("configure", &["--allow", "health", "--allow", "reset"]);
    let mut config = catalog.read();
    assert_eq!(config["tools"]["reset"]["enabled"], true);
    config["profiles"] = json!({"reader":["health"]});
    fs::write(&catalog.0, serde_yaml_ng::to_string(&config).unwrap()).unwrap();
    catalog.run("validate", &["--profile", "reader"]);
    catalog.assert_health_only(&["--profile", "reader"]);
    let unknown = catalog
        .command("validate")
        .args(["--profile", "missing"])
        .output()
        .unwrap();
    assert!(!unknown.status.success());
}

#[test]
fn interactive_selection_and_cancellation() {
    let catalog = Catalog::import("examples/collection.json");
    for answer in ["1\n", "\n"] {
        let mut child = catalog
            .command("configure")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(answer.as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
        let doc = catalog.read();
        assert_eq!(doc["tools"]["health"]["enabled"], true);
        assert_eq!(doc["tools"]["reset"]["enabled"], false);
    }
    catalog.run("configure", &["--none"]);
    assert!(!catalog.command("serve").output().unwrap().status.success());
}

#[test]
fn validate_resolves_references_and_rejects_route_changes() {
    let catalog = Catalog::import("examples/pets.yaml");
    catalog.run("configure", &["--allow", "getPet"]);
    let mut doc = catalog.read();
    doc["connection"] = json!({"url":"https://pets.example","oauth":false,"headers":{"Authorization":"Bearer {env:PET_TOKEN}"}});
    let validate = |doc: &Value| {
        fs::write(&catalog.0, serde_yaml_ng::to_string(doc).unwrap()).unwrap();
        let output = catalog
            .command("validate")
            .env("PET_TOKEN", "test-only-secret")
            .output()
            .unwrap();
        assert!(!String::from_utf8_lossy(&output.stderr).contains("test-only-secret"));
        output.status.success()
    };
    assert!(validate(&doc));
    doc["tools"]["getPet"]["path"] = json!("/other");
    assert!(!validate(&doc));
    doc["tools"]["getPet"]["path"] = json!("/pets/{id}");
    doc["connection"]["headers"]["Authorization"] = json!("Bearer test-only-secret");
    assert!(!validate(&doc));
}

#[test]
fn discovers_openapi_operations_and_keeps_path_parameters() {
    let catalog = Catalog::import("examples/pets.yaml");
    let list = catalog.run("list", &[]);
    assert!(
        list.contains("getPet") && list.contains("/pets/{id}"),
        "{list}"
    );
    catalog.run("configure", &["--allow", "getPet"]);
    catalog.run("validate", &[]);
}
