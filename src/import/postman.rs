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
    tools.requests = Some(entries.len());
    let mut counts = HashMap::new();
    let mut qualified = HashMap::new();
    for entry in &entries {
        *counts.entry(&entry.id).or_insert(0usize) += 1;
        *qualified
            .entry((&entry.folder, &entry.id))
            .or_insert(0usize) += 1;
    }
    let mut ids = Vec::with_capacity(entries.len());
    for entry in &entries {
        let id = if qualified[&(&entry.folder, &entry.id)] > 1 {
            let Some(id) = route_id_or_skip(entry, doc, args, tools)? else {
                continue;
            };
            id
        } else if counts[&entry.id] > 1 {
            format!("{}{}", entry.folder, entry.id)
        } else {
            entry.id.clone()
        };
        ids.push((entry, id));
    }
    add_entries(ids, doc, args, tools)
}

fn route_id_or_skip(
    entry: &Entry<'_>,
    doc: &Value,
    args: &ApiSpec,
    tools: &mut Selection<'_>,
) -> Result<Option<String>> {
    match route_id(entry, doc, args) {
        Ok(id) => Ok(Some(id)),
        Err(error) => {
            if !tools.existing.is_empty() {
                return Err(error);
            }
            tools.skipped += 1;
            eprintln!("Skipped request with invalid route: {error}");
            Ok(None)
        }
    }
}

const MAX_GENERATED_ID: usize = 48;

fn compact_id(id: &str, prefix: &str) -> String {
    // Use a stable FNV-1a suffix so rebuilds can reproduce the same catalog IDs.
    let hash = id.bytes().fold(0xcbf29ce484222325u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    let head = &prefix[..prefix.len().min(MAX_GENERATED_ID - 17)];
    format!("{head}-{hash:016x}")
}

fn trimmed_id(id: &str) -> &str {
    id.trim_end_matches(['.', '-', '_'])
}

fn add_entries(
    entries: Vec<(&Entry<'_>, String)>,
    doc: &Value,
    args: &ApiSpec,
    tools: &mut Selection<'_>,
) -> Result<()> {
    let mut counts = HashMap::new();
    for (_, id) in &entries {
        *counts.entry(trimmed_id(id)).or_insert(0usize) += 1;
    }
    for (entry, legacy) in &entries {
        let trimmed = trimmed_id(legacy);
        let id = if tools.keeps_id(legacy) {
            legacy.clone()
        } else {
            generated_id(legacy, trimmed, counts[trimmed], tools)
        };
        add_entry(entry, &id, doc, args, tools)?;
    }
    Ok(())
}

fn generated_id(legacy: &str, trimmed: &str, matches: usize, tools: &Selection<'_>) -> String {
    if trimmed.is_empty() {
        return compact_id(legacy, "operation");
    }
    if trimmed.len() > MAX_GENERATED_ID {
        return compact_id(legacy, trimmed);
    }
    if trimmed != legacy {
        let compact = compact_id(legacy, trimmed);
        if matches > 1 || tools.keeps_id(&compact) {
            return compact;
        }
    }
    trimmed.to_owned()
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
        tools.add(id, format_args!("{id:?}"), || {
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
