use crate::{Args, Server, config};
use clap::Parser;
use serde_json::json;

#[test]
fn each_request_uses_only_its_own_credential() {
    let path = std::env::temp_dir().join(format!("api2mcp-auth-{}.json", std::process::id()));
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/pets.yaml");
    let config = json!({"apis":[
        {"name":"one","file":file,"allow":["getPet"],"base_url":"https://one.example","token_env":"CARGO_PKG_NAME"},
        {"name":"two","file":file,"allow":["getPet"],"base_url":"https://two.example","token_env":"CARGO_PKG_VERSION"},
        {"name":"public","file":file,"allow":["getPet"]}
    ]});
    std::fs::write(&path, config.to_string()).unwrap();
    let args = Args::parse_from(["api2mcp", "--config", path.to_str().unwrap()]);
    let tools = config::load(&args).unwrap();
    std::fs::remove_file(path).unwrap();
    let server = Server {
        tools,
        client: reqwest::Client::new(),
    };
    assert_eq!(server.tools.len(), 3);
    for op in &server.tools {
        let request = server.prepare(op, &json!({"id":"42"})).unwrap();
        let header = request.headers().get("authorization");
        match op.name.as_str() {
            "one.getPet" => assert_eq!(header.unwrap(), concat!("Bearer ", env!("CARGO_PKG_NAME"))),
            "two.getPet" => assert_eq!(
                header.unwrap(),
                concat!("Bearer ", env!("CARGO_PKG_VERSION"))
            ),
            "public.getPet" => assert!(header.is_none()),
            _ => panic!("Unexpected operation"),
        }
    }
}
