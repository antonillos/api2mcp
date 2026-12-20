use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

use super::reference;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Shape {
    PathItem,
    Operation,
    Parameter,
    Body,
    Response,
    Media,
    Callback,
    Schema,
}

type Node<'a> = (Shape, &'a Value);

pub(super) type Position = (u64, u64);
type NodeId = *const Value;

#[derive(Clone, Copy)]
struct Field {
    position: Position,
    wide: bool,
}

#[derive(Default)]
pub(super) struct Positions(BTreeMap<String, Field>);

impl Positions {
    pub(super) fn insert(&mut self, path: String, position: Position, wide: bool) {
        self.0.insert(path, Field { position, wide });
    }

    fn index(&self, doc: &Value) -> HashMap<NodeId, Field> {
        self.0
            .iter()
            .filter_map(|(path, field)| {
                doc.pointer(path)
                    .map(|bound| (std::ptr::from_ref(bound), *field))
            })
            .collect()
    }
}

pub(super) fn has_omissions(doc: &Value) -> Result<bool, &'static str> {
    Ok(!collect_omissions(doc, &HashMap::new())?.is_empty())
}

pub(super) fn sanitize(doc: Value, positions: Positions) -> Result<Value, String> {
    let fields = positions.index(&doc);
    let omitted = collect_omissions(&doc, &fields)?;
    reject_unhandled_overflow(&positions, &doc, &omitted)?;
    if omitted.is_empty() {
        return Ok(doc);
    }
    let output = without_omitted(&doc, &omitted);
    let mut warnings: Vec<_> = omitted.values().collect();
    warnings.sort_by_key(|(keyword, position)| (*position, *keyword));
    for (keyword, position) in warnings {
        let message = format!("Omitted OpenAPI int64 {keyword} outside the signed 64-bit range");
        eprintln!(
            "Warning: {}",
            super::definition::positioned(&message, *position)
        );
    }
    Ok(output)
}

fn collect_omissions(
    doc: &Value,
    fields: &HashMap<NodeId, Field>,
) -> Result<Omissions, &'static str> {
    if !doc["openapi"]
        .as_str()
        .is_some_and(|version| version.starts_with("3."))
    {
        return Ok(HashMap::new());
    }

    let mut omitted = HashMap::new();
    let mut pending = roots(doc);
    let mut visited = HashSet::new();
    while let Some((shape, value)) = pending.pop() {
        if visited.insert((shape, std::ptr::from_ref(value))) {
            inspect(doc, shape, value, &mut pending);
            if shape == Shape::Schema {
                collect_bounds(value, fields, &mut omitted)?;
            }
        }
    }
    Ok(omitted)
}

fn roots(doc: &Value) -> Vec<Node<'_>> {
    use Shape::*;
    let mut nodes = Vec::new();
    nodes.extend(
        entries(&doc["paths"])
            .filter(|(key, _)| key.starts_with('/'))
            .map(|(_, value)| (PathItem, value)),
    );
    add_map(&mut nodes, &doc["webhooks"], PathItem);
    let components = &doc["components"];
    for (field, shape) in [
        ("schemas", Schema),
        ("parameters", Parameter),
        ("headers", Parameter),
        ("requestBodies", Body),
        ("responses", Response),
        ("callbacks", Callback),
        ("pathItems", PathItem),
    ] {
        add_map(&mut nodes, &components[field], shape);
    }
    nodes
}

fn inspect<'a>(doc: &'a Value, shape: Shape, value: &'a Value, nodes: &mut Vec<Node<'a>>) {
    if let Some(target) = value
        .get("$ref")
        .and_then(|reference| reference::target(doc, reference).ok())
    {
        nodes.push((shape, target));
    }
    match shape {
        Shape::Schema => add_subschemas(nodes, value),
        Shape::PathItem | Shape::Operation => add_route_children(nodes, shape, value),
        _ => add_openapi_children(nodes, shape, value),
    }
}

fn add_openapi_children<'a>(nodes: &mut Vec<Node<'a>>, shape: Shape, value: &'a Value) {
    use Shape::*;
    match shape {
        Parameter => {
            add_child(nodes, value, "schema", Schema);
            add_openapi_map(nodes, &value["content"], Media);
        }
        Body => add_openapi_map(nodes, &value["content"], Media),
        Response => {
            add_openapi_map(nodes, &value["content"], Media);
            add_map(nodes, &value["headers"], Parameter);
        }
        Media => add_child(nodes, value, "schema", Schema),
        Callback => add_openapi_map(nodes, value, PathItem),
        PathItem | Operation | Schema => {}
    }
}

fn add_route_children<'a>(nodes: &mut Vec<Node<'a>>, shape: Shape, value: &'a Value) {
    use Shape::*;
    add_array(nodes, &value["parameters"], Parameter);
    if shape == Operation {
        add_child(nodes, value, "requestBody", Body);
        add_openapi_map(nodes, &value["responses"], Response);
        add_openapi_map(nodes, &value["callbacks"], Callback);
        return;
    }
    for method in [
        "get", "put", "post", "delete", "options", "head", "patch", "trace", "query",
    ] {
        add_child(nodes, value, method, Shape::Operation);
    }
    add_map(nodes, &value["additionalOperations"], Shape::Operation);
}

