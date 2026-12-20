use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

fn collection(path: &Path, base: &str, items: Value) {
    std::fs::write(
        path,
        json!({
            "info": {
                "name": "Topics API",
                "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
            },
            "variable": [{"key":"baseUrl","value":base}],
            "item": items
        })
        .to_string(),
    )
    .unwrap();
}

fn api2mcp() -> Command {
    Command::new(env!("CARGO_BIN_EXE_api2mcp"))
}

fn read_message(reader: &mut dyn BufRead) -> Value {
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

fn serve(definition: &Path, allow: &[&str], test: impl FnOnce(&mut dyn Write, &mut dyn BufRead)) {
    let mut command = api2mcp();
    command.args(["serve"]).arg(definition);
    for name in allow {
        command.args(["--allow", name]);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let initialize = json!({
        "jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-11-25","capabilities":{"elicitation":{"form":{}}},
            "clientInfo":{"name":"postman test","version":"1"}
        }
    });
    let ready = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
    writeln!(input, "{initialize}").unwrap();
    let initialized = read_message(&mut output);
    assert!(initialized["result"].is_object(), "{initialized}");
    writeln!(input, "{ready}").unwrap();
    test(&mut input, &mut output);
    drop(input);
    assert!(child.wait().unwrap().success());
}

fn tools(input: &mut dyn Write, output: &mut dyn BufRead) -> BTreeMap<String, Value> {
    let list = json!({"jsonrpc":"2.0","id":2,"method":"tools/list"});
    writeln!(input, "{list}").unwrap();
    read_message(output)["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| {
            (
                tool["name"].as_str().unwrap().to_owned(),
                tool["inputSchema"].clone(),
            )
        })
        .collect()
}

fn call(input: &mut dyn Write, id: u64, name: &str, arguments: Value) {
    let message = json!({
        "jsonrpc":"2.0","id":id,"method":"tools/call",
        "params":{"name":name,"arguments":arguments}
    });
    writeln!(input, "{message}").unwrap();
}

fn assert_ok(output: &mut dyn BufRead, id: u64) {
    let reply = read_message(output);
    assert_eq!(reply["id"], id, "{reply}");
    let result = &reply["result"];
    assert_eq!(result["isError"], false, "{reply}");
    assert_eq!(result["_meta"]["status"], 200, "{reply}");
    assert_eq!(result["content"][0]["text"], "ok", "{reply}");
    assert!(result["_meta"]["elapsed_ms"].as_u64().is_some(), "{reply}");
}

fn capture_request(
    listener: &TcpListener,
    expected_line: &str,
) -> (BTreeMap<String, String>, Vec<u8>) {
    let (mut socket, _) = listener.accept().unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(&socket);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(line.trim_end(), expected_line);
    let mut headers = BTreeMap::new();
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    let length = headers
        .get("content-length")
        .map_or(0, |length| length.parse().unwrap());
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    socket
        .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 2\r\n\r\nok")
        .unwrap();
    (headers, body)
}

#[test]
fn postman_query_defaults_and_overrides_reach_the_api() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let temp = tempfile::tempdir().unwrap();
    let definition = temp.path().join("topics.postman_collection.json");
    collection(
        &definition,
        &format!("http://{}", listener.local_addr().unwrap()),
        json!([{"name":"List Topics","request":{
            "method":"GET",
            "header":[
                {"key":"Accept","value":"application/json"},
                {"key":"Accept-Language","value":"es-ES"},
                {"key":"X-ITX-User-Action","value":"test-action"}
            ],
            "url":{
                "host":["{{baseUrl}}"],
                "path":["topics",":id"],
                "variable":[{"key":"id","value":"sample-id"}],
                "query":[{"key":"mode","value":"all"},{"key":"expand","value":"first"},{"key":"expand","value":"second"}]
            }
        }}]),
    );
    let worker = std::thread::spawn(move || {
        for target in [
            "GET /topics/a%2Fb?mode=all&expand=first&expand=second HTTP/1.1",
            "GET /topics/a%2Fb?expand=third&expand=fourth&mode=new+items HTTP/1.1",
        ] {
            let (headers, body) = capture_request(&listener, target);
            assert_eq!(headers["accept"], "application/json");
            assert_eq!(headers["accept-language"], "es-ES");
            assert_eq!(headers["x-itx-user-action"], "test-action");
            assert!(body.is_empty());
        }
    });
    serve(&definition, &["List-Topics"], |input, output| {
        let schema = tools(input, output).remove("List-Topics").unwrap();
        assert_eq!(schema["required"], json!(["id"]));
        assert_eq!(schema["properties"]["id"]["type"], "string");
        assert_eq!(schema["properties"]["mode"]["type"], "string");
        assert_eq!(schema["properties"]["mode"]["default"], "all");
        assert_eq!(schema["properties"]["expand"]["type"], "array");
        assert_eq!(
            schema["properties"]["expand"]["default"],
            json!(["first", "second"])
        );
        assert_eq!(schema["additionalProperties"], false);
        call(input, 3, "List-Topics", json!({"id":"a/b"}));
        assert_ok(output, 3);
        call(
            input,
            4,
            "List-Topics",
            json!({"id":"a/b","mode":"new items","expand":["third","fourth"]}),
        );
        assert_ok(output, 4);
    });
    worker.join().unwrap();
}

