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
        let names: Vec<_> = tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["health"]);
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
fn environment_selection_is_independent_and_lists_only_effective_operations() {
    let (catalog, mut expected) = catalog_with_environment_selection();
    catalog.run(
        "configure",
        &["--env", "staging", "--allow", "health", "--allow", "reset"],
    );
    expected["environments"]["staging"]["allow"] = json!(["health", "reset"]);
    assert_eq!(catalog.read(), expected);

    let staging = catalog.run("list", &["--env", "staging"]);
    assert!(staging.starts_with("Environment staging\n"), "{staging}");
    assert!(staging.contains("staging.health  GET "), "{staging}");
    assert!(!staging.contains("reset"), "{staging}");
    assert_eq!(
        catalog.run("list", &["--env", "production"]),
        "Environment production\n"
    );

    catalog.run("configure", &["--env", "production", "--allow", "health"]);
    expected["environments"]["production"]["allow"] = json!(["health"]);
    catalog.run("configure", &["--env", "staging", "--none"]);
    expected["environments"]["staging"]["allow"] = json!([]);
    assert_eq!(catalog.read(), expected);
    assert_eq!(
        catalog.run("list", &["--env", "staging"]),
        "Environment staging\n"
    );
    assert!(
        catalog
            .run("list", &["--env", "production"])
            .contains("production.health")
    );
}

#[test]
fn environment_selection_rejects_invalid_requests_without_writing() {
    let (catalog, mut config) = catalog_with_environment_selection();
    let long_id = "a".repeat(128);
    config["tools"][&long_id] = config["tools"]["health"].clone();
    fs::write(&catalog.0, serde_yaml_ng::to_string(&config).unwrap()).unwrap();
    let original = fs::read(&catalog.0).unwrap();
    let failures: &[(&str, &[&str], &str)] = &[
        ("list", &["--env", "unknown"], "Unknown environment"),
        (
            "configure",
            &["--env", "unknown", "--none"],
            "Unknown environment",
        ),
        (
            "configure",
            &["--env", "staging", "--allow", "unknown"],
            "Unknown operation ID",
        ),
        (
            "configure",
            &["--env", "staging", "--allow", &long_id],
            "Qualified tool name exceeds 128 characters",
        ),
        ("configure", &["--env", "staging"], "required"),
        (
            "configure",
            &["--env", "staging", "--none", "--allow", "health"],
            "cannot be used with",
        ),
        (
            "configure",
            &[
                "--env",
                "staging",
                "--none",
                "--token-env",
                "P2_TEST_UNUSED",
                "--replace-auth",
            ],
            "cannot be used with",
        ),
    ];
    for (action, args, expected) in failures {
        let output = catalog.command(action).args(*args).output().unwrap();
        assert!(!output.status.success(), "{output:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(expected), "{stderr}");
        assert_eq!(fs::read(&catalog.0).unwrap(), original);
    }
}

fn catalog_with_environment_selection() -> (Catalog, Value) {
    let catalog = Catalog::import("examples/collection.json");
    catalog.run("configure", &["--allow", "health"]);
    let mut config = catalog.read();
    config["environments"] = json!({
        "staging": {
            "url": "https://staging.example.invalid",
            "allow": ["reset"],
            "confirmation": "required",
            "headers": {"Authorization": "Bearer {env:P2_ENV_SELECTION_TOKEN}"},
        },
        "production": {
            "url": "https://production.example.invalid",
            "allow": ["reset"],
            "confirmation": "auto",
        },
    });
    config["profiles"] = json!({"reader": ["reset"]});
    fs::write(&catalog.0, serde_yaml_ng::to_string(&config).unwrap()).unwrap();
    (catalog, config)
}

#[test]
fn profile_restricts_listing_and_direct_invocation() {
    let catalog = Catalog::import("examples/collection.json");
    catalog.run("configure", &["--allow", "health", "--allow", "reset"]);
    let mut config = catalog.read();
    assert_eq!(config["tools"]["reset"]["enabled"], true);
    config["profiles"] = json!({"reader":["health"]});
    config["connection"]["doctor_path"] = json!("/status");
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

fn reply_from_environment(
    listener: std::net::TcpListener,
    environment: &'static str,
    expected_request: &'static str,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(&socket);
        let mut request = String::new();
        reader.read_line(&mut request).unwrap();
        assert_eq!(request, expected_request);
        for header in reader.lines() {
            if header.unwrap().is_empty() {
                break;
            }
        }
        let length = environment.len();
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {length}\r\n\r\n{environment}"
        )
        .unwrap();
    })
}

