use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Events {
    response: reqwest::Response,
    pending: Vec<u8>,
}

impl Events {
    fn new(response: reqwest::Response) -> Self {
        assert_eq!(response.status(), 200);
        assert!(
            response.headers()["content-type"]
                .to_str()
                .unwrap()
                .starts_with("text/event-stream")
        );
        Self {
            response,
            pending: Vec::new(),
        }
    }

    async fn next(&mut self) -> Value {
        loop {
            while let Some(end) = self.pending.iter().position(|&b| b == b'\n') {
                let line: Vec<_> = self.pending.drain(..=end).collect();
                if let Some(data) = std::str::from_utf8(&line)
                    .unwrap()
                    .strip_prefix("data:")
                    .filter(|data| !data.trim().is_empty())
                {
                    return serde_json::from_str(data).unwrap();
                }
            }
            let chunk = self
                .response
                .chunk()
                .await
                .unwrap()
                .expect("MCP event stream ended early");
            self.pending.extend_from_slice(&chunk);
        }
    }
}

#[tokio::test]
async fn remote_requires_bearer_and_serves_mcp() {
    let upstream = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    upstream.set_nonblocking(true).unwrap();
    let base = format!("http://{}", upstream.local_addr().unwrap());
    let mut server = Process(
        Command::new(env!("CARGO_BIN_EXE_api2mcp"))
            .args([
                "examples/collection.json",
                "--allow",
                "reset",
                "--base-url",
                &base,
                "--listen",
                "127.0.0.1:0",
                "--mcp-token-env",
                "TEST_MCP_TOKEN",
            ])
            .env("TEST_MCP_TOKEN", "test-secret")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut line = String::new();
    BufReader::new(server.0.stderr.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let url = line.trim().strip_prefix("Listening on ").expect(&line);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let post = || {
        client
            .post(url)
            .header("Accept", "application/json, text/event-stream")
    };
    for request in [post(), post().bearer_auth("wrong")] {
        assert_eq!(request.send().await.unwrap().status(), 401);
    }
    let authorized = || post().bearer_auth("test-secret");
    assert_eq!(
        authorized()
            .header("Origin", "https://example.org")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let init = authorized()
        .json(&json!({
            "jsonrpc":"2.0", "id":1, "method":"initialize",
            "params":{
                "protocolVersion":"2025-11-25",
                "capabilities":{"elicitation":{"form":{}}},
                "clientInfo":{"name":"test","version":"1"}
            }
        }))
        .send()
        .await
        .unwrap();
    let session = init.headers()["mcp-session-id"].clone();
    assert!(!session.is_empty());
    let hello = Events::new(init).next().await;
    assert!(
        hello["result"]["capabilities"]["tools"].is_object(),
        "{hello}"
    );
    let request = || {
        authorized()
            .header("Mcp-Session-Id", session.clone())
            .header(
                "MCP-Protocol-Version",
                hello["result"]["protocolVersion"].as_str().unwrap(),
            )
    };
    let ready = request()
        .json(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
        .send()
        .await
        .unwrap();
    assert_eq!(ready.status(), 202);
    let list = request()
        .json(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
        .send()
        .await
        .unwrap();
    let tools = Events::new(list).next().await;
    assert_eq!(tools["result"]["tools"][0]["name"], "reset", "{tools}");

    let mut notifications = Events::new(
        client
            .get(url)
            .bearer_auth("test-secret")
            .header("Accept", "text/event-stream")
            .header("Mcp-Session-Id", session.clone())
            .header("MCP-Protocol-Version", "2025-11-25")
            .send()
            .await
            .unwrap(),
    );
    let call = request()
        .json(&json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"reset","arguments":{}}}))
        .send().await.unwrap();
    let mut events = Events::new(call);
    let prompt = tokio::select! {
        message = notifications.next()=>message,
        message = events.next()=>message,
    };
    assert_eq!(prompt["method"], "elicitation/create", "{prompt}");
    assert_eq!(
        prompt["params"]["requestedSchema"]["properties"]["confirm"]["type"],
        "boolean"
    );
    let decline = request()
        .json(&json!({"jsonrpc":"2.0","id":prompt["id"],"result":{"action":"decline"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(decline.status(), 202);
    let reply = events.next().await;
    assert_eq!(reply["id"], 3);
    assert_eq!(reply["result"]["isError"], true, "{reply}");
    assert_eq!(reply["result"]["structuredContent"]["ok"], false, "{reply}");
    assert_eq!(
        upstream.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
