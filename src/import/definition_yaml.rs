use serde::{
    Deserialize, Deserializer,
    de::{self, MapAccess, SeqAccess, Visitor},
};
use serde_json::Value;
use serde_yaml_ng::Spanned;
use std::{collections::BTreeMap, fmt};

use super::int64_bounds::{Position, Positions};

enum Node {
    Scalar(Value),
    WideInteger,
    Object(BTreeMap<String, Spanned<Node>>),
    Array(Vec<Spanned<Node>>),
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(NodeVisitor)
    }
}

struct NodeVisitor;

impl<'de> Visitor<'de> for NodeVisitor {
    type Value = Node;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a YAML value representable as JSON")
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Node, E> {
        Ok(Node::Scalar(value.into()))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Node, E> {
        Ok(Node::Scalar(Value::Null))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Node, E> {
        Ok(Node::Scalar(value.into()))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Node, E> {
        Ok(Node::Scalar(value.into()))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Node, E> {
        Ok(Node::Scalar(value.into()))
    }

    fn visit_i128<E: de::Error>(self, value: i128) -> Result<Node, E> {
        Ok(serde_json::Number::from_i128(value)
            .map_or(Node::WideInteger, |number| Node::Scalar(number.into())))
    }

    fn visit_u128<E: de::Error>(self, value: u128) -> Result<Node, E> {
        Ok(serde_json::Number::from_u128(value)
            .map_or(Node::WideInteger, |number| Node::Scalar(number.into())))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Node, E> {
        Ok(Node::Scalar(value.into()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Node, A::Error> {
        let mut values = Vec::new();
        while let Some(value) = seq.next_element()? {
            values.push(value);
        }
        Ok(Node::Array(values))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Node, A::Error> {
        let mut values = BTreeMap::new();
        while let Some((key, value)) = map.next_entry()? {
            values.insert(key, value);
        }
        Ok(Node::Object(values))
    }
}

pub(super) fn parse(bytes: &[u8]) -> Result<(Value, Positions), serde_yaml_ng::Error> {
    let source: Spanned<Node> = serde_yaml_ng::from_slice(bytes)?;
    let mut positions = Positions::default();
    let mut path = String::new();
    let value = convert_spanned(source, false, &mut path, &mut positions);
    Ok((value, positions))
}

fn convert(node: Node, path: &mut String, positions: &mut Positions) -> Value {
    match node {
        Node::Scalar(value) => value,
        // The metadata must account for each placeholder before the result is used.
        Node::WideInteger => Value::Null,
        Node::Object(values) => Value::Object(
            values
                .into_iter()
                .map(|(key, value)| {
                    let bound = matches!(key.as_str(), "minimum" | "maximum");
                    let child = convert_child(value, &key, bound, path, positions);
                    (key, child)
                })
                .collect(),
        ),
        Node::Array(values) => Value::Array(
            values
                .into_iter()
                .enumerate()
                .map(|(index, value)| {
                    convert_child(value, &index.to_string(), false, path, positions)
                })
                .collect(),
        ),
    }
}

fn convert_child(
    node: Spanned<Node>,
    key: &str,
    bound: bool,
    path: &mut String,
    positions: &mut Positions,
) -> Value {
    let previous = path.len();
    path.push('/');
    path.push_str(&key.replace('~', "~0").replace('/', "~1"));
    let child = convert_spanned(node, bound, path, positions);
    path.truncate(previous);
    child
}

fn convert_spanned(
    node: Spanned<Node>,
    bound: bool,
    path: &mut String,
    positions: &mut Positions,
) -> Value {
    let wide = matches!(node.value, Node::WideInteger);
    if wide || bound {
        let position: Position = (node.referenced.line(), node.referenced.column());
        positions.insert(path.clone(), position, wide);
    }
    convert(node.value, path, positions)
}
