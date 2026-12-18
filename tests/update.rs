use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

const CATALOG: &str = r#"
name: pets
spec: pets.yaml
connection:
  url: https://internal.example.com/v1
  oauth: false
  headers:
    Authorization: Bearer {env:PET_TOKEN}
tools:
  read: {method: GET, path: /pets, enabled: true, confirmation: required}
  hidden: {method: GET, path: /hidden, enabled: false, confirmation: auto}
  removed: {method: GET, path: /retired, enabled: true, confirmation: auto}
  moved: {method: GET, path: /old, enabled: true, confirmation: required}
  changed: {method: POST, path: /edit, enabled: true, confirmation: required}
profiles:
  staff: [read, removed, moved, changed, hidden]
  retired: [removed]
"#;

const SPEC: &str = r#"
openapi: 3.1.0
servers: [{url: https://other.example.com}]
paths:
  /pets:
    get: {operationId: read}
  /hidden:
    get: {operationId: hidden}
  /new:
    get: {operationId: moved}
  /edit:
    delete: {operationId: changed}
  /added:
    post: {operationId: added}
"#;

fn update(path: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_api2mcp"));
    command
        .args(["update", "--config"])
        .arg(path)
        .env_remove("PET_TOKEN");
    command
}

#[test]
fn refresh_preserves_policy_only_for_matching_operations() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.yaml");
    fs::write(&path, CATALOG).unwrap();
    fs::write(dir.path().join("pets.yaml"), SPEC).unwrap();
    let preview = update(&path).arg("--dry-run").output().unwrap();
    assert!(preview.status.success(), "{preview:?}");
    let report = String::from_utf8(preview.stdout).unwrap();
    for change in [
        "Added added",
        "Changed moved",
        "Changed changed",
        "Removed removed from profile retired",
    ] {
        assert!(report.contains(change), "{report}");
    }
    assert_eq!(fs::read_to_string(&path).unwrap(), CATALOG);

    let result = update(&path).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    let before: Value = serde_yaml_ng::from_str(CATALOG).unwrap();
    let after: Value = serde_yaml_ng::from_slice(&fs::read(&path).unwrap()).unwrap();
    for field in ["spec", "name", "connection"] {
        assert_eq!(after[field], before[field]);
    }
    let tools = &after["tools"];
    for id in ["read", "hidden"] {
        assert_eq!(tools[id], before["tools"][id]);
    }
    assert!(tools.get("removed").is_none());
    assert_eq!(tools["added"]["enabled"], false);
    assert_eq!(tools["moved"]["path"], "/new");
    assert_eq!(tools["changed"]["method"], "DELETE");
    for id in ["moved", "changed"] {
        assert_eq!(tools[id]["enabled"], false);
        assert_eq!(tools[id]["confirmation"], "required");
    }
    assert_eq!(
        after["profiles"],
        json!({"staff":["read","hidden"],"retired":[]})
    );

    let annotated = format!(
        "# Preserve this comment on a no-op\n{}",
        fs::read_to_string(&path).unwrap()
    );
    fs::write(&path, &annotated).unwrap();
    let second = update(&path).output().unwrap();
    assert!(second.status.success(), "{second:?}");
    assert_eq!(fs::read_to_string(&path).unwrap(), annotated);
}

#[test]
fn postman_rename_never_inherits_access_in_json_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.json");
    let mut catalog: Value = serde_yaml_ng::from_str(CATALOG).unwrap();
    catalog["spec"] = json!("collection.json");
    fs::write(&path, catalog.to_string()).unwrap();
    let spec = json!({
        "info":{"schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
        "item":[{"name":"folder","item":[
            {"name":"renamed","request":{"method":"GET","url":"https://other.example.com/pets"}}
        ]}]
    });
    fs::write(dir.path().join("collection.json"), spec.to_string()).unwrap();
    let result = update(&path).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    let after: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(after["tools"]["renamed"]["enabled"], false);
    assert_eq!(after["profiles"], json!({"staff":[],"retired":[]}));
    assert!(update(&path).output().unwrap().status.success());
}

#[test]
fn failed_refresh_never_overwrites_the_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.yaml");
    fs::write(&path, CATALOG).unwrap();
    let unsupported = SPEC.replace(
        "operationId: read",
        "operationId: read, parameters: [{in: header, name: X-Required}]",
    );
    let ambiguous = SPEC.replace("operationId: added", "operationId: read");
    for invalid in [
        "openapi: [",
        "openapi: 3.1.0\npaths: {}",
        &unsupported,
        &ambiguous,
    ] {
        fs::write(dir.path().join("pets.yaml"), invalid).unwrap();
        let result = update(&path).output().unwrap();
        assert!(!result.status.success(), "{result:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), CATALOG);
    }
}
