use std::{fs, sync::mpsc::sync_channel, thread};

use super::{LOCK_NAME, RegistrationMode, install, register_before_publish};

fn snippet(name: &str) -> String {
    serde_json::json!({"mcp": {"servers": {name: {"type": "local", "command": ["api2mcp", "serve", "--config", "catalog.yaml"]}}}}).to_string()
}

#[test]
fn opencode_installer_holds_lock_until_publication() {
    for filename in ["opencode.json", "opencode.jsonc"] {
        for mode in [RegistrationMode::Install, RegistrationMode::Update] {
            let temp = tempfile::tempdir().unwrap();
            let dir = temp.path().canonicalize().unwrap();
            let path = dir.join(filename);
            let original = if mode == RegistrationMode::Update {
                r#"{"model":"provider/model","mcp":{"servers":{"first":{"type":"local","command":["/old/api2mcp","serve","--config","/old/catalog.yaml"]}}}}"#
            } else {
                r#"{"model":"provider/model"}"#
            };
            fs::write(&path, original).unwrap();
            let (ready, start) = sync_channel(0);
            let (checked, result) = sync_channel(0);
            thread::scope(|scope| {
                let dir_ref = &dir;
                let contender = scope.spawn(move || {
                    start.recv().unwrap();
                    let attempt = fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(dir_ref.join(LOCK_NAME))
                        .map(|lock| lock.try_lock());
                    checked.send(attempt).unwrap();
                    install(dir_ref, "second", &snippet("second")).unwrap();
                });
                register_before_publish(&dir, "first", &snippet("first"), mode, move || {
                    ready.send(()).unwrap();
                    assert!(matches!(
                        result.recv().unwrap(),
                        Ok(Err(fs::TryLockError::WouldBlock))
                    ));
                })
                .unwrap();
                contender.join().unwrap();
            });
            let value: serde_json::Value =
                serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            assert_eq!(value["model"], "provider/model");
            assert_eq!(value["mcp"]["servers"]["first"]["type"], "local");
            assert_eq!(value["mcp"]["servers"]["second"]["type"], "local");
        }
    }
}

#[test]
fn installer_creates_updates_and_preserves_existing_registration() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let path = dir.join("opencode.json");
    install(&dir, "first", &snippet("first")).unwrap();
    let original = fs::read_to_string(&path).unwrap();
    install(&dir, "first", &snippet("first")).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    install(&dir, "second", &snippet("second")).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(value["mcp"]["servers"]["first"]["type"], "local");
    assert_eq!(value["mcp"]["servers"]["second"]["type"], "local");
}

#[test]
fn selected_registration_detects_sibling_change_before_publication() {
    let existing = snippet("first").replace("catalog.yaml", "old.yaml");
    for (mode, original) in [
        (RegistrationMode::Install, "{}"),
        (RegistrationMode::Update, existing.as_str()),
    ] {
        assert_selected_registration_detects_sibling_change(mode, original);
    }
}

fn assert_selected_registration_detects_sibling_change(mode: RegistrationMode, original: &str) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let path = dir.join("opencode.json");
    let sibling = dir.join("opencode.jsonc");
    fs::write(&path, original).unwrap();
    fs::write(&sibling, "{}").unwrap();
    let registration = snippet("first");
    let result = super::register_selected_before_publish(
        &dir,
        "first",
        &registration,
        super::OpenCodeFile::Json,
        mode,
        || fs::write(&sibling, &registration).unwrap(),
    );
    assert_eq!(result, Err(super::CHANGED));
    assert_eq!(fs::read_to_string(path).unwrap(), original);
    assert_eq!(fs::read_to_string(sibling).unwrap(), registration);
}

#[test]
fn remover_detects_new_registration_in_sibling_before_publication() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let path = dir.join("opencode.json");
    let sibling = dir.join("opencode.jsonc");
    let original = snippet("first");
    fs::write(&path, &original).unwrap();
    let result = super::remove_before_publish(&dir, "first", || {
        fs::write(&sibling, &original).unwrap();
    });
    assert_eq!(result, Err(super::CHANGED));
    assert_eq!(fs::read_to_string(path).unwrap(), original);
    assert_eq!(fs::read_to_string(sibling).unwrap(), original);
}

#[test]
fn installer_detects_changes_before_publication() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let path = dir.join("opencode.json");
    fs::write(&path, "{}").unwrap();
    let result = register_before_publish(
        &dir,
        "first",
        &snippet("first"),
        RegistrationMode::Install,
        || {
            fs::write(&path, r#"{"external":true}"#).unwrap();
        },
    );
    assert_eq!(result, Err(super::CHANGED));
    assert_eq!(fs::read_to_string(&path).unwrap(), r#"{"external":true}"#);
}

#[test]
fn merge_separates_install_and_update_semantics() {
    let entry = serde_json::json!({"type":"local", "command":["api2mcp","serve","--config","catalog.yaml"]});
    for input in ["{}", r#"{"mcp":{}}"#, r#"{"mcp":{"servers":{}}}"#] {
        let output = super::merge(input, "first", &entry, RegistrationMode::Install, false)
            .unwrap()
            .unwrap();
        let value: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(value["mcp"]["servers"]["first"], entry);
        assert_eq!(
            super::merge(input, "first", &entry, RegistrationMode::Update, false),
            Err(super::MISSING)
        );
    }
    let existing = r#"{"mcp":{"servers":{"first":{"type":"local","command":["api2mcp","serve","--config","old.yaml"]}}}}"#;
    assert_eq!(
        super::merge(existing, "first", &entry, RegistrationMode::Install, false),
        Err(super::CONFLICT)
    );
    let output = super::merge(existing, "first", &entry, RegistrationMode::Update, false)
        .unwrap()
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&output).unwrap();
    assert_eq!(value["mcp"]["servers"]["first"], entry);
    assert_eq!(
        super::merge(&output, "first", &entry, RegistrationMode::Update, false).unwrap(),
        None
    );
}

#[cfg(unix)]
#[test]
fn opencode_rejects_lock_replaced_with_another_regular_file() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let config = dir.join("opencode.json");
    fs::write(&config, "{}").unwrap();
    let result = register_before_publish(
        &dir,
        "first",
        &snippet("first"),
        RegistrationMode::Install,
        || {
            let lock = dir.join(LOCK_NAME);
            fs::rename(&lock, dir.join("old-lock")).unwrap();
            fs::File::create(lock).unwrap();
        },
    );
    assert_eq!(result, Err(super::CHANGED));
    assert_eq!(fs::read_to_string(config).unwrap(), "{}");
}
