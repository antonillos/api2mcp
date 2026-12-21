use super::{Source, load};
use serde_json::json;

#[test]
fn legacy_dotted_approval_does_not_authorize_an_identically_named_environment_tool() {
    let directory = tempfile::tempdir().unwrap();
    let config = directory.path().join("catalog.yaml");
    std::fs::write(&config, "").unwrap();
    let source = Source::new(&crate::Args {
        config: Some(config),
        ..Default::default()
    })
    .unwrap();
    let path = directory
        .path()
        .join("api2mcp")
        .join("approvals")
        .join("grants.json");
    crate::storage::prepare(&path).unwrap();
    let stored = json!({
        "legacy-id": {
            "source": source,
            "operation": "production.getPet",
            "method": "GET",
            "base": "https://pets.example.test/",
            "route": "/pets/{id}"
        }
    });
    std::fs::write(&path, stored.to_string()).unwrap();
    let grants = load(&path).unwrap();
    let old = &grants["legacy-id"];

    let mut op = crate::import::operation(
        "production.getPet",
        "GET",
        "https://pets.example.test/",
        "/pets/{id}",
    )
    .unwrap();
    assert!(old == &source.grant(&op));
    assert_eq!(serde_json::to_value(old).unwrap(), stored["legacy-id"]);

    op.environment = Some("production".into());
    let current = source.grant(&op);
    assert!(old != &current);
    let value = serde_json::to_value(&current).unwrap();
    assert_eq!(value["environment"], "production");
    assert!(current == serde_json::from_value(value).unwrap());
}
