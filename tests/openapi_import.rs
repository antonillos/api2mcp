use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Command, Output, Stdio},
};

fn import(file: &Path, catalog: &Path) -> Output {
    import_with_options(file, catalog, &[])
}

fn import_with_options(file: &Path, catalog: &Path, options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .arg("import")
        .arg(file)
        .args([
            "--name",
            "widgets",
            "--allow",
            "listWidgets",
            "--allow",
            "createWidget",
            "--output",
        ])
        .arg(catalog)
        .args(options)
        .output()
        .unwrap()
}

#[test]
fn openapi_equivalent_fixtures_import_and_validate() {
    let dir = tempfile::tempdir().unwrap();
    let mut catalogs = Vec::new();
    for extension in ["json", "yaml"] {
        let file =
            Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/openapi-3.0.2.{extension}"));
        let catalog = dir.path().join(format!("catalog-{extension}.json"));
        let output = import(&file, &catalog);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
            .args(["validate", "--config"])
            .arg(&catalog)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let mut document: serde_json::Value =
            serde_json::from_slice(&fs::read(catalog).unwrap()).unwrap();
        document.as_object_mut().unwrap().remove("spec");
        assert_eq!(document["tools"]["listWidgets"]["method"], "GET");
        assert_eq!(document["tools"]["createWidget"]["method"], "POST");
        assert_eq!(document["tools"].as_object().unwrap().len(), 2);
        assert!(document["connection"].get("headers").is_none());
        catalogs.push(document);
    }
    assert_eq!(catalogs[0], catalogs[1]);
}

#[test]
fn openapi_existing_selection_ignores_unselectable_operation_ids() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("widgets.json");
    let catalog = dir.path().join("catalog.json");
    let mut document: serde_json::Value =
        serde_json::from_str(include_str!("openapi-3.0.2.json")).unwrap();
    fs::write(&file, document.to_string()).unwrap();
    assert!(import(&file, &catalog).status.success());

    document["paths"]["/other"] = serde_json::json!({"get": {"operationId": []}});
    fs::write(&file, document.to_string()).unwrap();
    let discovery = import(&file, &dir.path().join("strict.json"));
    assert!(!discovery.status.success());
    assert!(String::from_utf8_lossy(&discovery.stderr).contains("Invalid OpenAPI operationId"));
    let validation = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .args(["validate", "--config"])
        .arg(&catalog)
        .output()
        .unwrap();
    assert!(validation.status.success(), "{validation:?}");
    assert_openapi_serves_selection(&catalog, false);

    document["paths"]["/other"]["get"]["operationId"] = serde_json::json!("listWidgets");
    fs::write(&file, document.to_string()).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .args(["validate", "--config"])
        .arg(&catalog)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Unknown or ambiguous operation"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn catalog_doctor_is_opt_in_and_returns_a_compact_health_result() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("openapi.json");
    let catalog = dir.path().join("catalog.json");
    fs::write(&file, include_str!("openapi-3.0.2.json")).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/api", listener.local_addr().unwrap());
    let invalid = import_with_options(
        &file,
        &catalog,
        &["--base-url", &url, "--doctor-path", "/../escape"],
    );
    assert!(!invalid.status.success());
    assert!(!catalog.exists());
    let imported = import_with_options(
        &file,
        &catalog,
        &["--base-url", &url, "--doctor-path", "/status"],
    );
    assert!(imported.status.success(), "{imported:?}");
    let unconfigured = dir.path().join("unconfigured.json");
    let plain = import_with_options(&file, &unconfigured, &["--base-url", &url]);
    assert!(plain.status.success(), "{plain:?}");
    let app = axum::Router::new().route(
        "/api/status",
        axum::routing::get(|| async { "private-body" }),
    );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    assert_openapi_serves_selection(&catalog, true);
    let original = fs::read(&unconfigured).unwrap();
    assert_doctor_activation(&unconfigured, false);
    fs::write(&unconfigured, original).unwrap();
    assert_doctor_activation(&unconfigured, true);
}