fn add_subschemas<'a>(nodes: &mut Vec<Node<'a>>, value: &'a Value) {
    use Shape::Schema;
    for field in [
        "additionalItems",
        "additionalProperties",
        "contains",
        "contentSchema",
        "else",
        "if",
        "items",
        "not",
        "propertyNames",
        "then",
        "unevaluatedItems",
        "unevaluatedProperties",
    ] {
        add_child(nodes, value, field, Schema);
    }
    for field in ["allOf", "anyOf", "oneOf", "prefixItems"] {
        add_array(nodes, &value[field], Schema);
    }
    for field in [
        "$defs",
        "definitions",
        "dependentSchemas",
        "dependencies",
        "patternProperties",
        "properties",
    ] {
        add_map(nodes, &value[field], Schema);
    }
}

fn entries(value: &Value) -> impl Iterator<Item = (&String, &Value)> {
    value.as_object().into_iter().flatten()
}

fn add_map<'a>(nodes: &mut Vec<Node<'a>>, value: &'a Value, shape: Shape) {
    nodes.extend(entries(value).map(|(_, child)| (shape, child)));
}

fn add_openapi_map<'a>(nodes: &mut Vec<Node<'a>>, value: &'a Value, shape: Shape) {
    nodes.extend(
        entries(value)
            .filter(|(key, _)| !key.starts_with("x-"))
            .map(|(_, child)| (shape, child)),
    );
}

fn add_array<'a>(nodes: &mut Vec<Node<'a>>, value: &'a Value, shape: Shape) {
    nodes.extend(
        value
            .as_array()
            .into_iter()
            .flatten()
            .map(|child| (shape, child)),
    );
}

fn add_child<'a>(nodes: &mut Vec<Node<'a>>, value: &'a Value, field: &str, shape: Shape) {
    nodes.extend(value.get(field).map(|child| (shape, child)));
}

fn collect_bounds(
    schema: &Value,
    fields: &HashMap<NodeId, Field>,
    omitted: &mut Omissions,
) -> Result<(), &'static str> {
    if schema["format"].as_str() != Some("int64") || !has_integer_type(&schema["type"]) {
        return Ok(());
    }
    for (keyword, invalid) in [
        (
            "minimum",
            "OpenAPI int64 minimum must be a number in the signed 64-bit range",
        ),
        (
            "maximum",
            "OpenAPI int64 maximum must be a number in the signed 64-bit range",
        ),
    ] {
        if let Some(bound) = schema.get(keyword) {
            collect_bound(bound, fields, omitted, keyword, invalid)?;
        }
    }
    Ok(())
}

type Omissions = HashMap<NodeId, (&'static str, Option<Position>)>;

fn collect_bound(
    bound: &Value,
    fields: &HashMap<NodeId, Field>,
    omitted: &mut Omissions,
    keyword: &'static str,
    invalid: &'static str,
) -> Result<(), &'static str> {
    let id = std::ptr::from_ref(bound);
    let field = fields.get(&id);
    if !bound.is_number() && !field.is_some_and(|field| field.wide) {
        return Err(invalid);
    }
    if !in_range(bound) {
        omitted.insert(id, (keyword, field.map(|field| field.position)));
    }
    Ok(())
}

fn reject_unhandled_overflow(
    positions: &Positions,
    doc: &Value,
    omitted: &Omissions,
) -> Result<(), String> {
    for (path, field) in &positions.0 {
        if field.wide
            && !doc
                .pointer(path)
                .is_some_and(|value| omitted.contains_key(&std::ptr::from_ref(value)))
        {
            return Err(super::definition::positioned(
                "YAML integer is outside the supported numeric range",
                Some(field.position),
            ));
        }
    }
    Ok(())
}

fn without_omitted(value: &Value, omitted: &Omissions) -> Value {
    match value {
        Value::Array(values) => values
            .iter()
            .map(|value| without_omitted(value, omitted))
            .collect(),
        Value::Object(values) => values
            .iter()
            .filter(|(_, value)| !omitted.contains_key(&std::ptr::from_ref(*value)))
            .map(|(key, value)| (key.clone(), without_omitted(value, omitted)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        scalar => scalar.clone(),
    }
}

fn has_integer_type(value: &Value) -> bool {
    value.as_str() == Some("integer")
        || value
            .as_array()
            .is_some_and(|types| types.iter().any(|kind| kind.as_str() == Some("integer")))
}

fn in_range(bound: &Value) -> bool {
    if bound.as_i64().is_some() {
        return true;
    }
    // A JSON integer outside i64 may be rounded to an endpoint on conversion to f64.
    let lower = i64::MIN as f64;
    let upper = -lower;
    bound.is_f64()
        && bound
            .as_f64()
            .is_some_and(|value| lower < value && value < upper)
}
