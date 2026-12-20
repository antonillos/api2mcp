use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};

#[test]
fn missing_config_stderr_does_not_expose_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secret-path-value.yaml");
    let output = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .args(["serve", "--config"])
        .arg(path)
        .env("TEST_SECRET", "secret-token-value")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("file not found"));
    assert!(!stderr.contains("secret-path-value"));
    assert!(!stderr.contains("secret-token-value"));
}

fn session(file: &str, tool: &str, base: &str, args: Value) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .args([file, "--allow", tool, "--base-url", base])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut replies = Vec::new();
    for message in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"unlisted"}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":tool,"arguments":args}}),
    ] {
        writeln!(stdin, "{message}").unwrap();
        if message.get("id").is_some() {
            let mut line = String::new();
            stdout.read_line(&mut line).unwrap();
            replies.push(serde_json::from_str::<Value>(&line).unwrap());
        }
    }
    drop(stdin);
    assert!(child.wait().unwrap().success());
    assert_eq!(replies.len(), 4);
    assert_eq!(replies[1]["result"]["tools"].as_array().unwrap().len(), 1);
    assert_eq!(replies[1]["result"]["tools"][0]["name"], tool);
    assert_eq!(replies[2]["error"]["code"], -32602);
    replies
}

#[test]
fn sends_encoded_request() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/api", listener.local_addr().unwrap());
    let worker = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(&socket);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(line, "GET /api/pets/a%2Fb?fields=name+age HTTP/1.1\r\n");
        for header in reader.lines() {
            if header.unwrap().is_empty() {
                break;
            }
        }
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\ncat")
            .unwrap();
    });
    let replies = session(
        "examples/pets.yaml",
        "getPet",
        &base,
        json!({"id":"a/b","fields":"name age"}),
    );
    let result = &replies[3]["result"];
    assert_eq!(result["content"], json!([{"type":"text","text":"cat"}]));
    assert!(result.get("structuredContent").is_none());
    assert!(result["_meta"]["elapsed_ms"].as_u64().is_some());
    assert!(
        replies[1]["result"]["tools"][0]
            .get("outputSchema")
            .is_none()
    );
    worker.join().unwrap();
}

#[test]
fn http_errors_return_status_and_body() {
    for (body, structured) in [
        (
            r#"{ "error": "Not found" }"#,
            Some(json!({"error":"Not found"})),
        ),
        (r#"["Not found"]"#, None),
        ("404", None),
        ("Not found", None),
        ("", None),
        ("truncated", None),
    ] {
        let length = if body == "truncated" { 20 } else { body.len() };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            for header in BufReader::new(&socket).lines() {
                if header.unwrap().is_empty() {
                    break;
                }
            }
            write!(
                socket,
                "HTTP/1.1 404 Not Found\r\nContent-Length: {length}\r\n\r\n{body}"
            )
            .unwrap();
        });
        let replies = session("examples/pets.yaml", "getPet", &base, json!({"id":"42"}));
        worker.join().unwrap();
        let result = &replies[3]["result"];
        assert_eq!(result["isError"], true);
        let response = &result["structuredContent"];
        if length == body.len() {
            assert_eq!(result["content"], json!([{"type":"text","text":body}]));
            assert_eq!(result.get("structuredContent"), structured.as_ref());
            assert_eq!(result["_meta"]["status"], 404);
            assert!(result["_meta"]["elapsed_ms"].as_u64().is_some());
        } else {
            assert_eq!(response["error"], "Invalid API response");
            assert_eq!(response["status"], 404);
            assert!(response["elapsed_ms"].as_u64().is_some());
        }
    }
}

#[test]
fn transport_failure_reports_elapsed_time() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let worker = std::thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        drop(socket);
    });
    let replies = session("examples/pets.yaml", "getPet", &base, json!({"id":"42"}));
    worker.join().unwrap();
    let result = &replies[3]["result"]["structuredContent"];
    assert_eq!(result["status"], Value::Null);
    assert_eq!(result["error"], "HTTP request failed");
    assert!(result["elapsed_ms"].as_u64().is_some());
}

#[test]
fn rejects_missing_path() {
    let replies = session(
        "examples/pets.yaml",
        "getPet",
        "http://127.0.0.1:1",
        json!({}),
    );
    assert_eq!(
        replies[3]["result"]["structuredContent"]["error"],
        "Missing path value"
    );
    assert_eq!(
        replies[3]["result"]["structuredContent"].get("elapsed_ms"),
        Some(&Value::Null)
    );
}

#[test]
fn imports_nested_collection_and_rejects_extra_arguments() {
    let replies = session(
        "examples/collection.json",
        "health",
        "http://127.0.0.1:1",
        json!({"url":"other"}),
    );
    assert_eq!(
        replies[3]["result"]["structuredContent"]["error"],
        "Unexpected argument"
    );
}