fn assert_openapi_serves_selection(catalog: &Path, doctor: bool) {
    use serde_json::{Value, json};

    let mut child = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .args(["serve", "--config"])
        .arg(catalog)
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
    assert!(tools.iter().any(|tool| tool["name"] == "listWidgets"));
    if doctor {
        assert!(tools.iter().any(|tool| tool["name"] == "doctor"));
    }
    if doctor {
        let reply = send(
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"doctor","arguments":{}}}),
        );
        let result = &reply["result"]["structuredContent"];
        assert_eq!(result["status"], 200, "{reply}");
        assert_eq!(result["environment"], "widgets");
        assert_eq!(result["result"], "ok");
        assert!(!reply.to_string().contains("private-body"));
    }
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

fn assert_doctor_activation(catalog: &Path, structured: bool) {
    use serde_json::{Value, json};

    let mut child = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .args(["serve", "--config"])
        .arg(catalog)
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
            "protocolVersion":"2025-06-18","capabilities":{"elicitation":{}},
            "clientInfo":{"name":"test","version":"1"}
        }}),
    );
    send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    let probe = |id| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"doctor","arguments":{}}});
    let config = |id| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"configure_doctor","arguments":{"path":"/status"}}});
    let original = fs::read(catalog).unwrap();
    let result = send(probe(2));
    assert_eq!(
        result["result"]["structuredContent"]["result"],
        "not_configured"
    );
    let prompt = send(config(3));
    assert_eq!(prompt["method"], "elicitation/create", "{prompt}");
    let reply = send(json!({"jsonrpc":"2.0","id":prompt["id"],"result":{"action":"decline"}}));
    assert_eq!(reply["result"]["isError"], true, "{reply}");
    assert_eq!(fs::read(catalog).unwrap(), original);
    let reply = if structured {
        let start = |id| {
            let mut request = config(id);
            request["params"]["arguments"]["structured"] = json!(true);
            request
        };
        let confirmation =
            |reply: Value| reply["result"]["structuredContent"]["confirmation"].clone();
        let resolve = |id, pending: &Value, confirm| {
            json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
            "params":{"name":pending["tool"],"arguments":{"token":pending["token"],"confirm":confirm}}})
        };
        let pending = confirmation(send(start(10)));
        assert_eq!(pending["allowAlways"], false);
        assert_eq!(fs::read(catalog).unwrap(), original);
        let rejection = send(resolve(11, &pending, false));
        assert_eq!(rejection["result"]["isError"], true, "{rejection}");
        let replay = send(resolve(12, &pending, true));
        assert_eq!(replay["result"]["isError"], true, "{replay}");
        assert_eq!(fs::read(catalog).unwrap(), original);
        let pending = confirmation(send(start(13)));
        send(resolve(14, &pending, true))
    } else {
        let prompt = send(config(4));
        assert_eq!(prompt["method"], "elicitation/create", "{prompt}");
        send(
            json!({"jsonrpc":"2.0","id":prompt["id"],"result":{"action":"accept","content":{"confirm":true}}}),
        )
    };
    assert_eq!(
        reply["result"]["structuredContent"]["result"], "configured",
        "{reply}"
    );
    let written: Value = serde_json::from_slice(&fs::read(catalog).unwrap()).unwrap();
    assert_eq!(written["connection"]["doctor_path"], "/status");
    let result = send(probe(5));
    assert_eq!(
        result["result"]["structuredContent"]["status"], 200,
        "{result}"
    );
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[test]
fn openapi_local_path_item_reference_imports_both_operations() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("path-item.json");
    let catalog = dir.path().join("catalog.json");
    let mut document: serde_json::Value =
        serde_json::from_str(include_str!("openapi-3.0.2.json")).unwrap();
    document["x-widgets"] = document["paths"]["/widgets"].take();
    document["paths"]["/widgets"] = serde_json::json!({"$ref": "#/x-widgets"});
    fs::write(&file, document.to_string()).unwrap();
    let output = import(&file, &catalog);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn openapi_int64_warns_for_each_omitted_bound_and_keeps_source() {
    let dir = tempfile::tempdir().unwrap();
    let mut document: serde_json::Value =
        serde_json::from_str(include_str!("openapi-3.0.2.json")).unwrap();
    document["components"]["schemas"]["Count"] = serde_json::json!({
        "type":"object","properties":{
            "count":{"type":"integer","format":"int64","minimum":"LOWER","maximum":"UPPER"}
        }
    });
    let template = serde_json::to_string_pretty(&document).unwrap();
    let minimum = "-9223372036854776000";
    let maximum = "18446744073709551616";
    let fixture = template
        .replace("\"LOWER\"", minimum)
        .replace("\"UPPER\"", maximum);

    for extension in ["yaml", "json"] {
        let file = dir.path().join(format!("widgets.{extension}"));
        let catalog = dir.path().join(format!("catalog-{extension}.json"));
        fs::write(&file, &fixture).unwrap();
        let output = import(&file, &catalog);
        assert!(output.status.success(), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        for bound in ["minimum", "maximum"] {
            let prefix = format!("Warning: Omitted OpenAPI int64 {bound}");
            assert_eq!(stderr.matches(&prefix).count(), 1, "{stderr}");
        }
        assert!(
            !stderr.contains(minimum) && !stderr.contains(maximum),
            "{stderr}"
        );
        if extension == "yaml" {
            assert_eq!(stderr.matches(" at line ").count(), 2, "{stderr}");
            assert_eq!(stderr.matches(", column ").count(), 2, "{stderr}");
        }
        assert!(catalog.is_file());
        assert_eq!(fs::read_to_string(file).unwrap(), fixture);
        let validation = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
            .args(["validate", "--config"])
            .arg(catalog)
            .output()
            .unwrap();
        assert!(validation.status.success(), "{validation:?}");
    }
}

#[test]
fn openapi_still_rejects_wide_yaml_in_non_schema_payloads() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("widgets.yaml");
    let catalog = dir.path().join("catalog.json");
    let mut document: serde_json::Value =
        serde_json::from_str(include_str!("openapi-3.0.2.json")).unwrap();
    document["x-sample"] = serde_json::json!({
        "type":"integer","format":"int64","minimum":"LOWER"
    });
    document["components"]["schemas"]["Count"] = serde_json::json!({
        "type":"integer","format":"int64","minimum":"LOWER"
    });
    let minimum = "-9223372036854776000";
    let fixture = document.to_string().replace("\"LOWER\"", minimum);
    fs::write(&file, &fixture).unwrap();
    let output = import(&file, &catalog);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("YAML integer is outside the supported numeric range at line"));
    assert!(!stderr.contains(minimum));
    assert!(!stderr.contains("Omitted"));
    assert!(!catalog.exists());
}

