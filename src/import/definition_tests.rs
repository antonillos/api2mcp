use super::parse_definition;
use serde_json::json;
use std::path::Path;

#[test]
fn yaml_bound_omission_changes_only_the_verified_schema_fields() {
    let source = b"
openapi: 3.1.0
components:
  schemas:
    Below:
      type: integer
      format: int64
      minimum: -9223372036854776000
      maximum: 9223372036854775807
    Above:
      type: integer
      format: int64
      minimum: -9223372036854775808
      maximum: 9223372036854776000
      default:
        type: integer
        format: int64
        maximum: 9223372036854776000
";
    let document = parse_definition(Path::new("schema.yaml"), source).unwrap();
    let schemas = &document["components"]["schemas"];
    assert_eq!(
        schemas["Below"],
        json!({"type":"integer","format":"int64","maximum":i64::MAX})
    );
    assert_eq!(
        schemas["Above"],
        json!({
            "type":"integer","format":"int64","minimum":i64::MIN,
            "default":{"type":"integer","format":"int64","maximum":9_223_372_036_854_776_000u64}
        })
    );
}
