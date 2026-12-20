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

#[test]
fn switching_catalog_environments_keeps_bearer_tokens_isolated() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("catalog.json");
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/pets.yaml");
    let catalog = json!({
        "name": "pets",
        "spec": file,
        "environments": {
            "staging": {
                "url": "https://staging.example.test",
                "allow": ["getPet"],
                "headers": {"Authorization": "Bearer {env:CARGO_PKG_NAME}"}
            },
            "production": {
                "url": "https://production.example.test",
                "allow": ["getPet"],
                "headers": {"Authorization": "Bearer {env:CARGO_PKG_VERSION}"}
            },
            "public": {
                "url": "https://public.example.test",
                "allow": ["getPet"]
            }
        },
        "tools": {
            "getPet": {"method": "GET", "path": "/pets/{id}", "enabled": true}
        }
    });
    std::fs::write(&path, catalog.to_string()).unwrap();
    let args = Args::parse_from(["api2mcp", "--config", path.to_str().unwrap()]);
    let server = Server {
        tools: config::load(&args).unwrap(),
        client: reqwest::Client::new(),
    };

    let staging_token = concat!("Bearer ", env!("CARGO_PKG_NAME"));
    let production_token = concat!("Bearer ", env!("CARGO_PKG_VERSION"));
    assert_ne!(staging_token, production_token);

    for (environment, expected_token) in [
        ("staging", Some(staging_token)),
        ("production", Some(production_token)),
        ("staging", Some(staging_token)),
        ("public", None),
    ] {
        let name = format!("{environment}.getPet");
        let operation = server.tools.iter().find(|op| op.name == name).unwrap();
        let request = server.prepare(operation, &json!({"id": "42"})).unwrap();
        assert_eq!(
            request.url().as_str(),
            format!("https://{environment}.example.test/pets/42")
        );
        let mut authorization = request.headers().get_all("authorization").iter();
        assert_eq!(
            authorization.next().map(|value| value.to_str().unwrap()),
            expected_token,
            "{name}"
        );
        assert!(authorization.next().is_none(), "{name}");
    }
}

#[tokio::test]
async fn keychain_authorization_resolves_when_sent_and_redacts_the_resolved_token() {
    use reqwest::header::AUTHORIZATION;

    let op =
        crate::import::operation("getPet", "GET", "https://pets.example.test", "/pets").unwrap();
    let server = Server {
        tools: vec![],
        client: reqwest::Client::new(),
    };
    let keychain = config::KeychainCredential {
        service: "staging-test".into(),
        account: "test-account".into(),
    };
    let original = server.prepare(&op, &json!({})).unwrap();
    assert!(original.headers().get(AUTHORIZATION).is_none());
    for token in ["first-test-token", "rotated-test-token"] {
        let mut request = original.try_clone().unwrap();
        crate::refresh_keychain(&mut request, &keychain, move |service, account| {
            assert_eq!(service, "staging-test");
            assert_eq!(account, "test-account");
            Ok(token.into())
        })
        .await
        .unwrap();
        let auth = request.headers().get(AUTHORIZATION).unwrap();
        assert_eq!(auth.to_str().unwrap(), format!("Bearer {token}"));
        assert!(auth.is_sensitive());
        assert_eq!(
            crate::redact_response_body(format!("response: {token}"), Some(auth)),
            "response: [REDACTED]"
        );
    }

    let mut request = original;
    let error = crate::refresh_keychain(&mut request, &keychain, |_, _| {
        Err("Keychain lookup failed")
    })
    .await
    .unwrap_err();
    assert_eq!(error, "Keychain lookup failed");
    assert!(request.headers().get(AUTHORIZATION).is_none());
}