#[test]
fn openapi_int64_follows_nested_schema_references() {
    let dir = tempfile::tempdir().unwrap();
    let mut document: serde_json::Value =
        serde_json::from_str(include_str!("openapi-3.0.2.json")).unwrap();
    document["openapi"] = serde_json::json!("3.1.0");
    document["paths"]["/widgets"]["get"]["responses"]["200"]["content"]["application/json"]["schema"] =
        serde_json::json!({"items":{"$ref":"#/x-count"}});
    document["x-count"] = serde_json::json!({
        "type":["integer","null"],"format":"int64","maximum":9_223_372_036_854_776_000u64
    });
    let file = dir.path().join("widgets.json");
    let catalog = dir.path().join("catalog.json");
    fs::write(&file, document.to_string()).unwrap();
    let output = import(&file, &catalog);
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("Omitted OpenAPI int64 maximum"));
    assert!(catalog.is_file());
}

#[test]
fn openapi_int64_accepts_exact_endpoints_and_fractional_bounds_and_ignores_payloads() {
    let dir = tempfile::tempdir().unwrap();
    let mut document: serde_json::Value =
        serde_json::from_str(include_str!("openapi-3.0.2.json")).unwrap();
    let payload = serde_json::json!({"type":"integer","format":"int64","maximum":9_223_372_036_854_776_000u64});
    document["x-sample"] = payload.clone();
    document["components"]["schemas"]["Count"] = serde_json::json!({
        "type":"integer","format":"int64","minimum":i64::MIN,"maximum":i64::MAX,
        "example":payload.clone(),"default":payload.clone(),"x-schema":payload.clone()
    });
    document["components"]["schemas"]["Even"] = serde_json::json!({
        "type":"integer","format":"int64","minimum":1.5
    });
    document["paths"]["x-sample"] = serde_json::json!({
        "get":{"responses":{"200":{"content":{"application/json":{"schema":payload}}}}}
    });

    for extension in ["yaml", "json"] {
        let file = dir.path().join(format!("widgets.{extension}"));
        let catalog = dir.path().join(format!("catalog-{extension}.json"));
        fs::write(&file, document.to_string()).unwrap();
        let output = import(&file, &catalog);
        assert!(output.status.success(), "{output:?}");
        assert!(catalog.is_file());
    }
}

