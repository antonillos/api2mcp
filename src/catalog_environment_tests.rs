use super::Catalog;
use serde_json::{Value, json};
use std::path::Path;

fn catalog(environments: Value) -> Result<Catalog, &'static str> {
    let doc = json!({
        "name": "pets",
        "spec": "pets.json",
        "tools": {
            "getPet": {"method":"GET", "path":"/pets", "enabled":true, "confirmation":"required"},
            "deletePet": {"method":"DELETE", "path":"/pets", "enabled":true}
        },
        "profiles": {"read": ["getPet"]},
        "environments": environments
    });
    Catalog::parse(doc.to_string().as_bytes())
}

#[test]
fn rejects_invalid_environments_even_without_enabled_tools() {
    for invalid in [
        json!({}),
        json!({"a.b":{"url":"https://example.org", "allow":[]}}),
        json!({"prod":{"url":"https://example.org"}}),
        json!({"prod":{"url":"https://example.org", "allow":["unknown"]}}),
        json!({"prod":{"url":"https://example.org", "allow":[], "keychain":"service"}}),
        json!({"prod":{"url":"https://example.org", "allow":[], "headers":{"Authorization":"literal"}}}),
        json!({"prod":{"url":"http://example.org", "allow":[], "headers":{"Authorization":"Bearer {env:API_TOKEN}"}}}),
        json!({"prod":{"url":"https://example.org", "allow":[], "headers":{"Authorization":"Bearer {env:API_TOKEN}"}, "keychain":"service", "account":"user"}}),
        json!({("a".repeat(122)):{"url":"https://example.org", "allow":["getPet"]}}),
    ] {
        assert!(catalog(invalid).is_err());
    }
    for url in [
        "",
        "/relative",
        "https://user@example.org",
        "https://example.org/?query",
        "https://example.org/#fragment",
        "https://example.org/{region}",
        "https://example.org/white space",
    ] {
        assert!(catalog(json!({"prod":{"url":url, "allow":[]}})).is_err());
    }
}

#[test]
fn empty_scope_does_not_read_credentials_or_fall_back_to_default() {
    let mut config = catalog(json!({
        "prod": {"url":"https://example.org", "allow":["deletePet"],
                 "headers":{"Authorization":"Bearer {env:API2MCP_UNUSED_TOKEN}"}},
        "dev": {"url":"http://localhost", "allow":[]}
    }))
    .unwrap();
    let result = config.operations(Path::new("config.yaml"), Some("read"));
    assert_eq!(
        result.err().as_deref(),
        Some("No allowed operations in any environment")
    );
    for replace in [false, true] {
        assert!(config.set_token_env("NEW_TOKEN", replace).is_err());
    }
}

#[test]
fn selected_environment_keeps_confirmation_and_skips_unselected_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    std::fs::write(
        dir.path().join("pets.json"),
        json!({"openapi":"3.0.0","paths":{"/pets":{"get":{"operationId":"getPet"}}}}).to_string(),
    )
    .unwrap();
    let config = catalog(json!({
        "prod": {"url":"https://example.org", "allow":["deletePet"],
                 "headers":{"Authorization":"Bearer {env:API2MCP_UNUSED_TOKEN}"}},
        "dev": {"url":"http://localhost", "allow":["getPet"]}
    }))
    .unwrap();
    let ops = config.operations(&path, Some("read")).unwrap();
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0].name, "dev.getPet");
    assert!(ops[0].auth.is_none());
    assert!(ops[0].confirm && ops[0].require_each_call);
}

#[test]
fn update_revokes_changed_and_removed_environment_permissions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    std::fs::write(
        dir.path().join("pets.json"),
        json!({"openapi":"3.0.0","paths":{"/new":{"get":{"operationId":"getPet"}}}}).to_string(),
    )
    .unwrap();
    let mut config = catalog(json!({
        "prod": {"url":"https://example.org", "allow":["getPet","deletePet"]}
    }))
    .unwrap();
    let changes = config.update(&path).unwrap();
    for id in ["getPet", "deletePet"] {
        assert!(changes.contains(&format!("Removed {id} from environment prod")));
    }
    config.save(&path, true).unwrap();
    let saved = Catalog::read(&path).unwrap();
    assert!(saved.environments["prod"].allow.is_empty());
}
