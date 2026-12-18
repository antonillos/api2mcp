use crate::Server;
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn handle(server: &Server, line: &str, initialized: &mut bool) -> Option<Value> {
    let Ok(req) = serde_json::from_str::<Value>(line) else {
        return Some(error(&Value::Null, -32700, "Parse error"));
    };
    if req["jsonrpc"] != "2.0" || !req["method"].is_string() {
        return Some(error(&Value::Null, -32600, "Invalid request"));
    }
    let method = req["method"].as_str()?;
    let params = &req["params"];
    let id = req.get("id")?;
    let result = match method {
        "initialize" => {
            *initialized = true;
            let version = params["protocolVersion"]
                .as_str()
                .filter(|v| matches!(*v, "2024-11-05" | "2025-03-26" | "2025-06-18"))
                .unwrap_or("2025-11-25");
            json!({"protocolVersion":version,"capabilities":{"tools":{}},
                "serverInfo":{"name":"api2mcp","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        _ if !*initialized => return Some(error(id, -32002, "Initialize first")),
        "tools/list" => json!({"tools":server.tools.iter().map(|op|json!({
            "name":op.name,"inputSchema":op.schema
        })).collect::<Vec<_>>()}),
        "tools/call" => {
            let Some(op) = server
                .tools
                .iter()
                .find(|op| params["name"].as_str() == Some(op.name.as_str()))
            else {
                return Some(error(id, -32602, "Unknown tool"));
            };
            let response = server.call(op, params.get("arguments").unwrap_or(&json!({})));
            json!({"isError":response.is_err(),"content":[{"type":"text","text":response.unwrap_or_else(String::from)}]})
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

pub fn serve(server: Server) -> Result<(), &'static str> {
    let mut initialized = false;
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        if let Some(reply) = handle(
            &server,
            &line.map_err(|_| "Input failed")?,
            &mut initialized,
        ) {
            writeln!(out, "{reply}")
                .and_then(|_| out.flush())
                .map_err(|_| "Output failed")?;
        }
    }
    Ok(())
}