#[test]
fn stdio_routes_environment_tools_to_their_own_connections() {
    use std::net::TcpListener;

    let directory = tempfile::tempdir().unwrap();
    let spec = directory.path().join("pets.yaml");
    fs::write(
        &spec,
        r#"openapi: 3.1.0
info: {title: Pets, version: "1"}
servers: [{url: 'http://127.0.0.1:1'}]
paths:
  /pets/{id}:
    get:
      operationId: getPet
      parameters:
        - {name: id, in: path, required: true, schema: {type: string}}
      responses: {'200': {description: Pet}}
  /pets:
    get:
      operationId: listPets
      responses: {'200': {description: Pets}}
"#,
    )
    .unwrap();
    let catalog = Catalog::import(spec.to_str().unwrap());
    catalog.run("configure", &["--allow", "getPet", "--allow", "listPets"]);
    let mut config = catalog.read();
    let staging = TcpListener::bind("127.0.0.1:0").unwrap();
    let production = TcpListener::bind("127.0.0.1:0").unwrap();
    config["environments"] = json!({
        "staging": {
            "url": format!("http://{}", staging.local_addr().unwrap()),
            "allow": ["getPet"],
        },
        "production": {
            "url": format!("http://{}", production.local_addr().unwrap()),
            "allow": ["listPets"],
        },
    });
    config["profiles"] = json!({"reader": ["getPet", "listPets"]});
    fs::write(&catalog.0, serde_yaml_ng::to_string(&config).unwrap()).unwrap();

    let mut child = catalog
        .command("serve")
        .args(["--profile", "reader"])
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
    let mut names: Vec<_> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["production.listPets", "staging.getPet"]);

    let mut call = |id, name, arguments| {
        send(
            json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{
                "name":name,"arguments":arguments
            }}),
        )
    };
    let staging_worker = reply_from_environment(
        staging.try_clone().unwrap(),
        "staging",
        "GET /pets/42 HTTP/1.1\r\n",
    );
    let production_worker = reply_from_environment(
        production.try_clone().unwrap(),
        "production",
        "GET /pets HTTP/1.1\r\n",
    );
    let staging_result = call(3, "staging.getPet", json!({"id":"42"}));
    assert_eq!(
        staging_result["result"]["content"],
        json!([{"type":"text","text":"staging"}])
    );
    let production_result = call(4, "production.listPets", json!({}));
    assert_eq!(
        production_result["result"]["content"],
        json!([{"type":"text","text":"production"}])
    );
    staging_worker.join().unwrap();
    production_worker.join().unwrap();

    for (id, name) in [(5, "unknown.getPet"), (6, "production.getPet")] {
        let denied = call(id, name, json!({"id":"42"}));
        assert_eq!(denied["error"]["code"], -32602, "{denied}");
    }
    for listener in [staging, production] {
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    drop(stdin);
    assert!(child.wait().unwrap().success());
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

#[cfg(unix)]
#[test]
fn non_unicode_token_is_present_but_unusable() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let catalog = Catalog::import("examples/pets.yaml");
    catalog.run("configure", &["--allow", "getPet"]);
    let mut doc = catalog.read();
    doc["connection"]["url"] = json!("https://pets.example");
    fs::write(&catalog.0, serde_yaml_ng::to_string(&doc).unwrap()).unwrap();
    let token = OsStr::from_bytes(b"non-unicode-secret\xff");
    let output = catalog
        .command("configure")
        .args(["--token-env", "P2_NON_UNICODE"])
        .env("P2_NON_UNICODE", token)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Token environment variable P2_NON_UNICODE: available"));
    assert!(!stdout.contains("non-unicode-secret"));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("non-unicode-secret"));

    let output = catalog
        .command("validate")
        .env("P2_NON_UNICODE", token)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Token variable unavailable"));
    assert!(!stderr.contains("non-unicode-secret"));
}

