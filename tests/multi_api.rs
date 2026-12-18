use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Fixture(PathBuf);

impl Fixture {
    fn new(apis: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "api2mcp-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::write(
            path.join("pets.yaml"),
            include_str!("../examples/pets.yaml"),
        )
        .unwrap();
        fs::write(path.join("config.yaml"), format!("apis:\n{apis}\n")).unwrap();
        Self(path)
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_api2mcp"));
        command.arg("--config").arg(self.0.join("config.yaml"));
        command
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn routes_identical_operation_ids_to_the_selected_api() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let host = listener.local_addr().unwrap();
    let fixture = Fixture::new(&format!(
        "  - {{name: sales, file: pets.yaml, allow: [getPet], base_url: 'http://{host}/first'}}\n  - {{name: support, file: pets.yaml, allow: [getPet], base_url: 'http://{host}/second'}}"
    ));
    let worker = std::thread::spawn(move || {
        for prefix in ["second", "first"] {
            let (mut socket, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(&socket).lines();
            assert_eq!(
                lines.next().unwrap().unwrap(),
                format!("GET /{prefix}/pets/42 HTTP/1.1")
            );
            for line in lines {
                let header = line.unwrap();
                if header.is_empty() {
                    break;
                }
                assert!(!header.to_ascii_lowercase().starts_with("authorization:"));
            }
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{prefix}",
                prefix.len()
            )
            .unwrap();
        }
    });
    let mut child = fixture
        .command()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut request = |message: Value| -> Value {
        writeln!(stdin, "{message}").unwrap();
        if message.get("id").is_none() {
            return Value::Null;
        }
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };
    request(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
    );
    request(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    let list = request(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
    let mut names: Vec<_> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["sales.getPet", "support.getPet"]);
    for (id, name, expected) in [
        (3, "support.getPet", "second"),
        (4, "sales.getPet", "first"),
    ] {
        let reply = request(
            json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":{"id":"42"}}}),
        );
        assert_eq!(reply["result"]["structuredContent"]["data"], expected);
    }
    drop(stdin);
    assert!(child.wait().unwrap().success());
    worker.join().unwrap();
}

#[test]
fn refuses_invalid_api_configuration_before_serving() {
    let valid = "  - {name: sales, file: pets.yaml, allow: [getPet]}";
    for (apis, extra, reason) in [
        (format!("{valid}\n{valid}"), vec![], "duplicate API name"),
        (
            "  - {name: sales, file: pets.yaml, allow: [], token_env: TEST_TOKEN}".to_owned(),
            vec![],
            "allowed operation",
        ),
        (
            "  - {name: sales, file: pets.yaml, allow: [getPet], token_env: TEST_TOKEN}".to_owned(),
            vec![],
            "HTTPS",
        ),
        (
            valid.to_owned(),
            vec!["--allow", "getPet"],
            "cannot be used with",
        ),
    ] {
        let fixture = Fixture::new(&apis);
        let output = fixture
            .command()
            .args(extra)
            .env("TEST_TOKEN", "test-only-secret")
            .output()
            .unwrap();
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(!output.status.success());
        assert!(!error.contains("test-only-secret"));
        assert!(error.contains(reason), "{error}");
    }
}
