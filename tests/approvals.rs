use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    process::{Child, ChildStdout, Command, Stdio},
};
use tempfile::TempDir;

struct Session(Child, BufReader<ChildStdout>);

impl Session {
    fn new(home: &TempDir, native: bool, profile: &str) -> Self {
        Self::start(home, native, profile, "catalog.json")
    }

    fn start(home: &TempDir, native: bool, profile: &str, catalog: &str) -> Self {
        let mut child = command(home)
            .args(["serve", "--config", catalog, "--profile", profile])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let reader = BufReader::new(child.stdout.take().unwrap());
        let mut session = Self(child, reader);
        let caps = if native {
            json!({"elicitation":{"form":{}}})
        } else {
            json!({})
        };
        let init=session.send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":caps,"clientInfo":{"name":"test","version":"1"}}}));
        assert!(init["result"].is_object(), "{init}");
        writeln!(
            session.0.stdin.as_mut().unwrap(),
            "{}",
            json!({"jsonrpc":"2.0","method":"notifications/initialized"})
        )
        .unwrap();
        session
    }

    fn send(&mut self, message: Value) -> Value {
        writeln!(self.0.stdin.as_mut().unwrap(), "{message}").unwrap();
        let mut line = String::new();
        self.1.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn call(&mut self) -> Value {
        self.send(json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"deletePet","arguments":{"id":"42","q":"private-query","body":{"text":"private-body"}}}}))
    }

    fn always(&mut self, native: bool) -> Value {
        let prompt = self.call();
        if native {
            assert_eq!(
                prompt["params"]["requestedSchema"]["properties"]["decision"]["type"], "string",
                "{prompt}"
            );
            self.send(json!({"jsonrpc":"2.0","id":prompt["id"],"result":{"action":"accept","content":{"decision":"Confirm always"}}}))
        } else {
            let pending = &prompt["result"]["structuredContent"]["confirmation"];
            assert_eq!(pending["allowAlways"], true, "{prompt}");
            self.resolve(pending)
        }
    }

    fn resolve(&mut self, pending: &Value) -> Value {
        self.send(json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":pending["tool"],"arguments":{"token":pending["token"],"confirm":true,"always":true}}}))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let status = self.0.wait().unwrap();
        assert!(std::thread::panicking() || status.success());
    }
}

fn command(home: &TempDir) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_api2mcp"));
    command
        .env("XDG_CONFIG_HOME", home.path())
        .env_remove("API2MCP_CONFIRMATION")
        .current_dir(home.path());
    command
}

fn fixture(home: &TempDir, base: &str, policy: &str) {
    let spec = json!({"openapi":"3.1.0","info":{"title":"Pets","version":"1"},"servers":[{"url":base}],"paths":{"/pets/{id}":{"delete":{"operationId":"deletePet","parameters":[
        {"name":"id","in":"path","required":true,"schema":{"type":"string"}},
        {"name":"q","in":"query","schema":{"type":"string"}}
    ],"requestBody":{"content":{"application/json":{"schema":{"type":"object"}}}},"responses":{"200":{"description":"ok"}}}}}});
    fs::write(home.path().join("spec.json"), spec.to_string()).unwrap();
    let catalog = json!({"name":"pets","spec":"spec.json","connection":{"url":base,"oauth":false,"headers":{}},"tools":{"deletePet":{"method":"DELETE","path":"/pets/{id}","enabled":true,"confirmation":policy}},"profiles":{"first":["deletePet"],"second":["deletePet"]}});
    fs::write(home.path().join("catalog.json"), catalog.to_string()).unwrap();
}

fn list(home: &TempDir) -> Value {
    let result = command(home).args(["approvals", "list"]).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    serde_json::from_slice(&result.stdout).unwrap()
}

fn round_trip(native: bool) {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    fixture(&home, &base, "auto");
    let worker = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut socket, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(&socket).lines();
            assert_eq!(
                lines.next().unwrap().unwrap(),
                "DELETE /pets/42?q=private-query HTTP/1.1"
            );
            for line in lines {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
        }
    });
    let result = Session::new(&home, native, "first").always(native);
    assert_eq!(result["result"]["_meta"]["status"], 200, "{result}");
    let grants = list(&home);
    assert_eq!(grants.as_object().unwrap().len(), 1);
    let stored = fs::read_to_string(home.path().join("api2mcp/approvals/grants.json")).unwrap();
    assert!(!stored.contains("private-"));
    let (id, grant) = grants.as_object().unwrap().iter().next().unwrap();
    assert_eq!(grant["route"], "/pets/{id}");
    let mut restarted = Session::new(&home, false, "first");
    assert_eq!(restarted.call()["result"]["_meta"]["status"], 200);
    worker.join().unwrap();
    let pending = |profile| {
        let reply = Session::new(&home, false, profile).call();
        reply["result"]["structuredContent"]["confirmation"]["allowAlways"].clone()
    };
    assert_eq!(pending("second"), true);
    fs::copy(
        home.path().join("catalog.json"),
        home.path().join("other.json"),
    )
    .unwrap();
    let other = Session::start(&home, false, "first", "other.json").call();
    assert_eq!(
        other["result"]["structuredContent"]["confirmation"]["allowAlways"],
        true
    );
    fixture(&home, &format!("{base}/other"), "auto");
    assert_eq!(pending("first"), true);
    fixture(&home, &base, "required");
    let mut required = Session::new(&home, false, "first");
    let prompt = required.call();
    let confirmation = &prompt["result"]["structuredContent"]["confirmation"];
    assert_eq!(confirmation["allowAlways"], false);
    assert_eq!(
        required.resolve(confirmation)["result"]["structuredContent"]["elapsed_ms"],
        Value::Null
    );
    assert!(
        command(&home)
            .args(["approvals", "revoke", id])
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(list(&home), json!({}));
    assert_eq!(
        restarted.call()["result"]["structuredContent"]["confirmation"]["allowAlways"],
        true
    );
}

