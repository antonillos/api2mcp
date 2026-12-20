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

fn opencode_command(root: &std::path::Path, flags: &[&str]) -> Command {
    opencode_command_for(root, "install", flags)
}

fn update_opencode(root: &std::path::Path, flags: &[&str]) -> std::process::Output {
    opencode_command_for(root, "update", flags)
        .output()
        .unwrap()
}

fn opencode_command_for(root: &std::path::Path, action: &str, flags: &[&str]) -> Command {
    let root = root.canonicalize().unwrap();
    let catalog = root.join("catalog.yaml");
    fs::write(&catalog, "name: example\n").unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_api2mcp"));
    command
        .args(["agent", action, "opencode", "--config"])
        .arg(catalog)
        .args(flags)
        .env("HOME", &root)
        .env("XDG_CONFIG_HOME", &root);
    command
}

fn install_opencode(root: &std::path::Path, flags: &[&str]) -> std::process::Output {
    opencode_command(root, flags).output().unwrap()
}

fn authenticated_catalog(mut command: Command, root: &std::path::Path) -> Command {
    fs::write(
        root.join("catalog.yaml"),
        r#"name: example
spec: definition.yaml
environments:
  pre:
    url: https://pre.example.com
    headers:
      Authorization: Bearer {env:PRE_TOKEN}
    allow: [getItem]
  prod:
    url: https://prod.example.com
    headers:
      Authorization: Bearer {env:PROD_TOKEN}
    allow: [getItem]
tools:
  getItem:
    method: GET
    path: /item
    enabled: true
"#,
    )
    .unwrap();
    command
        .env("PRE_TOKEN", "fake-pre-value")
        .env_remove("PROD_TOKEN");
    command
}