#[test]
fn postman_folder_names_distinguish_tools_and_json_body_is_required() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let temp = tempfile::tempdir().unwrap();
    let definition = temp.path().join("topics.postman_collection.json");
    collection(
        &definition,
        &format!("http://{}", listener.local_addr().unwrap()),
        json!([
            {"name":"A","item":[{"name":"topics","request":{
                "method":"GET","url":"{{baseUrl}}/topics"
            }}]},
            {"name":"B","item":[{"name":"topics","request":{
                "method":"POST","url":"{{baseUrl}}/topics",
                "header":[{"key":"Content-Type","value":"application/json; charset=utf-8"}],
                "body":{
                    "mode":"raw","raw":"{\"title\":\"Example\"}",
                    "options":{"raw":{"language":"json"}}
                }
            }}]}
        ]),
    );
    let worker = std::thread::spawn(move || {
        let (headers, body) = capture_request(&listener, "POST /topics HTTP/1.1");
        assert_eq!(headers["content-type"], "application/json; charset=utf-8");
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"title":"From MCP"})
        );
    });
    serve(&definition, &["A.topics", "B.topics"], |input, output| {
        let schemas = tools(input, output);
        assert_eq!(
            schemas.keys().map(String::as_str).collect::<Vec<_>>(),
            ["A.topics", "B.topics", "confirm_request"]
        );
        assert_eq!(schemas["B.topics"]["required"], json!(["body"]));
        assert!(schemas["B.topics"]["properties"]["body"].is_object());
        call(input, 3, "B.topics", json!({}));
        let missing = read_message(output);
        assert_eq!(
            missing["result"]["structuredContent"]["error"], "Missing required argument",
            "{missing}"
        );
        call(input, 4, "B.topics", json!({"body":{"title":"From MCP"}}));
        let prompt = read_message(output);
        assert_eq!(prompt["id"], 4, "{prompt}");
        let pending = &prompt["result"]["structuredContent"]["confirmation"];
        call(
            input,
            5,
            pending["tool"].as_str().unwrap(),
            json!({
                "token": pending["token"], "confirm": true
            }),
        );
        assert_ok(output, 5);
    });
    worker.join().unwrap();
}

