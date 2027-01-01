use super::{
    provenance::{managed_among, Plugins},
    service::Service,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

/// Paths for rows without a path come from the host's disabled-filtered index.
/// Discovery is scoped and invoked at most once, only for a marked skill.
pub fn extend_installed_rows(
    service: &Service<'_>,
    rows: &mut [Value],
    paths: &HashMap<String, PathBuf>,
    plugins: &Plugins,
    discover: Option<&mut dyn FnMut() -> Result<(), String>>,
) {
    let home = Path::new(service.home);
    let root = home.join("skills");
    let mut marked = vec![];
    for (i, row) in rows.iter().enumerate() {
        let Some(dir) = row["path"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(Path::new)
            .or_else(|| paths.get(row["name"].as_str()?).map(PathBuf::as_path))
        else {
            continue;
        };
        let Ok(rel) = dir.strip_prefix(&root) else {
            continue;
        };
        if rel
            .components()
            .any(|c| c == std::path::Component::ParentDir)
        {
            continue;
        }
        if let Some(marker) = managed_among(home, dir, plugins) {
            marked.push((i, rel.to_string_lossy().replace('\\', "/"), marker));
        }
    }
    if marked.is_empty() {
        return;
    }
    if let Some(f) = discover {
        let _ = f();
    }
    let mut records = HashMap::new();
    for entry in service.entries() {
        if let Ok(items) = service.pages(&entry, "installed", json!({"limit":100})) {
            for item in items {
                if let Some(path) = item["target_relative_path"].as_str() {
                    records.insert(path.to_owned(), (entry.clone(), item));
                }
            }
        }
    }
    for (i, path, marker) in marked {
        let row = &mut rows[i];
        let name = row["name"].clone();
        let mut provider = json!({"id":marker["source"],"plugin_id":marker["plugin_id"],"label":"Managed plugin skill","managed_state":"unavailable","actions":[]});
        if let Some((e, record)) = records.get(&path).filter(|(e, r)| {
            marker["identifier"] == r["identifier"]
                && marker["plugin_id"].as_str() == Some(e.plugin_key.as_str())
                && marker["source"].as_str() == Some(e.source_id.as_str())
        }) {
            if let (Some(obj), Some(fields)) = (row.as_object_mut(), record.as_object()) {
                obj.extend(fields.clone());
            }
            provider["id"] = json!(e.descriptor.name);
            provider["label"] = json!(e.descriptor.label);
            provider["actions"] = record["actions"].clone();
            provider["managed_state"] = record["managed_state"].clone();
        }
        row["name"] = name;
        row["provenance"] = json!("provider");
        row["identifier"] = marker["identifier"].clone();
        row["managed_state"] = provider["managed_state"].clone();
        row["provider"] = provider;
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        actions => [],
        managed_state => "unavailable",
    }
    Row {
        path,
    }
}

crate::native::inputs::required! {
    Record {
        identifier,
    }
    Row {
        name,
        path,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Marker {
        identifier,
        plugin_id,
        source,
    }
}