#[test]
fn token_reference_is_secret_free_and_preserves_selection() {
    let catalog = Catalog::import("examples/pets.yaml");
    catalog.run("configure", &["--allow", "getPet"]);
    let mut doc = catalog.read();
    doc["connection"]["url"] = json!("https://pets.example");
    fs::write(&catalog.0, serde_yaml_ng::to_string(&doc).unwrap()).unwrap();
    let output = catalog
        .command("configure")
        .args(["--token-env", "P2_TOKEN"])
        .env("P2_TOKEN", "test-secret-p2")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("available"));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("test-secret-p2"));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("test-secret-p2"));
    let doc = catalog.read();
    assert_eq!(
        doc["connection"]["headers"]["Authorization"],
        "Bearer {env:P2_TOKEN}"
    );
    assert_eq!(doc["tools"]["getPet"]["enabled"], true);
    assert!(
        !fs::read_to_string(&catalog.0)
            .unwrap()
            .contains("test-secret-p2")
    );
    assert!(
        catalog
            .command("validate")
            .env("P2_TOKEN", "test-secret-p2")
            .output()
            .unwrap()
            .status
            .success()
    );
    let invalid = catalog
        .command("validate")
        .env("P2_TOKEN", "bad token")
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(!String::from_utf8_lossy(&invalid.stderr).contains("bad token"));
    let absent = catalog
        .command("configure")
        .args(["--token-env", "P2_ABSENT"])
        .env_remove("P2_ABSENT")
        .output()
        .unwrap();
    assert!(absent.status.success());
    assert!(String::from_utf8_lossy(&absent.stdout).contains("unavailable"));
    let before = fs::read(&catalog.0).unwrap();
    assert!(
        !catalog
            .command("configure")
            .args(["--token-env", "BAD-NAME"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(before, fs::read(&catalog.0).unwrap());
    assert!(
        !catalog
            .command("validate")
            .env_remove("P2_ABSENT")
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn incompatible_auth_requires_explicit_replacement() {
    let catalog = Catalog::import("examples/pets.yaml");
    catalog.run("configure", &["--allow", "getPet"]);
    for auth in [
        json!({"url":"https://pets.example", "keychain":"svc", "account":"acct"}),
        json!({"url":"https://pets.example", "oauth":true}),
        json!({"url":"https://pets.example", "headers":{"X-Api-Key":"old"}}),
    ] {
        let mut doc = catalog.read();
        doc["connection"] = auth;
        fs::write(&catalog.0, serde_yaml_ng::to_string(&doc).unwrap()).unwrap();
        let before = fs::read(&catalog.0).unwrap();
        let failed = catalog
            .command("configure")
            .args(["--token-env", "P2_TOKEN"])
            .output()
            .unwrap();
        assert!(!failed.status.success());
        assert_eq!(before, fs::read(&catalog.0).unwrap());
        assert!(
            catalog
                .command("configure")
                .args(["--token-env", "P2_TOKEN", "--replace-auth"])
                .output()
                .unwrap()
                .status
                .success()
        );
        let doc = catalog.read();
        assert_eq!(
            doc["connection"]["headers"]["Authorization"],
            "Bearer {env:P2_TOKEN}"
        );
        assert!(doc["connection"].get("keychain").is_none());
        assert!(doc["connection"].get("account").is_none());
        assert_eq!(doc["connection"]["oauth"], false);
        assert_eq!(doc["tools"]["getPet"]["enabled"], true);
    }
}

#[test]
fn token_import_and_validation_do_not_contact_server() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let catalog = Catalog::import("examples/pets.yaml");
    fs::remove_file(&catalog.0).unwrap();
    let output = catalog
        .import_command("examples/pets.yaml")
        .args([
            "--base-url",
            &format!("https://{}", listener.local_addr().unwrap()),
            "--allow",
            "getPet",
            "--token-env",
            "P2_TOKEN",
        ])
        .env("P2_TOKEN", "test-secret-p2")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(!String::from_utf8_lossy(&output.stdout).contains("test-secret-p2"));
    assert!(
        !fs::read_to_string(&catalog.0)
            .unwrap()
            .contains("test-secret-p2")
    );
    assert!(
        catalog
            .command("validate")
            .env("P2_TOKEN", "test-secret-p2")
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn token_import_requires_https_override_for_multiple_origins() {
    let catalog = Catalog::import("examples/pets.yaml");
    let spec = catalog.0.parent().unwrap().join("multiple.yaml");
    fs::write(
        &spec,
        r#"openapi: 3.0.2
info: {title: Multiple, version: "1"}
paths:
  /one:
    get:
      operationId: one
      servers: [{url: 'https://one.example'}]
      responses: {'200': {description: OK}}
  /two:
    get:
      operationId: two
      servers: [{url: 'https://two.example'}]
      responses: {'200': {description: OK}}
"#,
    )
    .unwrap();
    let spec = spec.to_str().unwrap();
    fs::remove_file(&catalog.0).unwrap();
    let failure = catalog
        .import_command(spec)
        .args(["--allow", "one", "--token-env", "P2_TOKEN"])
        .output()
        .unwrap();
    assert!(!failure.status.success());
    assert!(String::from_utf8_lossy(&failure.stderr).contains("--base-url"));
    assert!(!catalog.0.exists());
    let success = catalog
        .import_command(spec)
        .args([
            "--allow",
            "one",
            "--allow",
            "two",
            "--token-env",
            "P2_TOKEN",
            "--base-url",
            "https://shared.example/v1",
        ])
        .env("P2_TOKEN", "test-secret")
        .output()
        .unwrap();
    assert!(success.status.success(), "{success:?}");
    assert_eq!(
        catalog.read()["connection"]["url"],
        "https://shared.example/v1"
    );
    let validation = catalog
        .command("validate")
        .env("P2_TOKEN", "test-secret")
        .output()
        .unwrap();
    assert!(validation.status.success(), "{validation:?}");
    assert!(String::from_utf8_lossy(&validation.stdout).contains("2 tools"));
}

#[test]
fn token_configuration_rejects_missing_or_unsafe_base_without_writing() {
    let catalog = Catalog::import("examples/pets.yaml");
    catalog.run("configure", &["--allow", "getPet"]);
    for url in [
        Value::Null,
        json!("http://pets.example"),
        json!("not-a-url"),
        json!("https://user:pass@pets.example"),
        json!("https://pets.example/?key=value"),
        json!("https://pets.example/#fragment"),
        json!("https://pets.example/{version}"),
    ] {
        let mut doc = catalog.read();
        doc["connection"]["url"] = url;
        fs::write(&catalog.0, serde_yaml_ng::to_string(&doc).unwrap()).unwrap();
        let before = fs::read(&catalog.0).unwrap();
        let output = catalog
            .command("configure")
            .args(["--token-env", "P2_TOKEN"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("connection.url"));
        assert_eq!(before, fs::read(&catalog.0).unwrap());
    }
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