#[test]
fn native_approval_survives_restart() {
    round_trip(true);
}

#[test]
fn structured_approval_survives_restart() {
    round_trip(false);
}

#[test]
fn required_native_form_only_accepts_a_single_call() {
    let home = tempfile::tempdir().unwrap();
    fixture(&home, "http://127.0.0.1:1", "required");
    let mut session = Session::new(&home, true, "first");
    let prompt = session.call();
    let properties = &prompt["params"]["requestedSchema"]["properties"];
    assert_eq!(properties["confirm"]["type"], "boolean");
    assert!(properties.get("decision").is_none());
    let reply = session.send(json!({"jsonrpc":"2.0","id":prompt["id"],"result":{"action":"accept","content":{"confirm":false}}}));
    assert_eq!(
        reply["result"]["structuredContent"]["error"],
        "Request not confirmed"
    );
    assert_eq!(list(&home), json!({}));
}

#[cfg(unix)]
#[test]
fn symlinked_store_or_lock_blocks_permanent_approval() {
    for name in ["grants.json", "grants.lock"] {
        let home = tempfile::tempdir().unwrap();
        fixture(&home, "http://127.0.0.1:1", "auto");
        let dir = home.path().join("api2mcp/approvals");
        fs::create_dir_all(&dir).unwrap();
        let target = home.path().join("target");
        fs::write(&target, "{}").unwrap();
        std::os::unix::fs::symlink(&target, dir.join(name)).unwrap();
        let result = Session::new(&home, false, "first").always(false);
        assert_eq!(
            result["result"]["structuredContent"]["error"],
            "Cannot access saved approvals"
        );
        assert_eq!(fs::read_to_string(target).unwrap(), "{}");
    }
}

#[test]
fn corrupt_approval_store_prevents_saving_and_sending() {
    let home = tempfile::tempdir().unwrap();
    fixture(&home, "http://127.0.0.1:1", "auto");
    let dir = home.path().join("api2mcp/approvals");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("grants.json"), "invalid").unwrap();
    let result = Session::new(&home, false, "first").always(false);
    assert_eq!(
        result["result"]["structuredContent"]["error"],
        "Cannot access saved approvals"
    );
}

#[test]
fn once_prompts_for_get_and_reuses_approval_only_in_the_same_environment() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    fs::write(
        home.path().join("spec.json"),
        json!({
            "openapi": "3.1.0", "paths": {"/pets": {"get": {"operationId": "listPets"}}}
        })
        .to_string(),
    )
    .unwrap();
    let environment = json!({"url": base, "allow": ["listPets"], "confirmation": "once"});
    fs::write(
        home.path().join("catalog.json"),
        json!({
            "name": "pets", "spec": "spec.json",
            "environments": {"staging": environment, "production": environment},
            "tools": {"listPets": {"method": "GET", "path": "/pets", "enabled": true}},
            "profiles": {"first": ["listPets"]}
        })
        .to_string(),
    )
    .unwrap();

    let worker = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut socket, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(&socket).lines();
            assert_eq!(lines.next().unwrap().unwrap(), "GET /pets HTTP/1.1");
            for line in lines {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
        }
    });
    let call = |session: &mut Session, name| {
        session.send(json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":name,"arguments":{}}
        }))
    };
    let mut session = Session::new(&home, false, "first");
    let staging = call(&mut session, "staging.listPets");
    let pending = &staging["result"]["structuredContent"]["confirmation"];
    assert_eq!(pending["allowAlways"], true, "{staging}");
    assert_eq!(session.resolve(pending)["result"]["_meta"]["status"], 200);
    assert_eq!(
        call(&mut session, "staging.listPets")["result"]["_meta"]["status"],
        200
    );
    worker.join().unwrap();

    let production = call(&mut session, "production.listPets");
    assert_eq!(
        production["result"]["structuredContent"]["confirmation"]["allowAlways"],
        true
    );
    assert_eq!(list(&home).as_object().unwrap().len(), 1);
}