#[test]
fn postman_import_selects_by_get_path_and_preserves_base_prefix() {
    let temp = tempfile::tempdir().unwrap();
    let definition = temp.path().join("topics.postman_collection.json");
    let catalog = temp.path().join("topics.yaml");
    collection(
        &definition,
        "https://example.test/v1",
        json!([
            {"name":"List Topics","request":{
                "method":"GET","url":{"host":["{{baseUrl}}"],"path":["topics"]}
            }},
            {"name":"Archive","item":[
                {"name":"Browse Topics","request":{
                    "method":"GET","url":"{{baseUrl}}/topics/archived"
                }},
                {"name":"Browse Topics","request":{
                    "method":"GET","url":"{{baseUrl}}/topics/featured"
                }}
            ]}
        ]),
    );
    let imported = api2mcp()
        .arg("import")
        .arg(&definition)
        .args(["--name", "topics", "--allow", "topics", "--output"])
        .arg(&catalog)
        .output()
        .unwrap();
    assert!(imported.status.success(), "{imported:?}");
    let saved = std::fs::read_to_string(&catalog).unwrap();
    let config: Value = serde_yaml_ng::from_str(&saved).unwrap();
    assert_eq!(config["connection"]["url"], "https://example.test/v1");
    let tools = config["tools"].as_object().unwrap();
    assert_eq!(tools.len(), 3);
    assert_eq!(tools["List-Topics"]["enabled"], true);
    let paths: BTreeMap<_, _> = tools
        .values()
        .map(|rule| {
            (
                rule["path"].as_str().unwrap(),
                rule["enabled"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        paths,
        BTreeMap::from([
            ("/topics", true),
            ("/topics/archived", false),
            ("/topics/featured", false)
        ])
    );
    let validated = api2mcp()
        .args(["validate", "--config"])
        .arg(&catalog)
        .output()
        .unwrap();
    assert!(validated.status.success(), "{validated:?}");
}

#[test]
fn postman_duplicate_name_with_invalid_route_is_skipped() {
    let temp = tempfile::tempdir().unwrap();
    let definition = temp.path().join("collection.json");
    let catalog = temp.path().join("catalog.yaml");
    collection(
        &definition,
        "https://example.test",
        json!([
            {"name":"List","request":{"method":"GET","url":"{{baseUrl}}/topics"}},
            {"name":"List","request":{"method":"GET","url":"invalid"}}
        ]),
    );
    let output = api2mcp()
        .arg("import")
        .arg(&definition)
        .args(["--name", "topics", "--output"])
        .arg(&catalog)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("Imported 1 of 2, 1 skipped"));
    assert!(catalog.exists());
}

#[test]
fn postman_update_preserves_catalog_when_duplicate_route_becomes_invalid() {
    let temp = tempfile::tempdir().unwrap();
    let definition = temp.path().join("collection.json");
    let catalog = temp.path().join("catalog.yaml");
    let valid = json!([
        {"name":"List","request":{"method":"GET","url":"{{baseUrl}}/topics"}},
        {"name":"List","request":{"method":"GET","url":"{{baseUrl}}/other"}}
    ]);
    collection(&definition, "https://example.test", valid);
    let imported = api2mcp()
        .arg("import")
        .arg(&definition)
        .args(["--name", "topics", "--allow", "get-topics", "--output"])
        .arg(&catalog)
        .output()
        .unwrap();
    assert!(imported.status.success(), "{imported:?}");
    let before = std::fs::read(&catalog).unwrap();
    collection(
        &definition,
        "https://example.test",
        json!([
            {"name":"List","request":{"method":"GET","url":"invalid"}},
            {"name":"List","request":{"method":"GET","url":"{{baseUrl}}/other"}}
        ]),
    );
    let updated = api2mcp()
        .args(["update", "--config"])
        .arg(&catalog)
        .output()
        .unwrap();
    assert!(!updated.status.success(), "{updated:?}");
    assert_eq!(std::fs::read(&catalog).unwrap(), before);
}

#[test]
fn postman_partial_import_reports_skipped_requests_even_with_allow() {
    let temp = tempfile::tempdir().unwrap();
    let definition = temp.path().join("topics.postman_collection.json");
    collection(
        &definition,
        "https://example.test",
        json!([
            {"name":"List Topics","request":{"method":"GET","url":"{{baseUrl}}/topics"}},
            {"name":"privateTopics","request":{
                "method":"GET","url":"{{baseUrl}}/private-topics",
                "header":[{"key":"Authorization","value":"Bearer test-only-secret"}]
            }}
        ]),
    );
    for (filename, allow, enabled) in [
        ("unselected.yaml", vec![], false),
        ("selected.yaml", vec!["--allow", "List-Topics"], true),
    ] {
        let catalog = temp.path().join(filename);
        let output = api2mcp()
            .args(["import"])
            .arg(&definition)
            .args(["--name", "topics", "--output"])
            .arg(&catalog)
            .args(allow)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(3), "{output:?}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stdout.contains("Imported 1 of 2, 1 skipped"), "{stdout}");
        assert!(stderr.contains("privateTopics"), "{stderr}");
        assert!(!stdout.contains("test-only-secret"));
        assert!(!stderr.contains("test-only-secret"));
        let saved = std::fs::read_to_string(catalog).unwrap();
        assert!(!saved.contains("test-only-secret"));
        let config: Value = serde_yaml_ng::from_str(&saved).unwrap();
        assert_eq!(config["tools"]["List-Topics"]["enabled"], enabled);
        assert!(config["tools"]["privateTopics"].is_null());
    }
}

#[test]
fn postman_shortens_new_ids_and_keeps_legacy_catalog_ids() {
    let temp = tempfile::tempdir().unwrap();
    let definition = temp.path().join("collection.json");
    let catalog = temp.path().join("catalog.yaml");
    let long = "List-all-of-the-distinct-topic-identifiers-and-their-display-names";
    collection(
        &definition,
        "https://example.test",
        json!([
            {"name":long,"request":{"method":"GET","url":"{{baseUrl}}/topics"}},
            {"name":"List names.","request":{"method":"GET","url":"{{baseUrl}}/names"}},
            {"name":"List names","request":{"method":"GET","url":"{{baseUrl}}/other"}},
            {"name":"List codes.","request":{"method":"GET","url":"{{baseUrl}}/codes"}},
            {"name":"...","request":{"method":"GET","url":"{{baseUrl}}/fallback"}}
        ]),
    );
    let imported = api2mcp()
        .arg("import")
        .arg(&definition)
        .args(["--name", "topics", "--allow", "List-codes", "--output"])
        .arg(&catalog)
        .output()
        .unwrap();
    assert!(imported.status.success(), "{imported:?}");
    assert!(
        String::from_utf8_lossy(&imported.stdout)
            .contains("Discovered 5 operations from 5 Postman requests")
    );
    let saved = std::fs::read_to_string(&catalog).unwrap();
    let config: Value = serde_yaml_ng::from_str(&saved).unwrap();
    let tools = config["tools"].as_object().unwrap();
    assert_eq!(tools.len(), 5);
    assert!(tools.keys().all(|id| id.len() <= 48 && !id.ends_with('.')));
    assert!(tools.keys().any(|id| id.starts_with("operation-")));
    assert!(tools.contains_key("List-names"));
    let collision_id = tools
        .keys()
        .find(|id| id.starts_with("List-names-"))
        .unwrap();
    assert!(!tools.contains_key(long));
    assert!(
        tools
            .iter()
            .any(|(id, rule)| id.len() == 48 && rule["path"] == "/topics")
    );
    let legacy = saved.replace("List-codes:", "List-codes.:");
    std::fs::write(&catalog, &legacy).unwrap();
    let validated = api2mcp()
        .args(["validate", "--config"])
        .arg(&catalog)
        .output()
        .unwrap();
    assert!(validated.status.success(), "{validated:?}");
    let updated = api2mcp()
        .args(["update", "--config"])
        .arg(&catalog)
        .output()
        .unwrap();
    assert!(updated.status.success(), "{updated:?}");
    assert_eq!(std::fs::read_to_string(&catalog).unwrap(), legacy);

    collection(
        &definition,
        "https://example.test",
        json!([
            {"name":long,"request":{"method":"GET","url":"{{baseUrl}}/topics"}},
            {"name":"List names.","request":{"method":"GET","url":"{{baseUrl}}/names"}},
            {"name":"List codes.","request":{"method":"GET","url":"{{baseUrl}}/codes"}},
            {"name":"...","request":{"method":"GET","url":"{{baseUrl}}/fallback"}}
        ]),
    );
    let updated = api2mcp()
        .args(["update", "--config"])
        .arg(&catalog)
        .output()
        .unwrap();
    assert!(updated.status.success(), "{updated:?}");
    let saved = std::fs::read_to_string(&catalog).unwrap();
    let config: Value = serde_yaml_ng::from_str(&saved).unwrap();
    assert_eq!(config["tools"][collision_id]["path"], "/names");
    assert!(config["tools"]["List-names"].is_null());
}