#[test]
fn openapi_diagnostics_are_distinct_and_redacted() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = dir.path().join("catalog.json");
    for (extension, source, expected, positioned) in [
        ("json", r#"{"SECRET_VALUE": }"#, "Invalid JSON syntax", true),
        (
            "yaml",
            "secret: [SECRET_VALUE, }
",
            "Invalid YAML syntax",
            true,
        ),
        (
            "yaml",
            "? [SECRET_VALUE, second]
: value
",
            "YAML definition conversion failed",
            true,
        ),
        (
            "yaml",
            "openapi: []
",
            "Invalid OpenAPI openapi field",
            false,
        ),
        (
            "yaml",
            "openapi: 2.0.0
",
            "Unsupported OpenAPI version",
            false,
        ),
        (
            "yaml",
            "openapi: 3.0.2
paths: []
",
            "Invalid OpenAPI paths",
            false,
        ),
        (
            "yaml",
            "openapi: 3.0.2
paths: {/a: {get: {operationId: []}}}
",
            "Invalid OpenAPI operationId",
            false,
        ),
    ] {
        let file = dir.path().join(format!("bad.{extension}"));
        fs::write(&file, source).unwrap();
        let mut outputs = vec![import(&file, &catalog)];
        if positioned {
            outputs.push(
                Command::new(env!("CARGO_BIN_EXE_api2mcp"))
                    .arg("serve")
                    .arg(&file)
                    .args(["--allow", "listWidgets"])
                    .output()
                    .unwrap(),
            );
        }
        for output in outputs {
            assert!(!output.status.success());
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert_eq!(stderr.matches(expected).count(), 1, "{stderr}");
            assert_eq!(stderr.lines().count(), 1, "{stderr}");
            assert_eq!(
                stderr.contains(" at line ") && stderr.contains(", column "),
                positioned,
                "{stderr}"
            );
            assert!(!stderr.contains("SECRET_VALUE"), "{stderr}");
        }
        assert!(!catalog.exists());
    }
}

#[test]
fn openapi_skipped_operation_reports_only_a_safe_locator() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("skipped.json");
    let catalog = dir.path().join("catalog.json");
    let mut document: serde_json::Value =
        serde_json::from_str(include_str!("openapi-3.0.2.json")).unwrap();
    document["paths"]["/SECRET_PATH"] =
        serde_json::json!({"head": {"operationId": "SECRET_VALUE"}});
    fs::write(&file, document.to_string()).unwrap();
    let output = import(&file, &catalog);
    assert_eq!(output.status.code(), Some(3));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("Skipped operation at path #1 (head): Unsupported method"),
        "{stderr}"
    );
    assert!(!stderr.contains("SECRET_VALUE"), "{stderr}");
    assert!(!stderr.contains("SECRET_PATH"), "{stderr}");
    assert!(catalog.is_file());
}

#[test]
fn openapi_invalid_references_fail_without_echoing_values() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bad.json");
    let catalog = dir.path().join("catalog.json");
    for (reference, expected) in [
        ("", "expected a string"),
        ("#/paths/~1widgets", "Cyclic OpenAPI $ref"),
        ("#/SECRET_VALUE", "Unresolved OpenAPI $ref"),
        ("#/SECRET_VALUE~2", "expected a local JSON Pointer"),
        ("#SECRET_VALUE", "expected a local JSON Pointer"),
        ("#/%ZZSECRET_VALUE", "fragment encoding"),
        ("#/openapi", "expected an object"),
        ("https://example.test/SECRET_VALUE", "External OpenAPI $ref"),
        ("SECRET_VALUE.yaml#/paths", "External OpenAPI $ref"),
    ] {
        let reference = if reference.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::json!(reference)
        };
        let document =
            serde_json::json!({"openapi":"3.0.2", "paths":{"/widgets":{"$ref":reference}}});
        fs::write(&file, document.to_string()).unwrap();
        let output = import(&file, &catalog);
        assert!(!output.status.success());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(expected), "{stderr}");
        assert!(!stderr.contains("SECRET_VALUE"));
        assert!(!catalog.exists());
    }
}