#[test]
fn opencode_print_and_install_map_only_catalog_variable_names() {
    let dir = tempfile::tempdir().unwrap();
    let output = authenticated_catalog(opencode_command(dir.path(), &["--print"]), dir.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let expected =
        serde_json::json!({"PRE_TOKEN":"{env:PRE_TOKEN}", "PROD_TOKEN":"{env:PROD_TOKEN}"});
    let printed: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        printed["mcp"]["servers"]["api2mcp"]["environment"],
        expected
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("fake-pre-value"));

    let output = authenticated_catalog(opencode_command(dir.path(), &[]), dir.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let config = fs::read(dir.path().join("opencode/opencode.json")).unwrap();
    let installed: serde_json::Value = serde_json::from_slice(&config).unwrap();
    assert_eq!(printed, installed);
}

#[test]
fn opencode_alias_is_printed_installed_and_preserved_on_update() {
    let dir = tempfile::tempdir().unwrap();
    let run = |action, flags: &[&str]| {
        let command = opencode_command_for(dir.path(), action, flags);
        authenticated_catalog(command, dir.path()).output().unwrap()
    };
    let printed = run(
        "install",
        &["--print", "--env-alias", "PRE_TOKEN=SESSION_PRE"],
    );
    assert!(printed.status.success(), "{printed:?}");
    let printed: serde_json::Value = serde_json::from_slice(&printed.stdout).unwrap();
    assert_eq!(
        printed["mcp"]["servers"]["api2mcp"]["environment"],
        serde_json::json!({"PRE_TOKEN":"{env:SESSION_PRE}", "PROD_TOKEN":"{env:PROD_TOKEN}"})
    );

    let aliases = [
        "--env-alias",
        "PRE_TOKEN=SESSION_PRE",
        "--env-alias",
        "PROD_TOKEN=SESSION_PROD",
    ];
    assert!(run("install", &aliases).status.success());
    let path = dir.path().join("opencode/opencode.json");
    let registered = fs::read(&path).unwrap();
    let actual: serde_json::Value = serde_json::from_slice(&registered).unwrap();
    assert_eq!(
        actual["mcp"]["servers"]["api2mcp"]["environment"],
        serde_json::json!({"PRE_TOKEN":"{env:SESSION_PRE}", "PROD_TOKEN":"{env:SESSION_PROD}"})
    );
    assert!(run("install", &aliases).status.success());
    assert!(run("update", &[]).status.success());

    let conflict = run("install", &["--env-alias", "PRE_TOKEN=OTHER_PRE"]);
    assert!(!conflict.status.success());
    assert!(
        String::from_utf8_lossy(&conflict.stderr)
            .contains("Conflicting OpenCode environment mapping")
    );
    assert_eq!(fs::read(path).unwrap(), registered);
}

#[test]
fn invalid_opencode_aliases_leave_client_configuration_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let client = dir.path().join("opencode");
    fs::create_dir(&client).unwrap();
    let path = client.join("opencode.json");
    let original = r#"{"model":"provider/model"}"#;
    fs::write(&path, original).unwrap();

    let duplicate: &[&str] = &[
        "--env-alias",
        "PRE_TOKEN=FIRST",
        "--env-alias",
        "PRE_TOKEN=SECOND",
    ];
    for (flags, diagnostic) in [
        (
            &["--env-alias", "PRE_TOKEN"][..],
            "Expected CATALOG_VAR=OPENCODE_VAR",
        ),
        (
            &["--env-alias", "PRE_TOKEN=INVALID-NAME"],
            "Invalid environment variable name",
        ),
        (
            &["--env-alias", "MISSING=SESSION_PRE"],
            "not a catalog credential variable",
        ),
        (
            &["--env-alias", "PRE_TOKEN=PRE_TOKEN"],
            "requires different",
        ),
        (duplicate, "Duplicate --env-alias target"),
    ] {
        let output = authenticated_catalog(opencode_command(dir.path(), flags), dir.path())
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(diagnostic),
            "{output:?}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }
}

#[test]
fn codex_install_rejects_env_alias() {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .args([
            "agent",
            "install",
            "codex",
            "--config",
            "catalog.yaml",
            "--env-alias",
            "PRE_TOKEN=SESSION_PRE",
        ])
        .env("CODEX_HOME", dir.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("--env-alias is supported only for OpenCode")
    );
    assert!(!dir.path().join("config.toml").exists());
}

#[test]
fn opencode_update_adds_missing_references_and_preserves_custom_mappings() {
    let dir = tempfile::tempdir().unwrap();
    let client = dir.path().join("opencode");
    fs::create_dir(&client).unwrap();
    let config = client.join("opencode.jsonc");
    let original = r#"{"mcp":{"servers":{"api2mcp":{
        "command":["/old/api2mcp","serve","--config","old.yaml"],
        "type":"local","enabled":false,
        "environment":{/* retained */ "PRE_TOKEN":"{file:pre-token}","OTHER":"custom"},
    }}}}"#;
    fs::write(&config, original).unwrap();
    let run = || {
        let command = opencode_command_for(dir.path(), "update", &[]);
        authenticated_catalog(command, dir.path()).output().unwrap()
    };
    let output = run();
    assert!(output.status.success(), "{output:?}");
    let updated = fs::read_to_string(&config).unwrap();
    assert!(updated.contains(r#""environment":{"PROD_TOKEN": "{env:PROD_TOKEN}",/* retained */ "PRE_TOKEN":"{file:pre-token}","OTHER":"custom"}"#));
    assert!(updated.contains(r#""type":"local","enabled":false"#));
    assert!(!updated.contains("/old/api2mcp"));
    assert!(!updated.contains("old.yaml"));
    assert!(run().status.success());
    assert_eq!(fs::read_to_string(&config).unwrap(), updated);

    let malformed = original.replace(
        r#""environment":{/* retained */ "PRE_TOKEN":"{file:pre-token}","OTHER":"custom"}"#,
        r#""environment":false"#,
    );
    fs::write(&config, &malformed).unwrap();
    let rejected = run();
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr)
            .contains("Conflicting OpenCode environment mapping")
    );
    assert_eq!(fs::read_to_string(&config).unwrap(), malformed);
}

#[test]
fn opencode_file_choice_edits_only_selected_file_and_refuses_sibling_name() {
    let dir = tempfile::tempdir().unwrap();
    let client = dir.path().join("opencode");
    fs::create_dir(&client).unwrap();
    let json = client.join("opencode.json");
    let jsonc = client.join("opencode.jsonc");
    fs::write(&json, "{}").unwrap();
    fs::write(&jsonc, "{ /* retain */ }").unwrap();

    for (choice, target, sibling) in [("json", &json, &jsonc), ("jsonc", &jsonc, &json)] {
        let flags = ["--opencode-file", choice, "--name", choice];
        let original_sibling = fs::read(sibling).unwrap();
        let original_target = fs::read_to_string(target).unwrap();
        let installed = install_opencode(dir.path(), &flags);
        assert!(installed.status.success(), "{installed:?}");
        let updated = fs::read_to_string(target).unwrap();
        assert!(updated.ends_with(&original_target[1..]));
        assert!(updated.contains(&format!("\"{choice}\":")));
        assert_eq!(fs::read(sibling).unwrap(), original_sibling);

        let conflicting = install_opencode(
            dir.path(),
            &[
                "--opencode-file",
                if choice == "json" { "jsonc" } else { "json" },
                "--name",
                choice,
            ],
        );
        assert!(!conflicting.status.success());
        assert!(
            String::from_utf8_lossy(&conflicting.stderr)
                .contains("other global configuration file")
        );
        assert_eq!(fs::read(sibling).unwrap(), original_sibling);
        assert_eq!(fs::read_to_string(target).unwrap(), updated);
    }
}

#[test]
fn opencode_file_choice_requires_the_selected_file_to_exist() {
    let dir = tempfile::tempdir().unwrap();
    let client = dir.path().join("opencode");
    fs::create_dir(&client).unwrap();
    let json = client.join("opencode.json");
    let jsonc = client.join("opencode.jsonc");
    fs::write(&json, "{}").unwrap();

    let missing = install_opencode(dir.path(), &["--opencode-file", "jsonc"]);
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr)
            .contains("Selected OpenCode configuration file does not exist")
    );
    assert_eq!(fs::read_to_string(&json).unwrap(), "{}");
    assert!(!jsonc.exists());
    assert!(
        install_opencode(dir.path(), &["--opencode-file", "json"])
            .status
            .success()
    );
}

