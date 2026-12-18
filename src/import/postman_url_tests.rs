use serde_json::{Value, json};

use super::parse;

#[test]
fn structured_url_builds_the_authority_and_uses_query_metadata() {
    let url = json!({
        "protocol": "http",
        "host": ["{{server}}", "example", "test"],
        "port": "8080",
        "path": ["products", ":id", ""],
        "variable": [{"key": "id", "value": "example-id"}],
        "query": [
            {"key": "enabled", "value": "a + b"},
            {"key": "optional"},
            {"disabled": true}
        ]
    });
    let parsed = parse(&url, &json!([{"key": "server", "value": "test"}]), None).unwrap();

    assert_eq!(parsed.base, "http://test.example.test:8080");
    assert_eq!(parsed.path, "/products/{id}/");
    assert_eq!(
        parsed.query,
        vec![
            ("enabled".to_owned(), Some("a + b".to_owned())),
            ("optional".to_owned(), None),
        ]
    );
}

#[test]
fn base_variable_can_include_the_origin_and_a_path_prefix() {
    let url = json!({"host": ["{{baseUrl}}"], "path": "products/:id"});
    let variables = json!([{"key": "baseUrl", "value": "http://example.test/api/"}]);

    let parsed = parse(&url, &variables, None).unwrap();

    assert_eq!(parsed.base, "http://example.test/api/");
    assert_eq!(parsed.path, "/products/{id}");

    let reloaded = parse(&url, &variables, Some(&parsed.base)).unwrap();

    assert_eq!(reloaded.base, parsed.base);
    assert_eq!(reloaded.path, parsed.path);

    let overridden = parse(&url, &variables, Some("https://override.test/v2")).unwrap();

    assert_eq!(overridden.base, "https://override.test/v2");
    assert_eq!(overridden.path, "/products/{id}");
}

#[test]
fn override_can_supply_the_destination_for_an_empty_base_variable() {
    let url = json!({"raw": "{{baseUrl}}/products"});
    for variables in [Value::Null, json!([{"key": "baseUrl", "value": ""}])] {
        let parsed = parse(&url, &variables, Some("https://override.test/")).unwrap();

        assert_eq!(parsed.base, "https://override.test/");
        assert_eq!(parsed.path, "/products");
    }
}

#[test]
fn base_variable_without_path_does_not_add_a_trailing_slash() {
    let variables = json!([{"key": "base", "value": "example.test/api"}]);
    let parsed = parse(&json!("{{base}}?mode=all"), &variables, None).unwrap();

    assert_eq!(parsed.base, "https://example.test/api");
    assert!(parsed.path.is_empty());

    let mut op = super::super::operation("base", "GET", &parsed.base, &parsed.path).unwrap();
    let (key, example) = &parsed.query[0];
    op.parameter(key, json!({"type": "string", "default": example}), false)
        .unwrap();
    op.query.push(key.clone());

    let request = crate::request_url(&op, &serde_json::Map::new()).unwrap();

    assert_eq!(request.as_str(), "https://example.test/api?mode=all");
}

#[test]
fn raw_query_preserves_order_and_simple_string_examples() {
    let raw = json!("https://example.test/products/:id?mode=all&empty=&optional");
    let parsed = parse(&raw, &Value::Null, None).unwrap();

    assert_eq!(parsed.base, "https://example.test");
    assert_eq!(parsed.path, "/products/{id}");
    assert_eq!(
        parsed.query,
        vec![
            ("mode".to_owned(), Some("all".to_owned())),
            ("empty".to_owned(), Some(String::new())),
            ("optional".to_owned(), None),
        ]
    );
}

#[test]
fn structured_urls_can_have_a_string_host_and_no_path_or_query() {
    let parsed = parse(&json!({"host": "example.test"}), &Value::Null, None).unwrap();

    assert_eq!(parsed.base, "https://example.test");
    assert_eq!(parsed.path, "/");
    assert!(parsed.query.is_empty());
}

#[test]
fn structured_urls_use_the_explicit_protocol_or_default_to_https_with_a_port() {
    let explicit = json!({"protocol": "https", "host": "example.test", "port": "8080"});
    let implicit = json!({"host": ["{{host}}"], "port": "8080"});
    let variables = json!([{"key": "host", "value": "example.test"}]);

    for url in [explicit, implicit] {
        let parsed = parse(&url, &variables, None).unwrap();

        assert_eq!(parsed.base, "https://example.test:8080");
        assert_eq!(parsed.path, "/");
    }
}

#[test]
fn malformed_targets_are_rejected_without_printing_values() {
    let targets = [
        json!({}),
        json!({"host": []}),
        json!({"host": ["example", false]}),
        json!({"host": "example.test/surprise"}),
        json!({"host": "example.test", "port": 80}),
        json!({"host": "example.test", "path": "bad?foo=bar"}),
        json!({"host": "example.test", "hash": "private"}),
        json!({"host": "example.test", "protocol": "ssh"}),
        json!({"host": "example.test", "protocol": 1}),
        json!("http://user:private@example.test/products"),
        json!("http://example.test/products#private"),
        json!("http://example.test/products?q=private%FF"),
        json!("http://example.test/products?q=private+value"),
        json!("http://example.test/products/%FF"),
        json!("http://example.test//products"),
        json!("http://example.test/.."),
        json!("http://example.test/:"),
        json!("http://example.test/:{{id}}"),
        json!("http://example.test/{{private}}"),
        json!("http://example.test\\@example.test"),
        json!("relative"),
    ];

    for target in targets {
        let error = parse(&target, &Value::Null, None).err().unwrap();
        assert!(!error.contains("private"));
    }
}

#[test]
fn malformed_structured_query_and_raw_placeholders_are_rejected() {
    for query in [
        json!({}),
        json!([{}]),
        json!([{"key": "", "value": "example"}]),
        json!([{"key": "mode", "value": 1}]),
        json!([{"key": "mode", "value": "{{secret}}"}]),
        json!([{"key": "mode", "value": "\n"}]),
    ] {
        let url = json!({"raw": "https://example.test", "query": query});
        assert!(parse(&url, &Value::Null, None).is_err());
    }
}

#[test]
fn missing_duplicated_invalid_and_secret_collection_variables_are_rejected() {
    let url = json!("{{base}}/products");
    for variables in [
        Value::Null,
        json!([]),
        json!([{"key": "base", "value": true}]),
        json!([{"key": "base", "value": "https://example.test?private"}]),
        json!([{"key": "base", "value": "https://"}]),
        json!([{"key": "base", "value": "https://example.test/:private"}]),
        json!([{"key": "base", "value": "https://example.test/a/../private"}]),
        json!([{"key": "base", "value": "https://example.test", "type": "secret"}]),
        json!([
            {"key": "base", "value": "https://example.test"},
            {"key": "base", "value": "https://other.example.test"},
        ]),
    ] {
        let error = parse(&url, &variables, None).err().unwrap();
        assert!(!error.contains("private"));
    }
}

#[test]
fn authority_variables_cannot_add_url_syntax() {
    let raw = json!("http://{{host}}/products");
    let broken = json!("http://{{host}/products");
    assert!(parse(&broken, &Value::Null, None).is_err());
    assert!(parse(&raw, &Value::Null, None).is_err());
    for value in ["example.test/other", "example.test:80", "user@example.test"] {
        let variables = json!([{"key": "host", "value": value}]);
        assert!(parse(&raw, &variables, None).is_err());
    }

    let parsed = parse(&raw, &Value::Null, Some("https://override.test")).unwrap();
    assert_eq!(parsed.base, "https://override.test/");
}
