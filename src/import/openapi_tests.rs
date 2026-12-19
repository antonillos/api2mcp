use super::{apply_openapi_parameters, operation};
use serde_json::json;

#[test]
fn openapi_operation_parameters_override_resolved_path_parameters_by_identity() {
    let doc = json!({"components":{"parameters":{
        "Filter":{"name":"filter","in":"query","required":true},
        "OptionalFilter":{"name":"filter","in":"query","required":false}
    }}});
    let item = json!({"parameters":[
        {"$ref":"#/components/parameters/Filter"},
        {"name":"include","in":"query","required":true}
    ]});
    let spec = json!({"parameters":[{"$ref":"#/components/parameters/OptionalFilter"}]});
    let mut op = operation("list", "get", "https://example.test", "/widgets").unwrap();
    apply_openapi_parameters(&doc, &mut op, &item, &spec).unwrap();
    assert_eq!(op.query, ["filter", "include"]);
    assert_eq!(op.schema["required"], json!(["include"]));
    assert_eq!(op.schema["properties"]["filter"], json!({"type":"string"}));
}

#[test]
fn openapi_duplicate_parameters_in_one_list_remain_invalid() {
    let doc = json!({});
    let item = json!({"parameters":[
        {"name":"filter","in":"query"},
        {"name":"filter","in":"query","required":true}
    ]});
    let mut op = operation("list", "get", "https://example.test", "/widgets").unwrap();
    assert_eq!(
        apply_openapi_parameters(&doc, &mut op, &item, &json!({})),
        Err("Duplicate OpenAPI parameter in the same list")
    );
}

#[test]
fn openapi_unresolved_path_item_cannot_be_filtered_by_operation_id() {
    let doc = json!({"openapi":"3.0.2","servers":[{"url":"https://example.test"}],"paths":{
        "/widgets":{"get":{"operationId":"list"}},
        "/other":{"$ref":"https://example.test/external.json"}
    }});
    let args = crate::config::ApiSpec::from_catalog(
        Default::default(),
        vec!["list".into()],
        None,
        None,
        None,
        None,
    );
    assert!(matches!(
        super::load(&doc, &args),
        Err("External OpenAPI $ref is not supported")
    ));
}