#[test]
fn codex_install_rejects_opencode_file_choice() {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .args([
            "agent",
            "install",
            "codex",
            "--config",
            "catalog.yaml",
            "--opencode-file",
            "json",
        ])
        .env("CODEX_HOME", dir.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("supported only for OpenCode"));
    assert!(!dir.path().join("config.toml").exists());
}

#[test]
fn opencode_merges_existing_json_and_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let client = dir.path().join("opencode");
    fs::create_dir(&client).unwrap();
    let config = client.join("opencode.json");
    let original = r#"{"mcp":{"servers":{"other":{"type":"remote","url":"https://example.com"}}}}"#;
    fs::write(&config, original).unwrap();
    let result = install_opencode(dir.path(), &[]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let contents = fs::read_to_string(&config).unwrap();
    let value: serde_json::Value = serde_json::from_str(&contents).unwrap();
    assert_eq!(value["mcp"]["servers"]["other"]["type"], "remote");
    assert_eq!(value["mcp"]["servers"]["api2mcp"]["type"], "local");
    assert!(install_opencode(dir.path(), &[]).status.success());
    assert_eq!(fs::read_to_string(config).unwrap(), contents);
}

#[test]
fn concurrent_opencode_installs_keep_both_entries_in_existing_config() {
    for filename in ["opencode.json", "opencode.jsonc"] {
        let dir = tempfile::tempdir().unwrap();
        let client = dir.path().join("opencode");
        fs::create_dir(&client).unwrap();
        let path = client.join(filename);
        fs::write(&path, r#"{"model":"provider/model"}"#).unwrap();
        let mut first = opencode_command(dir.path(), &["--name", "first"])
            .spawn()
            .unwrap();
        let mut second = opencode_command(dir.path(), &["--name", "second"])
            .spawn()
            .unwrap();
        assert!(first.wait().unwrap().success());
        assert!(second.wait().unwrap().success());
        let value: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(value["model"], "provider/model");
        assert_eq!(value["mcp"]["servers"]["first"]["type"], "local");
        assert_eq!(value["mcp"]["servers"]["second"]["type"], "local");
    }
}

#[test]
fn opencode_creates_file_then_adds_missing_jsonc_objects() {
    let dir = tempfile::tempdir().unwrap();
    assert!(install_opencode(dir.path(), &[]).status.success());
    let client = dir.path().join("opencode");
    let json = client.join("opencode.json");
    let expected = fs::read_to_string(&json).unwrap();
    fs::remove_file(json).unwrap();
    let jsonc = client.join("opencode.jsonc");
    for original in ["{ /* inside root */ }", r#"{"mcp": { /* inside MCP */ }}"#] {
        fs::write(&jsonc, original).unwrap();
        assert!(install_opencode(dir.path(), &[]).status.success());
        let contents = fs::read_to_string(&jsonc).unwrap();
        assert!(contents.contains("/* inside "));
        assert!(install_opencode(dir.path(), &[]).status.success());
        assert_eq!(fs::read_to_string(&jsonc).unwrap(), contents);
        let clean = contents
            .replace("/* inside root */", "")
            .replace("/* inside MCP */", "");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&clean).unwrap(),
            serde_json::from_str::<serde_json::Value>(&expected).unwrap()
        );
    }
}

