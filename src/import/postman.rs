use super::{ApiSpec, Result, Selection, postman_request, valid_tool_name};
use serde_json::Value;
use std::collections::HashMap;

struct Entry<'a> {
    item: &'a Value,
    id: String,
    folder: String,
}

fn identifier(name: &str) -> String {
    if valid_tool_name(name) {
        return name.to_owned();
    }
    name.split(|c: char| !c.is_ascii_alphanumeric() && !"_.".contains(c))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn gather<'a>(items: &'a Value, folder: &str, entries: &mut Vec<Entry<'a>>) -> Result<()> {
    for item in items.as_array().ok_or("Invalid collection")? {
        let id = identifier(item["name"].as_str().unwrap_or_default());
        if let Some(children) = item.get("item") {
            let prefix = if id.is_empty() {
                folder.to_owned()
            } else {
                format!("{folder}{id}.")
            };
            gather(children, &prefix, entries)?;
        } else {
            entries.push(Entry {
                item,
                id,
                folder: folder.into(),
            });
        }
    }
    Ok(())
}

pub(super) fn collect(doc: &Value, args: &ApiSpec, tools: &mut Selection) -> Result<()> {
    let mut entries = Vec::new();
    gather(&doc["item"], "", &mut entries)?;
    let mut counts = HashMap::new();
    let mut qualified = HashMap::new();
    for entry in &entries {
        *counts.entry(&entry.id).or_insert(0usize) += 1;
        *qualified
            .entry((&entry.folder, &entry.id))
            .or_insert(0usize) += 1;
    }
    for entry in &entries {
        let id = if qualified[&(&entry.folder, &entry.id)] > 1 {
            match route_id(entry, doc, args) {
                Ok(id) => id,
                Err(error) => {
                    if !tools.existing.is_empty() {
                        return Err(error);
                    }
                    tools.skipped += 1;
                    eprintln!("Skipped request with invalid route: {error}");
                    continue;
                }
            }
        } else if counts[&entry.id] > 1 {
            format!("{}{}", entry.folder, entry.id)
        } else {
            entry.id.clone()
        };
        add_entry(entry, &id, doc, args, tools)?;
    }
    Ok(())
}

fn route_id(entry: &Entry, doc: &Value, args: &ApiSpec) -> Result<String> {
    let request = &entry.item["request"];
    let url =
        super::postman_url::parse(&request["url"], &doc["variable"], args.base_url.as_deref())?;
    let method = request["method"].as_str().ok_or("Missing method")?;
    Ok(format!(
        "{}{}-{}",
        entry.folder,
        method.to_ascii_lowercase(),
        identifier(&url.path)
    ))
}

fn add_entry(
    entry: &Entry,
    id: &str,
    doc: &Value,
    args: &ApiSpec,
    tools: &mut Selection,
) -> Result<()> {
    if entry.id.is_empty() || !valid_tool_name(id) {
        tools.skipped += 1;
        eprintln!("Skipped request with missing or invalid tool name");
        return Ok(());
    }
    if tools.includes(id) {
        if entry.item["name"] != id {
            eprintln!(
                "Using tool ID {id} for {:?}",
                entry.item["name"].as_str().unwrap_or_default()
            );
        }
        tools.add(id, || {
            postman_request::parse(
                id,
                &entry.item["request"],
                &doc["variable"],
                args.base_url.as_deref(),
            )
        })?;
    }
    Ok(())
}
