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

#[tokio::test]
async fn remote_requires_bearer_and_serves_mcp() {
    let mut server = Process(
        Command::new(env!("CARGO_BIN_EXE_api2mcp"))
            .args([
                "examples/pets.yaml",
                "--allow",
                "getPet",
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
    let init=authorized().json(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}})).send().await.unwrap();
    assert_eq!(init.status(), 200);
    assert!(init.json::<Value>().await.unwrap()["result"]["capabilities"]["tools"].is_object());
    let tools = authorized()
        .json(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(tools["result"]["tools"][0]["name"], "getPet", "{tools}");
}