#[test]
fn opencode_accepts_comments_and_trailing_commas_only_in_jsonc() {
    let dir = tempfile::tempdir().unwrap();
    let client = dir.path().join("opencode");
    fs::create_dir(&client).unwrap();
    let json = client.join("opencode.json");
    let jsonc = client.join("opencode.jsonc");
    for original in [
        r#"{/* retained comment */ "model": "provider/model"}"#,
        r#"{"model": "provider/model",}"#,
    ] {
        fs::write(&json, original).unwrap();
        let rejected = install_opencode(dir.path(), &[]);
        assert!(!rejected.status.success());
        let stderr = String::from_utf8_lossy(&rejected.stderr);
        assert!(stderr.contains("Invalid OpenCode configuration"));
        assert_eq!(fs::read_to_string(&json).unwrap(), original);

        fs::rename(&json, &jsonc).unwrap();
        let accepted = install_opencode(dir.path(), &[]);
        assert!(accepted.status.success());
        let updated = fs::read_to_string(&jsonc).unwrap();
        assert!(updated.contains(r#""api2mcp""#));
        assert!(updated.ends_with(&original[1..]));
        assert!(!json.exists());
        fs::remove_file(&jsonc).unwrap();
    }
}

#[test]
fn opencode_update_changes_only_command_strings_in_jsonc() {
    let dir = tempfile::tempdir().unwrap();
    let client = dir.path().join("opencode");
    fs::create_dir(&client).unwrap();
    let config = client.join("opencode.jsonc");
    let original = r#"{
  // preserve config
  "mcp": {"servers": {"api2mcp": {
    "type": "local", "command": ["/old/api2mcp", /* preserve command comment */ "serve", "--config", "/old/catalog.yaml",],
    "disabled": true, "environment": {"SETTING": "value"},
  }}},
}
"#;
    fs::write(&config, original).unwrap();
    assert!(!install_opencode(dir.path(), &[]).status.success());
    assert_eq!(fs::read_to_string(&config).unwrap(), original);
    let result = update_opencode(dir.path(), &[]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_api2mcp"))
        .canonicalize()
        .unwrap();
    let catalog = dir.path().join("catalog.yaml").canonicalize().unwrap();
    let expected = original
        .replace(r#""/old/api2mcp""#, &serde_json::json!(exe).to_string())
        .replace(
            r#""/old/catalog.yaml""#,
            &serde_json::json!(catalog).to_string(),
        );
    assert_eq!(fs::read_to_string(&config).unwrap(), expected);
    assert!(update_opencode(dir.path(), &[]).status.success());
    assert_eq!(fs::read_to_string(&config).unwrap(), expected);
    assert!(!client.join("opencode.json").exists());
}

#[test]
fn opencode_selected_update_changes_only_command_paths() {
    let dir = tempfile::tempdir().unwrap();
    let client = dir.path().join("opencode");
    fs::create_dir(&client).unwrap();
    let json = client.join("opencode.json");
    let jsonc = client.join("opencode.jsonc");
    let original = r#"{"mcp":{"servers":{"api2mcp":{"type":"local","command":["/old/api2mcp","serve","--config","/old/catalog.yaml"],"enabled":false}}}}"#;
    let sibling_contents =
        r#"{"mcp":{"servers":{"other":{"type":"remote","url":"https://example.com"}}}}"#;
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_api2mcp"))
        .canonicalize()
        .unwrap();

    for (choice, target, sibling) in [("json", &json, &jsonc), ("jsonc", &jsonc, &json)] {
        let original = if choice == "jsonc" {
            original.replace(r#""serve""#, r#"/* keep */ "serve""#)
        } else {
            original.to_owned()
        };
        fs::write(target, &original).unwrap();
        fs::write(sibling, sibling_contents).unwrap();

        let flags = ["--opencode-file", choice];
        assert!(!update_opencode(dir.path(), &[]).status.success());
        assert_eq!(fs::read_to_string(target).unwrap(), original);
        let result = update_opencode(dir.path(), &flags);
        assert!(result.status.success(), "{result:?}");
        let catalog = dir.path().join("catalog.yaml").canonicalize().unwrap();
        let expected = original
            .replace(r#""/old/api2mcp""#, &serde_json::json!(exe).to_string())
            .replace(
                r#""/old/catalog.yaml""#,
                &serde_json::json!(catalog).to_string(),
            );
        assert_eq!(fs::read_to_string(target).unwrap(), expected);
        assert_eq!(fs::read_to_string(sibling).unwrap(), sibling_contents);
    }
}

#[test]
fn opencode_selected_update_rejects_missing_foreign_remote_and_duplicate_registrations() {
    let dir = tempfile::tempdir().unwrap();
    let client = dir.path().join("opencode");
    fs::create_dir(&client).unwrap();
    let json = client.join("opencode.json");
    let jsonc = client.join("opencode.jsonc");
    let own = r#"{"mcp":{"servers":{"api2mcp":{"type":"local","command":["api2mcp","serve","--config","old"]}}}}"#;
    let remote = r#"{"mcp":{"servers":{"api2mcp":{"type":"remote","url":"https://example.com"}}}}"#;
    let foreign = own.replace(r#"["api2mcp""#, r#"["other""#);

    for (selected, sibling, error) in [
        ("{}", "{}", "registration does not exist"),
        (&foreign, "{}", "Conflicting OpenCode registration"),
        (remote, "{}", "Conflicting OpenCode registration"),
        (own, remote, "other global configuration file"),
    ] {
        fs::write(&json, sibling).unwrap();
        fs::write(&jsonc, selected).unwrap();
        let result = update_opencode(dir.path(), &["--opencode-file", "jsonc"]);
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(error),
            "{result:?}"
        );
        assert_eq!(fs::read_to_string(&json).unwrap(), sibling);
        assert_eq!(fs::read_to_string(&jsonc).unwrap(), selected);
    }

    fs::remove_file(&jsonc).unwrap();
    let result = update_opencode(dir.path(), &["--opencode-file", "jsonc"]);
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr)
            .contains("Selected OpenCode configuration file does not exist")
    );
    assert_eq!(fs::read_to_string(&json).unwrap(), remote);
    assert!(!jsonc.exists());
}

#[test]
fn opencode_rejects_conflicts_invalid_types_and_duplicate_keys_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let client = dir.path().join("opencode");
    fs::create_dir(&client).unwrap();
    let config = client.join("opencode.jsonc");
    for original in [
        r#"{"mcp":{"servers":{"api2mcp":{"type":"remote","url":"https://example.com"}}}}"#,
        r#"{"mcp":{"servers":{"api2mcp":{"type":"local","command":["other","serve","--config","old"]}}}}"#,
        r#"{"mcp":{"servers":{"api2mcp":{"type":"local","command":["api2mcp","inspect","--config","old"]}}}}"#,
        r#"{"mcp":{"servers":{"api2mcp":{"type":"local","command":["api2mcp"]}}}}"#,
        r#"{"mcp":{"servers":{"api2mcp":{"type":"local","command":"api2mcp"}}}}"#,
        r#"{"mcp":{"servers":{"api2mcp":{"type":"local","command":[],"command":[]}}}}"#,
        r#"{"mcp":{"servers":[]}}"#,
        r#"{"mcp":{},"\u006dcp":{}}"#,
        r#"{"mcp":{"servers":{"api2mcp":{"type":"local","type":"remote"}}}}"#,
        r#"{"mcp":{} "other":true}"#,
        r#"{"mcp":{},"broken":[}"#,
    ] {
        fs::write(&config, original).unwrap();
        assert!(
            !install_opencode(dir.path(), &[]).status.success(),
            "install accepted conflict: {original}"
        );
        assert!(
            !update_opencode(dir.path(), &[]).status.success(),
            "update accepted foreign registration: {original}"
        );
        assert_eq!(fs::read_to_string(&config).unwrap(), original);
    }
}

#[test]
fn opencode_rejects_two_global_files() {
    let dir = tempfile::tempdir().unwrap();
    let client = dir.path().join("opencode");
    fs::create_dir(&client).unwrap();
    let json = client.join("opencode.json");
    let jsonc = client.join("opencode.jsonc");
    fs::write(&json, "{}").unwrap();
    fs::write(&jsonc, "{/* existing */}").unwrap();
    assert!(!install_opencode(dir.path(), &[]).status.success());
    assert_eq!(fs::read_to_string(json).unwrap(), "{}");
    assert_eq!(fs::read_to_string(jsonc).unwrap(), "{/* existing */}");
}

#[cfg(unix)]
#[test]
fn opencode_allows_symlink_ancestor_but_rejects_symlink_directory_and_lock() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("actual");
    let alias = dir.path().join("alias");
    fs::create_dir(&target).unwrap();
    symlink(&target, &alias).unwrap();
    let xdg = alias.join("config");
    let run = || {
        opencode_command(dir.path(), &[])
            .env("XDG_CONFIG_HOME", &xdg)
            .output()
            .unwrap()
    };
    let client = target.join("config/opencode");
    let result = run();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let config = client.join("opencode.json");
    let original = fs::read_to_string(&config).unwrap();

    let lock = client.join(".api2mcp-install.lock");
    fs::remove_file(&lock).unwrap();
    let missing = dir.path().join("missing-lock-target");
    symlink(&missing, &lock).unwrap();
    assert!(!run().status.success());
    assert!(!missing.exists());
    assert!(lock.is_symlink());
    assert_eq!(fs::read_to_string(&config).unwrap(), original);

    fs::remove_file(&lock).unwrap();
    let moved = target.join("moved-opencode");
    fs::rename(&client, &moved).unwrap();
    symlink(&moved, &client).unwrap();
    assert!(!run().status.success());
    assert!(client.is_symlink());
    assert_eq!(
        fs::read_to_string(moved.join("opencode.json")).unwrap(),
        original
    );
}

#[cfg(unix)]
#[test]
fn opencode_rejects_symlink_config() {
    let dir = tempfile::tempdir().unwrap();
    let client = dir.path().join("opencode");
    fs::create_dir(&client).unwrap();
    let target = dir.path().join("target.json");
    let config = client.join("opencode.json");
    std::os::unix::fs::symlink(&target, &config).unwrap();
    assert!(!install_opencode(dir.path(), &[]).status.success());
    assert!(!target.exists());
    assert!(config.is_symlink());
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

#[test]
fn update_requires_an_existing_registration() {
    let dir = tempfile::tempdir().unwrap();
    let absent = update_opencode(dir.path(), &[]);
    assert!(!absent.status.success());
    assert!(
        String::from_utf8_lossy(&absent.stderr).contains("OpenCode registration does not exist")
    );
    let client = dir.path().join("opencode");
    let config = client.join("opencode.json");
    assert!(!config.exists());

    let original = r#"{"mcp":{"servers":{"other":{"type":"remote","url":"https://example.com"}}}}"#;
    fs::write(&config, original).unwrap();
    let missing = update_opencode(dir.path(), &[]);
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("OpenCode registration does not exist")
    );
    assert_eq!(fs::read_to_string(config).unwrap(), original);
}

#[test]
fn opencode_update_changes_only_command_strings_in_json() {
    let dir = tempfile::tempdir().unwrap();
    let client = dir.path().join("opencode");
    fs::create_dir(&client).unwrap();
    let config = client.join("opencode.json");
    let original = r#"{"model":"provider/model","mcp":{"servers":{"api2mcp":{"type":"local","command":["/old/api2mcp","serve","--config","/old/catalog.yaml"],"disabled":true,"environment":{"SETTING":"value"}}}}}"#;
    fs::write(&config, original).unwrap();
    let result = update_opencode(dir.path(), &[]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_api2mcp"))
        .canonicalize()
        .unwrap();
    let catalog = dir.path().join("catalog.yaml").canonicalize().unwrap();
    let expected = original
        .replace(r#""/old/api2mcp""#, &serde_json::json!(exe).to_string())
        .replace(
            r#""/old/catalog.yaml""#,
            &serde_json::json!(catalog).to_string(),
        );
    assert_eq!(fs::read_to_string(config).unwrap(), expected);
}

#[test]
fn agent_help_exposes_install_and_update_without_obsolete_flag() {
    let output = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .args(["agent", "--help"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(help.contains("install"));
    assert!(help.contains("update"));
    assert!(!help.contains("--update"));

    let install = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .args(["agent", "install", "--help"])
        .output()
        .unwrap();
    assert!(install.status.success());
    let install_help = String::from_utf8_lossy(&install.stdout);
    assert!(install_help.contains("--print"));
    assert!(!install_help.contains("--update"));

    let update = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .args(["agent", "update", "--help"])
        .output()
        .unwrap();
    assert!(update.status.success());
    assert!(
        String::from_utf8_lossy(&update.stdout)
            .contains("existing local api2mcp OpenCode registration")
    );
}

#[test]
fn update_explicitly_rejects_codex() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = dir.path().join("catalog.yaml");
    fs::write(&catalog, "name: example\n").unwrap();
    let home = dir.path().join("codex");
    let output = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .args(["agent", "update", "codex", "--config"])
        .arg(&catalog)
        .env("CODEX_HOME", &home)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("Update is supported only for OpenCode")
    );
    assert!(!home.join("config.toml").exists());
}

#[test]
fn install_rejects_invalid_names_and_catalogs_without_writing_config() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = dir.path().join("catalog.yaml");
    fs::write(&catalog, "name: example\n").unwrap();
    let home = dir.path().join("codex");
    let missing = dir.path().join("missing.yaml");
    for (name, path, expected) in [
        (
            "bad name",
            catalog.as_path(),
            "Invalid MCP registration name",
        ),
        ("api2mcp", missing.as_path(), "Cannot resolve catalog"),
        ("api2mcp", dir.path(), "Catalog must be a file"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
            .args(["agent", "install", "codex", "--config"])
            .arg(path)
            .args(["--name", name])
            .env("CODEX_HOME", &home)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!home.exists());
    }
}

#[test]
fn install_rejects_obsolete_update_flag() {
    let dir = tempfile::tempdir().unwrap();
    let output = install_opencode(dir.path(), &["--update"]);
    assert!(!output.status.success());
}

fn remove_opencode(root: &std::path::Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .args(["agent", "remove", "opencode", "--name", "target"])
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root)
        .output()
        .unwrap()
}

const LOCAL_TARGET: &str =
    r#""target":{"type":"local","command":["/old/api2mcp","serve","--config","missing.yaml"]}"#;

#[test]
fn remove_opencode_finds_unique_entry_when_both_global_files_exist() {
    let temp = tempfile::tempdir().unwrap();
    let client = temp.path().join("opencode");
    fs::create_dir(&client).unwrap();
    let plain = client.join("opencode.json");
    let commented = client.join("opencode.jsonc");
    fs::write(
        &plain,
        format!(r#"{{"mcp":{{"servers":{{{LOCAL_TARGET},"other":false}}}}}}"#),
    )
    .unwrap();
    let sibling = "{ /* keep */ \"model\":\"provider/model\", }";
    fs::write(&commented, sibling).unwrap();

    let result = remove_opencode(temp.path());
    assert!(result.status.success(), "{:?}", result);
    assert_eq!(
        fs::read_to_string(plain).unwrap(),
        r#"{"mcp":{"servers":{"other":false}}}"#
    );
    assert_eq!(fs::read_to_string(commented).unwrap(), sibling);
}

#[test]
fn remove_opencode_preserves_jsonc_comments_and_valid_separators() {
    let temp = tempfile::tempdir().unwrap();
    let client = temp.path().join("opencode");
    fs::create_dir(&client).unwrap();
    let commented = client.join("opencode.jsonc");
    for (before, after) in [
        ("", " /* comma, in comment */ ,"),
        (
            "\"other\":false /* keep, before */ , /* keep, after */ ",
            "",
        ),
        ("\"other\":false, ", " // keep, after\n,"),
    ] {
        let input = format!("{{\"mcp\":{{\"servers\":{{{before}{LOCAL_TARGET}{after}}}}}}}");
        let expected = match (before, after) {
            ("", _) => "{\"mcp\":{\"servers\":{ /* comma, in comment */ }}}",
            (_, "") => {
                "{\"mcp\":{\"servers\":{\"other\":false /* keep, before */  /* keep, after */ }}}"
            }
            _ => "{\"mcp\":{\"servers\":{\"other\":false,  // keep, after\n}}}",
        };
        fs::write(&commented, input).unwrap();
        let result = remove_opencode(temp.path());
        assert!(result.status.success(), "{:?}", result);
        assert_eq!(fs::read_to_string(&commented).unwrap(), expected);
    }
}

#[test]
fn remove_opencode_leaves_missing_config_directory_absent() {
    let temp = tempfile::tempdir().unwrap();
    let result = remove_opencode(temp.path());
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("does not exist"));
    assert!(!temp.path().join("opencode").exists());
}

#[test]
fn remove_opencode_refuses_missing_ambiguous_and_foreign_entries() {
    let temp = tempfile::tempdir().unwrap();
    let client = temp.path().join("opencode");
    fs::create_dir(&client).unwrap();
    let plain = client.join("opencode.json");
    let commented = client.join("opencode.jsonc");
    let local = format!(r#"{{"mcp":{{"servers":{{{LOCAL_TARGET}}}}}}}"#);
    let sibling = "{ /* keep */ }";
    let foreign = r#"{"mcp":{"servers":{"target":{"type":"local","command":["other","serve","--config","missing.yaml"]}}}}"#;
    for (input, other, expected) in [
        ("{}", sibling, "does not exist"),
        (r#"{"mcp":{}}"#, sibling, "does not exist"),
        (r#"{"mcp":{"servers":{}}}"#, sibling, "does not exist"),
        (
            local.as_str(),
            local.as_str(),
            "both global configuration files",
        ),
        (foreign, sibling, "Conflicting OpenCode registration"),
    ] {
        fs::write(&plain, input).unwrap();
        fs::write(&commented, other).unwrap();
        let result = remove_opencode(temp.path());
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains(expected));
        assert_eq!(fs::read_to_string(&plain).unwrap(), input);
        assert_eq!(fs::read_to_string(&commented).unwrap(), other);
    }
}
