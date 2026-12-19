use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};

fn read_message(reader: &mut impl BufRead) -> Value {
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

fn assert_no_request(listener: &TcpListener) {
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

fn delete_pet(answer: Option<Value>, approved: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let path = std::env::temp_dir().join(format!(
        "api2mcp-delete-{}-{}.yaml",
        std::process::id(),
        address.port()
    ));
    let mut definition = fs::File::create_new(&path).unwrap();
    write!(definition, "openapi: 3.1.0\ninfo: {{title: Pets, version: '1'}}\nservers:\n  - url: http://{address}\npaths:\n  /pets/42:\n    delete:\n      operationId: deletePet\n      responses:\n        '200': {{description: Deleted}}\n").unwrap();
    drop(definition);

    let home = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
        .env("XDG_CONFIG_HOME", home.path())
        .arg(&path)
        .args(["--allow", "deletePet"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let use_structured_confirmation = answer.is_none();
    let capabilities = if answer.is_some() {
        json!({"elicitation":{"form":{}}})
    } else {
        json!({})
    };
    let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":capabilities,"clientInfo":{"name":"test","version":"1"}}});
    writeln!(input, "{init}").unwrap();
    let initialized = read_message(&mut output);
    fs::remove_file(path).unwrap();
    assert!(initialized["result"].is_object(), "{initialized}");
    let ready = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
    let call = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"deletePet","arguments":{}}});
    writeln!(input, "{ready}\n{call}").unwrap();

    if let Some(answer) = answer {
        let prompt = read_message(&mut output);
        assert_eq!(prompt["method"], "elicitation/create", "{prompt}");
        assert_eq!(
            prompt["params"]["requestedSchema"]["properties"]["decision"]["enum"],
            json!(["Cancel", "Confirm", "Confirm always"]),
            "{prompt}"
        );
        assert_no_request(&listener);
        let response = json!({"jsonrpc":"2.0","id":prompt["id"],"result":answer});
        writeln!(input, "{response}").unwrap();
    }
    if use_structured_confirmation {
        let reply = read_message(&mut output);
        let pending = &reply["result"]["structuredContent"];
        assert_eq!(pending.get("elapsed_ms"), Some(&Value::Null));
        let confirmation = &pending["confirmation"];
        assert_eq!(confirmation["tool"], "confirm_request");
        assert!(confirmation["token"].is_string());
        assert_no_request(&listener);
        let confirm = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{
            "name":confirmation["tool"],
            "arguments":{"token":confirmation["token"],"confirm":approved}
        }});
        writeln!(input, "{confirm}").unwrap();
    }
    let worker = approved.then(|| {
        let listener = listener.try_clone().unwrap();
        listener.set_nonblocking(false).unwrap();
        std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(&socket).lines();
            assert_eq!(lines.next().unwrap().unwrap(),"DELETE /pets/42 HTTP/1.1");
            for line in lines {
                if line.unwrap().is_empty(){break;}
            }
            let body = r#"{"deleted":42}"#;
            write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
        })
    });
    let reply = read_message(&mut output);
    drop(input);
    assert!(child.wait().unwrap().success());
    assert!(!home.path().join("api2mcp/approvals/grants.json").exists());
    assert_eq!(reply["id"], 2, "{reply}");
    let result = &reply["result"];
    assert_eq!(result["isError"], !approved, "{reply}");
    assert_eq!(result["structuredContent"]["ok"], approved, "{reply}");
    if let Some(worker) = worker {
        assert!(result["structuredContent"]["elapsed_ms"].as_u64().is_some());
        worker.join().unwrap();
        assert_eq!(result["structuredContent"]["status"], 200);
        assert_eq!(result["structuredContent"]["data"], json!({"deleted":42}));
    } else {
        assert_eq!(
            result["structuredContent"].get("elapsed_ms"),
            Some(&Value::Null)
        );
        assert_no_request(&listener);
    }
}

#[test]
fn sends_delete_after_explicit_confirmation() {
    delete_pet(
        Some(json!({"action":"accept","content":{"confirm":true}})),
        true,
    );
}

#[test]
fn native_decisions_confirm_once_or_cancel() {
    for (decision, approved) in [("Confirm", true), ("Cancel", false), ("unknown", false)] {
        delete_pet(
            Some(json!({"action":"accept","content":{"decision":decision}})),
            approved,
        );
    }
}

#[test]
fn declined_delete_never_reaches_api() {
    delete_pet(Some(json!({"action":"decline"})), false);
}

#[test]
fn unchecked_confirmation_never_reaches_api() {
    delete_pet(
        Some(json!({"action":"accept","content":{"confirm":false}})),
        false,
    );
}

#[test]
fn structured_confirmation_decline_never_reaches_api() {
    delete_pet(None, false);
}

#[test]
fn sends_delete_after_structured_confirmation() {
    delete_pet(None, true);
}
