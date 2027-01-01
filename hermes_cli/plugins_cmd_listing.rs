//! Structured plugin listings over a host-provided discovery snapshot.
use super::plugin_catalog::{adopted, strings};
use super::plugins_cmd_catalog::{catalog_annotation, plugin_surface};
use super::plugins_provenance::Provenance;
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[derive(Default)]
pub struct Selection {
    pub enabled: BTreeSet<String>,
    pub disabled: BTreeSet<String>,
    pub active: BTreeSet<String>,
    pub no_bundled: bool,
    pub user: bool,
    pub enabled_only: bool,
}

pub fn entry_status(entry: &Value, selection: &Selection) -> &'static str {
    let id = entry["name"].as_str().unwrap_or_default();
    let key = entry["key"].as_str().unwrap_or(id);
    let selected = |set: &BTreeSet<String>| set.contains(key) || set.contains(id);
    if !adopted(id) || selected(&selection.disabled) || entry["removed"] == true {
        "disabled"
    } else if selected(&selection.enabled) || selected(&selection.active) {
        if entry["source"] != "entrypoint"
            && entry["manifest_error"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        {
            "invalid manifest"
        } else {
            "enabled"
        }
    } else {
        "disabled"
    }
}

fn render(entry: &Value, selection: &Selection, records: &[Provenance]) -> Option<Value> {
    let name = entry["name"].as_str().filter(|s| adopted(s))?;
    let source = match entry["source"].as_str()? {
        s @ ("bundled" | "user" | "git" | "project" | "entrypoint") => s,
        _ => return None,
    };
    let status = entry_status(entry, selection);
    if ((selection.user || selection.no_bundled) && source == "bundled")
        || (selection.enabled_only && status == "disabled")
    {
        return None;
    }
    let label = records
        .iter()
        .find(|p| p.name == name && matches!(source, "git" | "user"))
        .and_then(|p| p.row.as_ref())
        .and_then(|row| catalog_annotation(&row["catalog"]));
    Some(
        json!({"name":name,"status":status,"version":entry["version"].as_str().unwrap_or(""),
        "description":entry["description"].as_str().unwrap_or(""),"source":label.as_deref().unwrap_or(source),
        "removed":entry["removed"] == true}),
    )
}

pub fn cmd_list(entries: &[Value], selection: &Selection, records: &[Provenance]) -> Vec<Value> {
    entries
        .iter()
        .filter_map(|e| render(e, selection, records))
        .collect()
}

pub fn cmd_show(
    name: &str,
    entries: &[Value],
    selection: &Selection,
    records: &[Provenance],
) -> Option<Value> {
    let mut found = entries
        .iter()
        .filter(|e| e["name"] == name || e["key"] == name);
    let entry = found.next()?;
    if found.next().is_some() {
        return None;
    }
    let mut row = render(entry, selection, records)?;
    let manifest = &entry["manifest"];
    row["surface"] = json!(plugin_surface(manifest));
    row["emits"] = json!(strings(&manifest["emits"]));
    row["listens"] = json!(strings(&manifest["listens"]));
    Some(row)
}

pub fn lookup_status_markup(key: &str) -> Option<&'static str> {
    match key {
        "disabled" => Some("[red]disabled[/red]"),
        "enabled" => Some("[green]enabled[/green]"),
        "invalid manifest" => Some("[red]invalid manifest[/red]"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        emits || [],
        listens || [],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_wins_and_user_hides_bundled() {
        let entry = json!({"name":"exa","source":"bundled"});
        let mut s = Selection::default();
        s.active.insert("exa".into());
        s.disabled.insert("exa".into());
        assert_eq!(entry_status(&entry, &s), "disabled");
        s.user = true;
        assert!(cmd_list(&[entry], &s, &[]).is_empty());
    }

    #[test]
    fn excludes_unselected_and_private_fields() {
        let entries = [
            json!({"name":"exa","source":"git","private":"never"}),
            json!({"name":"unknown","source":"user"}),
        ];
        let list = cmd_list(&entries, &Selection::default(), &[]);
        assert_eq!(list.len(), 1);
        assert!(!list[0].to_string().contains("never"));
    }
}
